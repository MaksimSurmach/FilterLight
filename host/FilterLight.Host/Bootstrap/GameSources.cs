using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Interop;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Detectors.CloudFiles;
using FilterLight.Platform.Detectors.Oplock;
using FilterLight.Platform.Filters;
using FilterLight.Platform.Probes;

namespace FilterLight.Host.Bootstrap;

internal interface IGameSources
{
    Task<SourceStart> StartAsync(GameSettings game, ulong generation, HostRpc rpc, CancellationToken ct);
}

internal interface IRunningSource : IAsyncDisposable
{
    void EnableObservations();
    void DisableObservations();
    Task MaintainAsync(Func<bool> confirmedIdle, CancellationToken ct);
}

internal sealed record SourceStart(string Detector, string[] FileIds, IRunningSource? Running = null, string? Fault = null);

internal sealed class WindowsGameSources(IEnvironmentProbe environment, IAudioImporter audio, string uploads) : IGameSources
{
    public async Task<SourceStart> StartAsync(GameSettings game, ulong generation, HostRpc rpc, CancellationToken ct)
    {
        if (game.Mode == "off") return new SourceStart("off", []);
        if (game.GeneratedFilter is null) return new SourceStart("unavailable", [], Fault: "host.capability_missing");

        try
        {
            GameSettings.CreateDirectory(game.Sounds);
            GameSettings.CreateDirectory(game.GameDirectory);
            var files = new GamePaths(game.Sounds, game.GameDirectory);
            var facts = await environment.InspectAsync(files, ct).ConfigureAwait(false);
            var detector = await SelectDetectorAsync(game, facts, rpc, ct).ConfigureAwait(false);
            if (detector is null) return new SourceStart("unavailable", [], Fault: "host.capability_missing");

            var relay = new ObservationRelay(game, generation, detector, rpc);
            var publisher = new FilterPublisher(game.Id, game.Sounds, game.OriginalFilter, game.GeneratedFilter, audio,
                detector == "cloudfiles" ? (path, name) => PreparePlaceholder(game, path, name) : null);
            var active = await publisher.ReadActiveGenerationAsync(ct).ConfigureAwait(false);
            if (active is null)
            {
                string? error = await PublishAsync(game, detector, publisher, rpc, ct).ConfigureAwait(false);
                if (error is not null) return new SourceStart(detector, [], Fault: error);
                active = await publisher.ReadActiveGenerationAsync(ct).ConfigureAwait(false);
            }
            if (active is null) return new SourceStart(detector, [], Fault: "filter.publish_failed");
            var names = active.EventNames.Select(GameSettings.Filename).ToArray();
            if (names.Length == 0) return new SourceStart(detector, [], Fault: "host.capability_missing");
            return detector == "cloudfiles"
                ? await StartCloudAsync(game, generation, active.Id, names, publisher, relay, ct).ConfigureAwait(false)
                : await StartOplockAsync(generation, active.Id, names, publisher, relay, ct).ConfigureAwait(false);
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or ArgumentException or
            JsonException or FormatException or DllNotFoundException or EntryPointNotFoundException or BootstrapException or CoreException)
        {
            return new SourceStart("unavailable", [], Fault: "host.capability_missing");
        }
    }

    private async Task<string?> SelectDetectorAsync(GameSettings game, EnvironmentFacts facts, HostRpc rpc, CancellationToken ct)
    {
        string cloud = "pending", oplock = "pending";
        for (int attempt = 0; attempt < 3; attempt++)
        {
            var reply = await rpc.CallAsync("env.report", new()
            {
                ["game"] = game.Key,
                ["windowsSupported"] = facts.WindowsSupported,
                ["cloudLibrary"] = facts.CloudLibrary,
                ["driverRunning"] = facts.DriverRunning,
                ["driverDisabled"] = facts.DriverDisabled,
                ["ntfs"] = facts.Ntfs,
                ["outsideSyncRoots"] = facts.OutsideSyncRoots,
                ["soundAccess"] = facts.SoundAccess,
                ["gameAccess"] = facts.GameAccess,
                ["cloud"] = cloud,
                ["oplock"] = oplock,
            }, ct).ConfigureAwait(false);

            var probe = new OwnedSound(Path.Combine(game.Sounds, "probe"), game.Key);
            switch (GameSettings.RequiredText(reply, "decision"))
            {
                case "probeCloud" when cloud == "pending":
                    cloud = Result(await environment.ProbeOpenAsync(DetectorKind.CloudFiles, probe, ct).ConfigureAwait(false));
                    break;
                case "probeOplock" when oplock == "pending":
                    oplock = Result(await environment.ProbeOpenAsync(DetectorKind.Oplock, probe, ct).ConfigureAwait(false));
                    break;
                case "cloudfiles" when cloud == "detected": return "cloudfiles";
                case "oplock" when oplock == "detected": return "oplock";
                case "unavailable": return null;
                default: throw new InvalidDataException("Invalid detector selection.");
            }
        }
        return null;
    }

