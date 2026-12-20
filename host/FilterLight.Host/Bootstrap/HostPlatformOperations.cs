using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;

namespace FilterLight.Host.Bootstrap;

internal sealed partial class HostApplication
{
    private static readonly string[] GameSections = ["games", "sources", "filters", "sounds"];

    private ulong NextGeneration() => (ulong)Interlocked.Increment(ref generation);

    private void UpdateExecutableBindings(Dictionary<string, GameSettings?> games)
    {
        var candidates = new HashSet<string>(games.Values.OfType<GameSettings>().SelectMany(game => game.Executables), StringComparer.OrdinalIgnoreCase);
        Volatile.Write(ref executables, candidates);
        Volatile.Write(ref processFacts, makeProcessFacts(candidates));
    }

    private async Task InstallActivityAsync(string key, GameSettings? game, SourceStart source, ulong sourceGeneration,
        bool activate, CancellationToken ct)
    {
        try
        {
            await ReportSourceAsync(key, game, source, sourceGeneration, ct).ConfigureAwait(false);
            if (source.Fault is { } code) ObservationRelay.Report(rpc, key, sourceGeneration, source.Detector, code);
            var context = game is null ? null : GameContextWatch.Create(game, sourceGeneration, rpc, NextGeneration);
            var activity = new HostGameActivity(source, context);
            activities[key] = activity;
            if (activate) activity.Start(foreground.Token);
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
        if (method is not ("settings.changed" or "filters.inspect" or "filters.generate" or "filters.regenerate" or
            "sources.restart" or "sources.recheck" or "sounds.import" or "sounds.restore" or "sounds.preview" or "sounds.upload.finish"))
            throw new BootstrapException("rpc.method_not_found");
        var adapter = sources as IPlatformGameAssets ?? throw new BootstrapException("host.capability_missing");
        await transition.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            var projection = await FetchSettingsAsync(fields, ct).ConfigureAwait(false);
            await AdoptSettingsAsync(projection, ct).ConfigureAwait(false);
            if (method == "settings.changed") return new { };
            var key = GameSettings.RequiredText(fields, "game");
            if (!GameSettings.GameKeys.Contains(key, StringComparer.Ordinal)) throw new BootstrapException("rpc.invalid_params");
            var game = GameSettings.Read(committed, key, assets);
            if (method == "filters.inspect")
            {
                var path = GameSettings.RequiredText(fields, "path");
                WindowsGameSources.AuthorizeInspectPath(game, path);
                return await adapter.InspectAsync(game, revision, rpc, ct).ConfigureAwait(false);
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
                    await adapter.PreviewAsync(game, name, ct).ConfigureAwait(false);
                    return new { };
                }
                if (method == "sounds.restore")
                    return await RestoreAndRearmAsync(adapter, key, game, name, ct).ConfigureAwait(false);
                VerifyImportPath(key, name, GameSettings.RequiredText(fields, "path"));
            }
            if (!GameSettings.Enabled(committed, key)) throw new BootstrapException("host.capability_missing");
            await ReplaceSourceAsync(adapter, key, game, publish: method != "sources.restart", ct).ConfigureAwait(false);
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

    private async Task AdoptSettingsAsync(JsonElement projection, CancellationToken ct)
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

        var changed = GameSettings.GameKeys.Where(key => GameSettings.Enabled(committed, key) != GameSettings.Enabled(projection, key) ||
            GameSettings.Enabled(projection, key) && GameSections.Any(section => !SameSection(committed, projection, section, key))).ToArray();
        foreach (var key in changed)
            if (activities.TryGetValue(key, out var value)) value.StopObservations();
        var games = ReadGameSettings(projection);
        UpdateExecutableBindings(games);
        foreach (var key in changed)
        {
            await RetireAsync(key).ConfigureAwait(false);
            var enabled = games.TryGetValue(key, out var game);
            var source = new SourceStart(enabled ? "unavailable" : "off", [], Fault: enabled && game is null ? "host.capability_missing" : null);
            await InstallActivityAsync(key, game, source, NextGeneration(), activate: true, ct).ConfigureAwait(false);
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

    private async Task ReplaceSourceAsync(IPlatformGameAssets adapter, string key, GameSettings game, bool publish, CancellationToken ct)
    {
        var previous = activities.TryGetValue(key, out var prior) && prior.Source.Running is not null;
        await RetireAsync(key).ConfigureAwait(false);
        // Acknowledge the retired observation generation before changing any files.
        await ReportSourceAsync(key, game, new SourceStart("unavailable", []), NextGeneration(), ct).ConfigureAwait(false);
        var sourceGeneration = NextGeneration();
        var source = await adapter.ReplaceAsync(game, sourceGeneration, revision, publish, rpc, ct).ConfigureAwait(false);
        if (source.Fault is not null && publish && previous)
        {
            var recovered = await adapter.ReplaceAsync(game, sourceGeneration, revision, publish: false, rpc, ct).ConfigureAwait(false);
            await InstallActivityAsync(key, game, recovered, sourceGeneration, activate: true, ct).ConfigureAwait(false);
            throw new BootstrapException(source.Fault);
        }
        await InstallActivityAsync(key, game, source, sourceGeneration, activate: true, ct).ConfigureAwait(false);
        if (source.Fault is { } fault) throw new BootstrapException(fault);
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
