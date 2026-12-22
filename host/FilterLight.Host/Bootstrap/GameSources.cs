using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Media;
using System.Security.Cryptography;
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

internal interface IPlatformGameAssets
{
    Task<JsonElement> InspectAsync(GameSettings game, long revision, JsonElement options, HostRpc rpc, CancellationToken ct);
    Task<SourceStart> ReplaceAsync(GameSettings game, ulong generation, long revision, bool publish, HostRpc rpc, CancellationToken ct);
    Task RecheckAsync(GameSettings game, long revision, HostRpc rpc, CancellationToken ct);
    Task RestoreAsync(GameSettings game, string detector, string eventName, CancellationToken ct);
    Task PreviewAsync(GameSettings game, string eventName, CancellationToken ct);
    Task<string> UploadAsync(byte[] bytes, CancellationToken ct);
}

internal interface IRunningSource : IAsyncDisposable
{
    void EnableObservations();
    void DisableObservations();
    Task RecheckAsync(CancellationToken ct) => Task.CompletedTask;
    Task MaintainAsync(Func<bool> confirmedIdle, CancellationToken ct);
}

internal sealed record SourceStart(string Detector, string[] FileIds, IRunningSource? Running = null, string? Fault = null, bool ProbeFailed = false);

internal sealed partial class WindowsGameSources(IEnvironmentProbe environment, IAudioImporter audio, string uploads) : IGameSources, IPlatformGameAssets
{
    public Task<SourceStart> StartAsync(GameSettings game, ulong generation, HostRpc rpc, CancellationToken ct) =>
        StartCoreAsync(game, generation, null, null, rpc, ct);

    public Task<SourceStart> ReplaceAsync(GameSettings game, ulong generation, long revision, bool publish, HostRpc rpc, CancellationToken ct) =>
        StartCoreAsync(game, generation, revision, publish, rpc, ct);