    private static string Result(ProbeResult result) => result.Outcome == ProbeOutcome.Detected ? "detected" : "failed";

    private async Task<string?> PublishAsync(GameSettings game, string detector, FilterPublisher publisher, HostRpc rpc, CancellationToken ct)
    {
        if (game.OriginalFilter is { } original)
        {
            using var input = LocalFiles.Read(original);
            if (input.Length > HostRpc.MaxConfigBytes) throw new InvalidDataException("The original filter is too large.");
            byte[] buffer = new byte[input.Length];
            await input.ReadExactlyAsync(buffer, ct).ConfigureAwait(false);
            await rpc.UploadAsync("filter", buffer, ct).ConfigureAwait(false);
        }

        Guid generation = Guid.NewGuid();
        var directory = publisher.SoundDirectory(generation);
        var plan = await rpc.CallAsync("filters.plan", new()
        {
            ["game"] = game.Key,
            ["soundDirectory"] = directory,
            ["originalFilename"] = game.OriginalFilter is null ? HostRpc.Null : Path.GetFileName(game.OriginalFilter),
        }, ct).ConfigureAwait(false);
        var filename = GameSettings.Filename(GameSettings.RequiredText(plan, "filename"));
        if (!string.Equals(Path.GetFileName(game.GeneratedFilter), filename, StringComparison.OrdinalIgnoreCase))
            throw new InvalidDataException("The planned filter destination changed.");

        List<SoundPreparation> sounds = [];
        foreach (var sound in plan.GetProperty("sounds"u8).EnumerateArray())
        {
            var name = GameSettings.Filename(GameSettings.RequiredText(sound, "eventName"));
            var path = Path.Combine(directory, name + ".wav");
            if (GameSettings.RequiredText(sound, "ownedWavPath") != path) throw new InvalidDataException("Unexpected sound destination.");
            sounds.Add(new SoundPreparation(name, path, ResolveAudio(game, sound)));
        }

        if (detector == "cloudfiles") _ = CloudRoot.Open(Path.Combine(game.Sounds, generation.ToString("N")), game.Key);
        var request = new GenerationPlan(game.Id, generation, plan.GetProperty("filter"u8).GetBytesFromBase64(),
            GameSettings.Text(plan, "sourceSha256"), sounds);
        var published = await publisher.PublishAsync(request, ct).ConfigureAwait(false);
        return published.Error;
    }

