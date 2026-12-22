using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Discovery;

namespace FilterLight.Host.Bootstrap;

internal sealed partial class HostApplication
{
    private readonly HomeAssistantDiscovery homeDiscovery = new();
    private readonly HomeAssistantDiscovery wledDiscovery = HomeAssistantDiscovery.ForLighting(hueBridge: false);
    private readonly HomeAssistantDiscovery hueDiscovery = HomeAssistantDiscovery.ForLighting(hueBridge: true);
    private static readonly string[] GameSections = ["games", "sources", "filters", "sounds"];

    private ulong NextGeneration() => (ulong)Interlocked.Increment(ref generation);

    private int pollMilliseconds = 1000;

    private void UpdateExecutableBindings(Dictionary<string, GameSettings?> games)
    {
        var candidates = new HashSet<string>(games.Values.OfType<GameSettings>().SelectMany(game => game.Executables), StringComparer.OrdinalIgnoreCase);
        Volatile.Write(ref pollMilliseconds, games.Values.OfType<GameSettings>().Select(game => game.ProcessPollMs).DefaultIfEmpty(1000).Min());
        Volatile.Write(ref executables, candidates);
        Volatile.Write(ref processFacts, makeProcessFacts(candidates));
    }

    private async Task<string?> InstallActivityAsync(string key, GameSettings? game, SourceStart source, ulong sourceGeneration,
        bool activate, CancellationToken ct)
    {
        try
        {
            try { await ReportSourceAsync(key, game, source, sourceGeneration, ct).ConfigureAwait(false); }
            catch (BootstrapException ex) when (source.Running is { } stale && ex.Code == "rpc.stale_generation")
            {
                // Both startup and rearm can encounter a published generation
                // whose event bindings are older than the committed config.
                source = new SourceStart("unavailable", [], Fault: "filter.source_changed");
                await stale.DisposeAsync().ConfigureAwait(false);
                sourceGeneration = NextGeneration();
                await ReportSourceAsync(key, game, source, sourceGeneration, ct).ConfigureAwait(false);
            }
            if (source.Fault is { } code)
                ObservationRelay.Report(rpc, key, sourceGeneration, source.Detector,
                    code.StartsWith("rpc.", StringComparison.Ordinal) ? "host.capability_missing" : code);
            var context = game is null ? null : GameContextWatch.Create(game, sourceGeneration, rpc, NextGeneration);
            var activity = new HostGameActivity(source, context);
            activities[key] = activity;
            if (activate) activity.Start(foreground.Token);
            return source.Fault;
        }
        catch
        {
            if (source.Running is not null) await source.Running.DisposeAsync().ConfigureAwait(false);
            throw;
        }
    }

    private Task<JsonElement> ReportSourceAsync(string key, GameSettings? game, SourceStart source, ulong sourceGeneration,
        CancellationToken ct) => rpc.CallAsync("sources.status", new()
        {
            ["game"] = key,
            ["detector"] = source.Detector,
            ["fileIds"] = source.FileIds,
            ["executables"] = game?.Executables ?? [],
            ["sourceGeneration"] = sourceGeneration,
            ["running"] = source.Running is not null,
        }, ct);