    private async Task<SourceStart> StartCoreAsync(GameSettings game, ulong generation, long? revision, bool? publish, HostRpc rpc, CancellationToken ct)
    {
        if (game.Mode == "off" && publish != true) return new SourceStart("off", []);
        if (game.GeneratedFilter is null) return new SourceStart("unavailable", [], Fault: "host.capability_missing");

        string? detector = null;
        bool probing = false;
        try
        {
            GameSettings.CreateDirectory(game.GameDirectory);
            var activeRoot = PublishedRoot(game);
            if (publish != true && activeRoot != null) game = game with { Sounds = activeRoot };
            var prior = activeRoot == null ? null : Publisher(game with { Sounds = activeRoot }, "off");
            if (game.Mode == "off")
            {
                GameSettings.CreateDirectory(game.Sounds);
                detector = "oplock";
            }
            else
            {
                probing = true;
                // Existing filters reference either plain files or placeholders. Only a
                // new publication may switch layouts and rewrite those references.
                bool? publishedCloud = publish != true && prior != null
                    ? await prior.UsesCloudFilesAsync(ct).ConfigureAwait(false) : null;
                (game, detector) = await ChooseAsync(game, revision, rpc, publishedCloud.HasValue, ct,
                    plainCopy: publishedCloud == false && game.Mode == "auto").ConfigureAwait(false);
                if (publishedCloud.HasValue && detector != null && publishedCloud.Value != (detector == "cloudfiles"))
                    return new SourceStart(detector, [], Fault: "filter.source_changed");
            }
            if (detector is null) return new SourceStart("unavailable", [],
                Fault: FilterRecovery.PublicationFault(game.RecoveryHash, "host.capability_missing"), ProbeFailed: true);
            probing = false;

            var relay = new ObservationRelay(game, generation, detector, rpc);
            var moving = activeRoot != null && !string.Equals(activeRoot, game.Sounds, StringComparison.OrdinalIgnoreCase);
            var publisher = Publisher(game, detector, moving ? prior : null);
            Task<SourceStart> Arm(Guid id, string[] names) => detector == "cloudfiles"
                ? StartCloudAsync(game, generation, id, names, publisher, relay, ct)
                : StartOplockAsync(generation, id, names, publisher, relay, ct);
            if (publish == true)
            {
                if (game.RecoveryHash is not null && !(prior ?? publisher).HasPublishedCopy())
                    return new SourceStart(detector, [], Fault: "filter.source_changed");
                var plan = await PlanAsync(game, detector, publisher, revision, rpc, ct).ConfigureAwait(false);
                if (plan is null) return new SourceStart(detector, [], Fault: "filter.source_changed");
                SourceStart? staged = null;
                async Task<string?> Prepare()
                {
                    if (game.Mode == "off") return null;
                    if (plan.Sounds.Count == 0) return "host.capability_missing";
                    staged = await Arm(plan.Generation, [.. plan.Sounds.Select(s => s.EventName)]).ConfigureAwait(false);
                    return staged.Fault;
                }
                bool transferred = false;
                try
                {
                    var result = await publisher.PublishAsync(plan, Prepare, ct).ConfigureAwait(false);
                    if (result.Error is { } error)
                        return new SourceStart(detector, [], Fault: FilterRecovery.PublicationFault(game.RecoveryHash, error));
                    transferred = true;
                    return staged ?? new SourceStart("off", []);
                }
                finally
                {
                    if (!transferred && staged?.Running is { } running) await running.DisposeAsync().ConfigureAwait(false);
                }
            }
            ActiveFilterGeneration? active;
            try { active = await publisher.ReadActiveGenerationAsync(ct).ConfigureAwait(false); }
            catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or JsonException)
            {
                return new SourceStart(detector, [], Fault: publisher.HasPublishedCopy() ? "sound.restore_failed" : "filter.source_changed");
            }
            if (active is null || !active.FilterCurrent)
                return new SourceStart(detector, [], Fault: "filter.source_changed");
            var names = active.EventNames.Select(GameSettings.Filename).ToArray();
            if (names.Length == 0) return new SourceStart(detector, [], Fault: "host.capability_missing");
            return await Arm(active.Id, names).ConfigureAwait(false);
        }
        catch (BootstrapException ex) when (revision.HasValue)
        {
            return new SourceStart(detector ?? "unavailable", [], Fault: FilterRecovery.PublicationFault(game.RecoveryHash, ex.Code), ProbeFailed: probing);
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or ArgumentException or
            JsonException or FormatException or DllNotFoundException or EntryPointNotFoundException or BootstrapException or CoreException)
        {
            return new SourceStart(detector ?? "unavailable", [], Fault: FilterRecovery.PublicationFault(game.RecoveryHash, "host.capability_missing"), ProbeFailed: probing);
        }
    }

    private string? lastInspectionHash;

    public async Task<JsonElement> InspectAsync(GameSettings game, long revision, JsonElement options, HostRpc rpc, CancellationToken ct)
    {
        Dictionary<string, object> request = new()
        {
            ["game"] = game.Key,
            ["originalFilename"] = game.OriginalFilter is null ? HostRpc.Null : Path.GetFileName(game.OriginalFilter),
            ["revision"] = revision,
        };
        if (options.TryGetProperty("query"u8, out var query)) request["query"] = query;
        if (options.TryGetProperty("kind"u8, out var kind)) request["kind"] = kind;
        if (options.TryGetProperty("blockOffset"u8, out var offset)) request["blockOffset"] = offset;
        if (options.TryGetProperty("coverage"u8, out var coverage)) request["coverage"] = coverage;
        if (options.TryGetProperty("includeAppearance"u8, out var appearance)) request["includeAppearance"] = appearance;
        if (options.TryGetProperty("coverageOffset"u8, out var start)) request["coverageOffset"] = start;
        var coverageRequested = coverage.ValueKind == JsonValueKind.True;
        if (game.OriginalFilter is { } original)
        {
            // Validate content on every page, including confirmation. Never trust a
            // timestamp, browser-provided digest or a previous file handle.
            var bytes = await ReadFilterAsync(original, ct).ConfigureAwait(false);
            if (coverageRequested && lastInspectionHash is { } hash &&
                Convert.ToHexString(SHA256.HashData(bytes)) == hash)
            {
                request["cacheSha256"] = hash;
                try
                {
                    var cached = await rpc.CallAsync("filters.inspect_uploaded", request, ct).ConfigureAwait(false);
                    if (GameSettings.Text(cached, "sourceSha256") == hash) return cached;
                }
                catch (BootstrapException error) when (error.Code == "rpc.invalid_params")
                {
                    // Older cores require an upload on every inspection.
                }
                request.Remove("cacheSha256");
            }
            await rpc.UploadAsync("filter", bytes, ct).ConfigureAwait(false);
        }
        var result = await rpc.CallAsync("filters.inspect_uploaded", request, ct).ConfigureAwait(false);
        if (coverageRequested) lastInspectionHash = GameSettings.Text(result, "sourceSha256");
        return result;
    }

    internal static GameSettings InspectionSettings(GameSettings game, string path, bool compare)
    {
        if (game.OriginalFilter is null)
        {
            if (path == "template" && game.GeneratedFilter is not null) return game;
            throw new BootstrapException("rpc.invalid_params");
        }
        if (path.Equals(game.OriginalFilter, StringComparison.OrdinalIgnoreCase)) return game;

        // Coverage preview may use a second explicitly selected, existing local filter.
        // Leave the committed source and its detector unchanged until the user applies it.
        if (!compare || !path.EndsWith(".filter", StringComparison.OrdinalIgnoreCase) ||
            !string.Equals(Path.GetDirectoryName(path), game.GameDirectory, StringComparison.OrdinalIgnoreCase) ||
            path.Equals(game.GeneratedFilter, StringComparison.OrdinalIgnoreCase))
            throw new BootstrapException("rpc.invalid_params");
        try
        {
            _ = GameSettings.Filename(Path.GetFileName(path));
            _ = GameSettings.LocalPath(path);
            LocalFiles.ValidateOriginal(path);
            return game with { OriginalFilter = path };
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or ArgumentException)
        {
            throw new BootstrapException("rpc.invalid_params");
        }
    }

    public async Task RecheckAsync(GameSettings game, long revision, HostRpc rpc, CancellationToken ct)
    {
        if (game.Mode == "off") return;
        GameSettings.CreateDirectory(game.GameDirectory);
        var choice = await ChooseAsync(game, revision, rpc, false, ct).ConfigureAwait(false);
        if (choice.Detector is null)
            throw new BootstrapException("host.capability_missing");
    }

    public async Task RestoreAsync(GameSettings game, string detector, string eventName, CancellationToken ct)
    {
        game = game with { Sounds = PublishedRoot(game) ?? game.Sounds };
        if (detector is not ("cloudfiles" or "oplock"))
            detector = await Publisher(game, "off").UsesCloudFilesAsync(ct).ConfigureAwait(false) ? "cloudfiles" : "oplock";
        var result = await Publisher(game, detector).RestoreSoundAsync(eventName, ct).ConfigureAwait(false);
        if (result.State is Integrity.Busy) throw new BootstrapException("rpc.busy");
        if (result.State is Integrity.Failed) throw new BootstrapException("sound.restore_failed");
    }

    public async Task PreviewAsync(GameSettings game, string eventName, CancellationToken ct)
    {
        game = game with { Sounds = PublishedRoot(game) ?? game.Sounds };
        byte[] wave;
        try { wave = await Publisher(game, "off").ReadSoundBackupAsync(eventName, ct).ConfigureAwait(false); }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException)
        {
            throw new BootstrapException("sound.invalid_audio");
        }
        await Task.Run(() =>
        {
            using var input = new MemoryStream(wave, writable: false);
            using var player = new SoundPlayer(input);
            using var cancellation = ct.Register(player.Stop);
            ct.ThrowIfCancellationRequested();
            player.PlaySync();
            ct.ThrowIfCancellationRequested();
        }, ct).ConfigureAwait(false);
    }

    public async Task<string> UploadAsync(byte[] bytes, CancellationToken ct)
    {
        if (bytes.Length is < 1 or > AudioImporter.Limit) throw new BootstrapException("sound.invalid_audio");
        GameSettings.CreateDirectory(uploads);
        var id = Guid.NewGuid().ToString("N");
        var staging = GameSettings.LocalPath(Path.Combine(uploads, id + ".input"));
        var normalized = GameSettings.LocalPath(Path.Combine(uploads, id + ".staged"));
        bool ownsInput = false;
        bool ownsOutput = false;
        try
        {
            await WriteAssetAsync(staging, bytes, ct).ConfigureAwait(false);
            ownsInput = true;
            var wave = await audio.ImportAsync(new ApprovedAudioInput(staging), ct).ConfigureAwait(false);
            await WriteAssetAsync(normalized, wave.Wave, ct).ConfigureAwait(false);
            ownsOutput = true;
            ct.ThrowIfCancellationRequested();
            File.Move(normalized, Path.Combine(uploads, id));
            ownsOutput = false;
            return id;
        }
        catch (InvalidAudioException) { throw new BootstrapException("sound.invalid_audio"); }
        finally
        {
            if (ownsInput) File.Delete(staging);
            if (ownsOutput) File.Delete(normalized);
        }
    }

    private static async Task WriteAssetAsync(string path, ReadOnlyMemory<byte> bytes, CancellationToken ct)
    {
        var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None, 4096, FileOptions.Asynchronous);
        try
        {
            using (file)
            {
                await file.WriteAsync(bytes, ct).ConfigureAwait(false);
                file.Flush(flushToDisk: true);
            }
        }
        catch
        {
            File.Delete(path);
            throw;
        }
    }

    private FilterPublisher Publisher(GameSettings game, string detector, FilterPublisher? prior = null) => new(game.Id, game.Sounds, game.OriginalFilter,
        game.GeneratedFilter ?? throw new BootstrapException("filter.publish_failed"), audio,
        detector == "cloudfiles" ? (path, name) => PreparePlaceholder(game, path, name) : null)
    { RepairAllowed = game.RestoreMissing, PreviousPublisher = prior };

    private async Task<string?> SelectDetectorAsync(GameSettings game, EnvironmentFacts facts, long? revision, HostRpc rpc, CancellationToken ct, bool survey = false, string cloud = "pending")
    {
        string oplock = "pending";
        for (int attempt = 0; attempt < 3; attempt++)
        {
            Dictionary<string, object> fields = new()
            {
                ["game"] = game.Key,
                ["windowsSupported"] = facts.WindowsSupported,
                ["cloudLibrary"] = facts.CloudLibrary,
                ["driverRunning"] = facts.DriverRunning,
                ["driverDisabled"] = facts.DriverDisabled,
                ["ntfs"] = facts.Ntfs,
                ["cloudVolumeUnsupported"] = facts.Location == CloudLocation.UnsupportedVolume,
                ["outsideSyncRoots"] = facts.OutsideSyncRoots,
                ["soundAccess"] = facts.SoundAccess,
                ["gameAccess"] = facts.GameAccess,
                ["cloud"] = cloud,
                ["oplock"] = oplock,
            };
            if (survey) fields["survey"] = true;
            if (revision.HasValue) fields["revision"] = revision.Value;
            var reply = await rpc.CallAsync("env.report", fields, ct).ConfigureAwait(false);

            var probe = new OwnedSound(Path.Combine(game.Sounds, "probe"), game.Key);
            switch (GameSettings.RequiredText(reply, "decision"))
            {
                case "probeCloud" when cloud == "pending":
                    cloud = Result(await environment.ProbeOpenAsync(DetectorKind.CloudFiles, probe, ct).ConfigureAwait(false));
                    break;
                case "probeOplock" when survey: return "defer";
                case "probeOplock" when oplock == "pending":
                    oplock = Result(await environment.ProbeOpenAsync(DetectorKind.Oplock, probe, ct).ConfigureAwait(false));
                    break;
                case "cloudfiles" when cloud == "detected":
                    if (survey)
                    {
                        fields.Remove("survey");
                        var committed = await rpc.CallAsync("env.report", fields, ct).ConfigureAwait(false);
                        if (GameSettings.RequiredText(committed, "decision") != "cloudfiles") return null;
                    }
                    return "cloudfiles";
                case "oplock" when oplock == "detected": return "oplock";
                case "unavailable": return null;
                default: throw new InvalidDataException("Invalid detector selection.");
            }
        }
        return null;
    }

    private static string Result(ProbeResult result) => result.Outcome == ProbeOutcome.Detected ? "detected" : "failed";

    private static async Task<byte[]> ReadFilterAsync(string original, CancellationToken ct)
    {
        using var input = LocalFiles.Read(original);
        if (input.Length > HostRpc.MaxConfigBytes) throw new InvalidDataException("The original filter is too large.");
        byte[] buffer = new byte[input.Length];
        await input.ReadExactlyAsync(buffer, ct).ConfigureAwait(false);
        return buffer;
    }

    private static async Task UploadFilterAsync(string? original, HostRpc rpc, CancellationToken ct)
    {
        if (original is not null)
        {
            var bytes = await ReadFilterAsync(original, ct).ConfigureAwait(false);
            await rpc.UploadAsync("filter", bytes, ct).ConfigureAwait(false);
        }
    }

    private async Task<GenerationPlan?> PlanAsync(GameSettings game, string detector, FilterPublisher publisher, long? revision, HostRpc rpc, CancellationToken ct)
    {
        await UploadFilterAsync(game.OriginalFilter, rpc, ct).ConfigureAwait(false);
        Guid generation = Guid.NewGuid();
        var directory = publisher.SoundDirectory(generation);
        Dictionary<string, object> fields = new()
        {
            ["game"] = game.Key,
            ["soundDirectory"] = directory,
            ["originalFilename"] = game.OriginalFilter is null ? HostRpc.Null : Path.GetFileName(game.OriginalFilter),
        };
        if (revision.HasValue) fields["revision"] = revision.Value;
        if (game.RecoveryHash is not null) fields["recovery"] = true;
        var plan = await rpc.CallAsync("filters.plan", fields, ct).ConfigureAwait(false);
        if (game.RecoveryHash is { } expected &&
            expected != (GameSettings.Text(plan, "sourceSha256") ?? "template"))
            return null;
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
        return new GenerationPlan(game.Id, generation, plan.GetProperty("filter"u8).GetBytesFromBase64(),
            GameSettings.Text(plan, "sourceSha256"), sounds);
    }

    private ApprovedAudioInput ResolveAudio(GameSettings game, JsonElement sound)
    {
        var kind = GameSettings.RequiredText(sound, "kind");
        if (kind == "default") return new ApprovedAudioInput();
        var value = GameSettings.RequiredText(sound, "value");
        if (kind == "original" && game.OriginalFilter is not null)
            return new ApprovedAudioInput(OriginalAudio(game, value));
        var path = kind switch
        {
            "local" => GameSettings.LocalPath(value),
            "uploaded" => GameSettings.LocalPath(Path.Combine(uploads, GameSettings.Filename(value))),
            _ => throw new InvalidDataException("Unexpected sound input."),
        };
        if (game.Installations.Any(install => GameSettings.Contains(install, path)))
            throw new InvalidDataException("Game assets are outside the approved inputs.");
        return new ApprovedAudioInput(path);
    }

    internal static string OriginalAudio(GameSettings game, string value)
    {
        try
        {
            // A downloaded filter cannot authorize an arbitrary local file or a network request.
            if (Path.IsPathRooted(value) && (!Path.IsPathFullyQualified(value) || !char.IsAsciiLetter(value[0])))
                throw new InvalidDataException();
            var extension = Path.GetExtension(value);
            if (!extension.Equals(".wav", StringComparison.OrdinalIgnoreCase) &&
                !extension.Equals(".mp3", StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException();
            var folder = game.GameDirectory;
            var path = Path.GetFullPath(value, folder);
            if (!GameSettings.Contains(folder, path) || path.AsSpan(2).Contains(':') ||
                game.Installations.Any(install => GameSettings.Contains(install, path)) ||
                new DriveInfo(path[..3]).DriveType != DriveType.Fixed)
                throw new InvalidDataException();

            LocalFiles.ValidateOriginal(path);
            return path;
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or
            ArgumentException or NotSupportedException or System.Security.SecurityException or EntryPointNotFoundException)
        {
            throw new BootstrapException("sound.invalid_audio");
        }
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
    internal bool AssetsChanged => publisher.AssetsChanged();
    public void EnableObservations() => relay.Enable();
    public void DisableObservations() => relay.Disable();

    public async Task RecheckAsync(CancellationToken ct)
    {
        if (cloud is not null && await cloud.RecheckAsync(ct).ConfigureAwait(false) != CloudStatus.Running)
            throw new BootstrapException(cloud.ProblemCode ?? "source.cloudfiles.root_missing");
        if (detectors.OfType<OplockWatch>().Any(watch => watch.Completion.IsCompleted))
            throw new BootstrapException("source.oplock.worker_stalled");
    }

    internal async Task CheckHealthAsync(CancellationToken ct)
    {
        try { await RecheckAsync(ct).ConfigureAwait(false); }
        catch (BootstrapException ex) { relay.Report(ex.Code); }
    }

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