    private ApprovedAudioInput ResolveAudio(GameSettings game, JsonElement sound)
    {
        var kind = GameSettings.RequiredText(sound, "kind");
        if (kind == "default") return new ApprovedAudioInput();
        var value = GameSettings.RequiredText(sound, "value");
        var path = kind switch
        {
            "local" => GameSettings.LocalPath(value),
            "original" when game.OriginalFilter is not null => RelativeAudio(game.GameDirectory, value),
            "uploaded" => GameSettings.LocalPath(Path.Combine(uploads, GameSettings.Filename(value))),
            _ => throw new InvalidDataException("Unexpected sound input."),
        };
        var install = Path.GetDirectoryName(game.Executables[0])!;
        if (path.StartsWith(Path.EndsInDirectorySeparator(install) ? install : install + Path.DirectorySeparatorChar,
            StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("Game assets are outside the approved inputs.");
        return new ApprovedAudioInput(path);
    }

    private static string RelativeAudio(string folder, string value)
    {
        if (Path.IsPathRooted(value)) throw new InvalidDataException("Expected a relative filter audio path.");
        var resolved = GameSettings.LocalPath(Path.GetFullPath(value, folder));
        if (!resolved.StartsWith(Path.EndsInDirectorySeparator(folder) ? folder : folder + Path.DirectorySeparatorChar,
            StringComparison.OrdinalIgnoreCase)) throw new InvalidDataException("Audio path escapes My Games.");
        return resolved;
    }

    private static void PreparePlaceholder(GameSettings game, string path, string name)
    {
        var root = Path.GetDirectoryName(path)!;
        var generation = Directory.GetParent(root)?.Parent?.FullName ?? throw new InvalidDataException("Invalid sound directory.");
        CloudRoot.Open(generation, game.Key).PrepareOwnedSound(new CloudSound(Path.GetFileName(path), name));
    }

    private static async Task<SourceStart> StartCloudAsync(GameSettings game, ulong generation, Guid active, string[] names,
        FilterPublisher publisher, ObservationRelay relay, CancellationToken ct)
    {
        var root = CloudRoot.Open(Path.Combine(game.Sounds, active.ToString("N")), game.Key);
        var source = new CloudSource(root, relay.Open);
        bool transferred = false;
        try
        {
            var sounds = names.Select(name => new CloudSound(name + ".wav", name)).ToArray();
            if (await source.StartAsync(sounds, generation, ct).ConfigureAwait(false) != CloudStatus.Running)
                return new SourceStart("cloudfiles", [], Fault: source.ProblemCode ?? "source.cloudfiles.root_missing");
            transferred = true;
            return new SourceStart("cloudfiles", names, new RunningSource(relay, publisher, [source], source));
        }
        finally { if (!transferred) await source.DisposeAsync().ConfigureAwait(false); }
    }

    private static async Task<SourceStart> StartOplockAsync(ulong generation, Guid active, string[] names,
        FilterPublisher publisher, ObservationRelay relay, CancellationToken ct)
    {
        List<OplockWatch> watches = [];
        bool transferred = false;
        try
        {
            var root = publisher.SoundDirectory(active);
            foreach (var name in names)
            {
                ct.ThrowIfCancellationRequested();
                watches.Add(new OplockWatch(root, name + ".wav", name, generation, relay.Open,
                    issue => relay.Report(OplockWatch.ProblemCode(issue))));
            }
            var start = Stopwatch.GetTimestamp();
            while (watches.Any(watch => !watch.Armed))
            {
                if (watches.Any(watch => watch.Completion.IsCompleted) || Stopwatch.GetElapsedTime(start) > TimeSpan.FromSeconds(2))
                    return new SourceStart("oplock", [], Fault: "source.oplock.rearm_delayed");
                await Task.Delay(TimeSpan.FromMilliseconds(10), ct).ConfigureAwait(false);
            }
            transferred = true;
            return new SourceStart("oplock", names, new RunningSource(relay, publisher, watches, null));
        }
        finally
        {
            if (!transferred) await Task.WhenAll(watches.Select(watch => watch.DisposeAsync().AsTask())).ConfigureAwait(false);
        }
    }
}

internal sealed class ObservationRelay(GameSettings game, ulong generation, string detector, HostRpc rpc)
{
    private readonly Lock admission = new();
    private bool enabled;
    internal void Enable() { lock (admission) enabled = true; }
    internal void Disable() { lock (admission) enabled = false; }

    internal void Open(CloudOpen observation)
    {
        Dictionary<string, object> origin = [];
        if (observation.ProcessId is uint pid and > 0)
        {
            origin["pid"] = pid;
            // Preserve a conflicting image claim even when the PID matches a known session.
            // The core compares it with the confirmed executable and can query the lifetime.
            if (!string.IsNullOrWhiteSpace(observation.ImagePath)) origin["exePath"] = observation.ImagePath;
        }
        Publish(observation.FileId, observation.ObservedAt, origin);
    }

    internal void Open(OpenCandidate observation)
    {
        Dictionary<string, object> origin = [];
        if (observation.Access is uint access) origin["accessMode"] = access;
        if (observation.Share is ushort share) origin["shareMode"] = share;
        Publish(observation.FileId, DateTimeOffset.UtcNow, origin);
    }

    private void Publish(string id, DateTimeOffset at, Dictionary<string, object> origin)
    {
        lock (admission)
        {
            if (!enabled) return;
            _ = rpc.Push(new { kind = "fileOpen", game = game.Key, sourceGeneration = generation, observedAt = HostRpc.Utc(at), detector, fileId = id, origin });
        }
    }

    internal void Report(string code)
    {
        lock (admission)
        {
            if (enabled) Report(rpc, game.Key, generation, detector, code);
        }
    }

    internal static void Report(HostRpc rpc, string game, ulong generation, string source, string code) =>
        _ = rpc.Push(new { kind = "sourceFault", game, sourceGeneration = generation, observedAt = HostRpc.Utc(DateTimeOffset.UtcNow), source, code });
}

internal sealed class RunningSource(ObservationRelay relay, FilterPublisher publisher,
    IReadOnlyList<IAsyncDisposable> detectors, CloudSource? cloud) : IRunningSource
{
    private bool cleanupComplete;
    public void EnableObservations() => relay.Enable();
    public void DisableObservations() => relay.Disable();

    public async Task MaintainAsync(Func<bool> confirmedIdle, CancellationToken ct)
    {
        if (cloud?.ProblemCode is string code) relay.Report(code);
        if (!cleanupComplete && confirmedIdle())
        {
            var report = await publisher.CleanupAsync(confirmedIdle, ct).ConfigureAwait(false);
            cleanupComplete = !report.Deferred;
        }
    }

    public async ValueTask DisposeAsync()
    {
        DisableObservations();
        await Task.WhenAll(detectors.Select(detector => detector.DisposeAsync().AsTask())).ConfigureAwait(false);
    }
}
