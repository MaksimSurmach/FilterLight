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

    internal bool Ready(string? digest)
    {
        if (digest is null || digest != pending)
        {
            pending = digest;
            attempted = null;
            return false;
        }
        if (digest == attempted) return false;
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
                        if (!running.AssetsChanged) continue;
                        // Release file watches before integrity checks can open or repair a WAV.
                        var current = GameSettings.Read(committed, key, assets);
                        await ReplaceSourceAsync(adapter, key, current, revision, publish: false, ct).ConfigureAwait(false);
                        continue;
                    }
                    if (activity.Source.Fault != "filter.source_changed") continue;
                    var game = GameSettings.Read(committed, key, assets);
                    if (!game.Automatic || game.Mode == "off") continue;
                    if (!candidates.TryGetValue(key, out var candidate))
                        candidates[key] = candidate = new FilterRecovery();
                    var digest = FilterRecovery.Digest(game.OriginalFilter);
                    if (!candidate.Ready(digest)) continue;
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