    private async Task<object> ExecutePlatformAsync(string method, JsonElement fields, CancellationToken ct)
    {
        if (method == "games.discover")
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeout.CancelAfter(TimeSpan.FromSeconds(6));
            return await findGames(timeout.Token).WaitAsync(timeout.Token).ConfigureAwait(false);
        }
        if (method == "discovery.scan")
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeout.CancelAfter(TimeSpan.FromSeconds(6));
            if (GameSettings.Text(fields, "service") == "all")
            {
                var scans = await Task.WhenAll(homeDiscovery.ScanAsync(timeout.Token),
                    wledDiscovery.ScanAsync(timeout.Token), hueDiscovery.ScanAsync(timeout.Token)).ConfigureAwait(false);
                string[] services = ["ha", "wled", "hue"];
                var servers = scans.SelectMany((scan, index) => scan.Servers.Select(server =>
                {
                    var fields = new Dictionary<string, string>
                    {
                        ["url"] = server.Url,
                        ["name"] = server.Name,
                        ["service"] = services[index],
                    };
                    if (server.Uuid != null) fields["uuid"] = server.Uuid;
                    return fields;
                })).ToArray();
                return new { urls = scans[0].Urls, status = servers.Length > 0 ? "ok" : scans[0].Status, servers };
            }
            Func<CancellationToken, Task<string[]>> scan = GameSettings.Text(fields, "service") switch
            {
                null => findHomeAssistant,
                "wled" => wledDiscovery.FindAsync,
                "hue" => hueDiscovery.FindAsync,
                _ => throw new BootstrapException("rpc.invalid_params"),
            };
            return new { urls = await scan(timeout.Token).ConfigureAwait(false) };
        }
        if (method is not ("settings.changed" or "filters.inspect" or "filters.generate" or "filters.regenerate" or
            "sources.restart" or "sources.recheck" or "sounds.folders" or "sounds.import" or "sounds.restore" or "sounds.preview" or "sounds.upload.finish"))
            throw new BootstrapException("rpc.method_not_found");
        var adapter = sources as IPlatformGameAssets ?? throw new BootstrapException("host.capability_missing");
        await transition.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            var projection = await FetchSettingsAsync(fields, ct).ConfigureAwait(false);
            await AdoptSettingsAsync(adapter, projection, ct).ConfigureAwait(false);
            if (method == "settings.changed") return new { };
            var key = GameSettings.RequiredText(fields, "game");
            if (!GameSettings.GameKeys.Contains(key, StringComparer.Ordinal)) throw new BootstrapException("rpc.invalid_params");
            var game = GameSettings.Read(committed, key, assets, folderSurvey: method == "sounds.folders");
            if (method == "sounds.folders")
            {
                if (adapter is not WindowsGameSources windows) throw new BootstrapException("host.capability_missing");
                var source = GameSettings.Property(GameSettings.Property(committed, "sources"), key);
                var configured = GameSettings.Text(source, "soundsDir");
                if (configured != null) game = game with { Sounds = configured, ManualSounds = true };
                return await windows.FoldersAsync(game, GameSettings.Text(fields, "path"), ct).ConfigureAwait(false);
            }
            if (method == "filters.inspect")
            {
                var path = GameSettings.RequiredText(fields, "path");
                var filter = GameSettings.Property(GameSettings.Property(committed, "filters"), key);
                bool compare = GameSettings.Property(fields, "coverage").ValueKind == JsonValueKind.True &&
                    GameSettings.Property(filter, "bindings") is { ValueKind: JsonValueKind.Array } bindings && bindings.GetArrayLength() > 0;
                game = WindowsGameSources.InspectionSettings(game, path, compare);
                return await adapter.InspectAsync(game, revision, fields, rpc, ct).ConfigureAwait(false);
            }
            if (method == "sources.recheck")
            {
                await adapter.RecheckAsync(game, revision, rpc, ct).ConfigureAwait(false);
                if (activities.TryGetValue(key, out var current) && current.Source.Running is { } source)
                    await source.RecheckAsync(ct).ConfigureAwait(false);
                return new { };
            }
            if (method is "sounds.import" or "sounds.restore" or "sounds.preview" or "sounds.upload.finish")
            {
                var name = GameSettings.Filename(GameSettings.RequiredText(fields, "eventName"));
                if (!HasCommittedEvent(key, name)) throw new BootstrapException("rpc.invalid_params");
                if (method == "sounds.upload.finish")
                {
                    _ = GameSettings.Filename(GameSettings.RequiredText(fields, "name"));
                    var bytes = await rpc.DownloadAsync(TransferId(fields, "data"), AudioImporter.Limit, ct).ConfigureAwait(false);
                    var uploadedAssetId = await adapter.UploadAsync(bytes, ct).ConfigureAwait(false);
                    return new { uploadedAssetId };
                }
                if (method == "sounds.preview")
                {
                    using var preview = CancellationTokenSource.CreateLinkedTokenSource(ct);
                    // Owned audio is normalized to at most ten seconds. Give
                    // playback a short allowance to load and stop the clip.
                    preview.CancelAfter(TimeSpan.FromSeconds(12));
                    await adapter.PreviewAsync(game, name, preview.Token).ConfigureAwait(false);
                    preview.Token.ThrowIfCancellationRequested();
                    return new { };
                }
                if (method == "sounds.restore")
                    return await RestoreAndRearmAsync(adapter, key, game, name, ct).ConfigureAwait(false);
                VerifyImportPath(key, name, GameSettings.RequiredText(fields, "path"));
            }
            if (!GameSettings.Enabled(committed, key)) throw new BootstrapException("host.capability_missing");
            var fault = await ReplaceSourceAsync(adapter, key, game, revision, publish: method != "sources.restart", ct).ConfigureAwait(false);
            if (fault is not null) throw new BootstrapException(fault);
            return new { };
        }
        finally { transition.Release(); }
    }

    private async Task<JsonElement> FetchSettingsAsync(JsonElement fields, CancellationToken ct)
    {
        var bytes = await rpc.DownloadAsync(TransferId(fields, "config"), HostRpc.MaxConfigBytes, ct).ConfigureAwait(false);
        using var snapshot = JsonDocument.Parse(bytes);
        var root = snapshot.RootElement;
        if (root.ValueKind != JsonValueKind.Object || !root.TryGetProperty("revision"u8, out _))
            throw new BootstrapException("rpc.invalid_params");
        return root.Clone();
    }

    private static long TransferId(JsonElement fields, string key)
    {
        var id = GameSettings.Property(fields, key);
        if (id.ValueKind != JsonValueKind.Number || !id.TryGetInt64(out long value) || value is <= 0 or > 9007199254740991)
            throw new BootstrapException("rpc.invalid_params");
        return value;
    }

    private async Task AdoptSettingsAsync(IPlatformGameAssets adapter, JsonElement projection, CancellationToken ct)
    {
        var projectedRevision = projection.GetProperty("revision"u8).GetInt64();
        if (projectedRevision < observedRevision || projectedRevision > 9007199254740991) throw new BootstrapException("rpc.busy");
        observedRevision = projectedRevision;
        if (projectedRevision == revision)
        {
            // Startup may have received a narrower projection of this revision.
            foreach (var section in GameSections)
            {
                var previous = GameSettings.Property(committed, section);
                var incoming = GameSettings.Property(projection, section);
                if (previous.ValueKind != JsonValueKind.Undefined &&
                    (incoming.ValueKind == JsonValueKind.Undefined || !JsonElement.DeepEquals(previous, incoming)))
                    throw new BootstrapException("rpc.invalid_params");
            }
            committed = projection;
            return;
        }

        static int IniSeconds(JsonElement config) => GameSettings.Interval(GameSettings.Property(config, "health"), "gameSettingsIntervalSec", 5, 300, 30);
        var changed = GameSettings.GameKeys.Where(key => GameSettings.Enabled(committed, key) != GameSettings.Enabled(projection, key) ||
            GameSettings.Enabled(projection, key) && (IniSeconds(committed) != IniSeconds(projection) ||
                GameSections.Any(section => !SameSection(committed, projection, section, key)))).ToArray();
        foreach (var key in changed)
            if (activities.TryGetValue(key, out var value)) value.StopObservations();
        var games = ReadGameSettings(projection);
        UpdateExecutableBindings(games);
        foreach (var key in changed)
        {
            if (games.TryGetValue(key, out var game) && game is not null)
            {
                // Reopen the already published generation with the newly
                // committed settings. Automatic recovery waits for a stable snapshot.
                await ReplaceSourceAsync(adapter, key, game, projectedRevision, publish: false, ct).ConfigureAwait(false);
                continue;
            }

            await RetireAsync(key).ConfigureAwait(false);
            var source = games.ContainsKey(key)
                ? new SourceStart("unavailable", [], Fault: "host.capability_missing")
                : new SourceStart("off", []);
            await InstallActivityAsync(key, null, source, NextGeneration(), activate: true, ct).ConfigureAwait(false);
        }
        committed = projection;
        revision = projectedRevision;
    }

    private static bool SameSection(JsonElement previous, JsonElement update, string section, string game)
    {
        var left = GameSettings.Property(GameSettings.Property(previous, section), game);
        var right = GameSettings.Property(GameSettings.Property(update, section), game);
        if (left.ValueKind == JsonValueKind.Undefined || right.ValueKind == JsonValueKind.Undefined)
            return left.ValueKind == right.ValueKind;
        return JsonElement.DeepEquals(left, right);
    }

    private bool HasCommittedEvent(string key, string eventName)
    {
        var filter = GameSettings.Property(GameSettings.Property(committed, "filters"), key);
        var bindings = GameSettings.Property(filter, "bindings");
        return bindings.ValueKind == JsonValueKind.Array &&
            bindings.EnumerateArray().Any(binding => GameSettings.Text(binding, "eventName") == eventName);
    }

    private void VerifyImportPath(string key, string eventName, string requested)
    {
        var gameSounds = GameSettings.Property(GameSettings.Property(committed, "sounds"), key);
        var sound = GameSettings.Property(gameSounds, eventName);
        var configured = GameSettings.Text(GameSettings.Property(GameSettings.Property(sound, "custom"), "source"), "localPath");
        if (GameSettings.Text(sound, "mode") != "custom" || configured is null ||
            !requested.Equals(configured, StringComparison.OrdinalIgnoreCase))
            throw new BootstrapException("rpc.invalid_params");
    }

    private async Task RetireAsync(string key)
    {
        if (activities.TryRemove(key, out var old)) await old.DisposeAsync().ConfigureAwait(false);
    }

    private async Task<string?> ReplaceSourceAsync(IPlatformGameAssets adapter, string key, GameSettings game,
        long settingsRevision, bool publish, CancellationToken ct)
    {
        var previous = activities.TryGetValue(key, out var prior) && prior.Source.Running is not null;
        await RetireAsync(key).ConfigureAwait(false);
        // Acknowledge the retired observation generation before changing any files.
        await ReportSourceAsync(key, game, new SourceStart("unavailable", []), NextGeneration(), ct).ConfigureAwait(false);
        var sourceGeneration = NextGeneration();
        var source = await StartReplacementAsync(adapter, game, sourceGeneration, settingsRevision, publish, ct).ConfigureAwait(false);
        var failure = source.Fault;
        if (failure is not null && publish && previous)
            source = await StartReplacementAsync(adapter, game, sourceGeneration, settingsRevision, publish: false, ct).ConfigureAwait(false);

        var installedFault = await InstallActivityAsync(key, game, source, sourceGeneration, activate: true, ct).ConfigureAwait(false);
        return failure ?? installedFault;
    }

    private async Task<SourceStart> StartReplacementAsync(IPlatformGameAssets adapter, GameSettings game,
        ulong sourceGeneration, long settingsRevision, bool publish, CancellationToken ct)
    {
        try
        {
            var source = await adapter.ReplaceAsync(game, sourceGeneration, settingsRevision, publish, rpc, ct).ConfigureAwait(false);
            if (source.Running is null && source.Detector != "off" && source.Fault is null)
                return source with { Fault = "host.capability_missing" };
            return source;
        }
        catch (Exception ex) when (PlatformCallbacks.CanIsolate(ex))
        {
            Trace.TraceError("FilterLight could not start a replacement source (host.capability_missing).");
            return new SourceStart("unavailable", [], Fault: "host.capability_missing");
        }
    }

    private async Task<object> RestoreAndRearmAsync(IPlatformGameAssets adapter, string key, GameSettings game,
        string eventName, CancellationToken ct)
    {
        var previous = activities.TryGetValue(key, out var active) ? active.Source : null;
        await RetireAsync(key).ConfigureAwait(false);
        await ReportSourceAsync(key, game, new SourceStart("unavailable", []), NextGeneration(), ct).ConfigureAwait(false);
        var sourceGeneration = NextGeneration();
        try { await adapter.RestoreAsync(game, previous?.Detector ?? "unavailable", eventName, ct).ConfigureAwait(false); }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException)
        {
            throw new BootstrapException("sound.restore_failed");
        }
        finally
        {
            if (!ct.IsCancellationRequested)
            {
                var repaired = await adapter.ReplaceAsync(game, sourceGeneration, revision, publish: false, rpc, ct).ConfigureAwait(false);
                await InstallActivityAsync(key, game, repaired, sourceGeneration, activate: true, ct).ConfigureAwait(false);
            }
        }
        return new { };
    }
}
