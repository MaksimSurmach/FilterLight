using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;

namespace FilterLight.Host.Bootstrap;

// Only a stable local snapshot is eligible. A failed candidate needs a new edit or an explicit retry.
internal sealed class FilterRecovery
{
    private string? pending;
    private string? attempted;
    private TimeSpan firstSeen;
    private TimeSpan? lastProbe;

    // A transient probe outage can recover without another file save. Retry only
    // the read-only rearm, at the same frequency as routine source health checks.
    internal bool ProbeDue(TimeSpan now, TimeSpan interval)
    {
        if (lastProbe is { } last && now - last < interval) return false;
        lastProbe = now;
        return true;
    }

    internal void RequireFreshSnapshot()
    {
        pending = null;
        attempted = null;
    }

    // Keep an automatic failure eligible for the next edit, without retrying the same bytes.
    internal static string PublicationFault(string? recoveryHash, string code) =>
        recoveryHash is null ? code : "filter.source_changed";

    internal bool Ready(string? digest, TimeSpan now)
    {
        if (digest is null || digest != pending)
        {
            pending = digest;
            firstSeen = now;
            attempted = null;
            return false;
        }
        if (digest == attempted || now - firstSeen < TimeSpan.FromSeconds(3)) return false;
        attempted = digest;
        return true;
    }

    internal static string? Digest(string? original)
    {
        if (original is null) return "template";
        using var stream = LocalFiles.Read(original);
        if (stream.Length is 0 or > HostRpc.MaxConfigBytes) return null;
        return Convert.ToHexString(SHA256.HashData(stream));
    }
}

internal sealed partial class HostApplication
{
    private async Task WatchFiltersAsync(WindowsGameSources adapter, CancellationToken ct)
    {
        Dictionary<string, FilterRecovery> candidates = new(StringComparer.Ordinal);
        long reviewedRevision = -1;
        Dictionary<string, long> lastCheck = new(StringComparer.Ordinal);
        var clock = Stopwatch.StartNew();
        using var timer = new PeriodicTimer(TimeSpan.FromSeconds(3));
        while (await timer.WaitForNextTickAsync(ct).ConfigureAwait(false))
        {
            foreach (var key in GameSettings.GameKeys)
            {
                if (!await transition.WaitAsync(0, ct).ConfigureAwait(false)) continue;
                try
                {
                    if (revision != reviewedRevision)
                    {
                        candidates.Clear();
                        reviewedRevision = revision;
                    }
                    if (!activities.TryGetValue(key, out var activity) || !GameSettings.Enabled(committed, key))
                    {
                        candidates.Remove(key);
                        continue;
                    }
                    if (activity.Source.Running is RunningSource running)
                    {
                        candidates.Remove(key);
                        if (!running.AssetsChanged)
                        {
                            int interval = GameSettings.Interval(GameSettings.Property(committed, "health"), "sourceIntervalSec", 10, 600, 60);
                            if (!lastCheck.TryGetValue(key, out long previous) || Stopwatch.GetElapsedTime(previous).TotalSeconds >= interval)
                            {
                                lastCheck[key] = Stopwatch.GetTimestamp();
                                await running.CheckHealthAsync(ct).ConfigureAwait(false);
                            }
                            continue;
                        }
                        // Release file watches before integrity checks can open or repair a WAV.
                        var current = GameSettings.Read(committed, key, assets);
                        await ReplaceSourceAsync(adapter, key, current, revision, publish: false, ct).ConfigureAwait(false);
                        continue;
                    }
                    if (activity.Source.Fault != "filter.source_changed" && !activity.Source.ProbeFailed) continue;
                    var game = GameSettings.Read(committed, key, assets);
                    if (!game.Automatic || game.Mode == "off") continue;
                    if (!candidates.TryGetValue(key, out var candidate))
                        candidates[key] = candidate = new FilterRecovery();
                    // A probe failure alone is not evidence that a new generation is needed.
                    if (activity.Source.ProbeFailed)
                    {
                        int interval = GameSettings.Interval(GameSettings.Property(committed, "health"), "sourceIntervalSec", 10, 600, 60);
                        if (!candidate.ProbeDue(clock.Elapsed, TimeSpan.FromSeconds(interval))) continue;
                        var fault = await ReplaceSourceAsync(adapter, key, game, revision, publish: false, ct).ConfigureAwait(false);
                        if (fault == "filter.source_changed") candidate.RequireFreshSnapshot();
                        continue;
                    }
                    var digest = FilterRecovery.Digest(game.OriginalFilter);
                    if (!candidate.Ready(digest, clock.Elapsed)) continue;
                    await ReplaceSourceAsync(adapter, key, game with { RecoveryHash = digest }, revision, publish: true, ct)
                        .ConfigureAwait(false);
                }
                catch (Exception ex) when (PlatformCallbacks.CanIsolate(ex))
                {
                    candidates.Remove(key);
                    Trace.TraceWarning("FilterLight deferred local filter recovery (filter.source_changed).");
                }
                finally { transition.Release(); }
            }
        }
    }
}
