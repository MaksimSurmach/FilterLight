using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Interop;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;

namespace FilterLight.Host.Bootstrap;

public interface IHostApplication
{
    Task StartAsync(CancellationToken ct);
    Task StopAsync(TimeSpan timeout);
}

internal sealed class HostApplication : IHostApplication, IAsyncDisposable
{
    private static readonly string[] Capabilities = ["storage", "secrets", "process", "src.filterSound", "env.checks"];
    private readonly ICoreClient core;
    private readonly HostRpc rpc;
    private readonly HostCallbacks callbacks;
    private readonly IConfigStore config;
    private readonly IGameSources sources;
    private readonly string assets;
    private readonly Func<IEnumerable<string>, IProcessFacts> makeProcessFacts;
    private readonly HashSet<string> executables = new(StringComparer.OrdinalIgnoreCase);
    private readonly List<IRunningSource> producers = [];
    private readonly SemaphoreSlim transition = new(1, 1);
    private readonly CancellationTokenSource foreground = new();
    private readonly CancellationTokenSource callbackLifetime = new();
    private Task? processPump;
    private Task? callbackPump;
    private Task? producerStop;
    private IProcessFacts? processFacts;
    private bool started;
    private bool initialized;
    private bool actorStopped;
    private bool closed;

    internal HostApplication(Func<Action<JsonElement>, ICoreClient> createCore, IConfigStore config, ISecretStore secrets,
        IGameSources sources, string assets, Func<IEnumerable<string>, IProcessFacts> makeProcessFacts)
    {
        this.config = config;
        this.sources = sources;
        this.assets = assets;
        this.makeProcessFacts = makeProcessFacts;
        core = createCore(OnNotification);
        rpc = new HostRpc(core);
        callbacks = new HostCallbacks(config, secrets, rpc, () => Volatile.Read(ref processFacts), TrustedProcess);
    }

    internal async Task WaitForCompletionAsync(CancellationToken ct)
    {
        var pumps = Task.WhenAny(processPump!, callbackPump!);
        var finished = await pumps.WaitAsync(ct).ConfigureAwait(false);
        try { await finished.ConfigureAwait(false); }
        catch (OperationCanceledException) when (foreground.IsCancellationRequested) { }
    }

    public async Task StartAsync(CancellationToken ct)
    {
        await transition.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (started || closed) throw new InvalidOperationException("The host application has already been used.");
            started = true;
            using var startup = CancellationTokenSource.CreateLinkedTokenSource(ct, foreground.Token);
            var token = startup.Token;
            callbackPump = callbacks.RunAsync(callbackLifetime.Token);
            await rpc.CallAsync("core.init", new()
            {
                ["os"] = System.Runtime.InteropServices.RuntimeInformation.OSDescription,
                ["hostVersion"] = typeof(HostApplication).Assembly.GetName().Version!.ToString(3),
                ["capabilities"] = Capabilities,
            }, token).ConfigureAwait(false);
            initialized = true;

            var primary = await LoadAsync(ConfigSlot.Primary, "primary", token).ConfigureAwait(false);
            var lastGood = await LoadAsync(ConfigSlot.LastGood, "lastGood", token).ConfigureAwait(false);
            var settings = await rpc.CallAsync("config.load", new() { ["primary"] = primary, ["lastGood"] = lastGood }, token).ConfigureAwait(false);

            var games = ReadGameSettings(settings);
            foreach (var game in games.Values.OfType<GameSettings>()) executables.UnionWith(game.Executables);
            Volatile.Write(ref processFacts, makeProcessFacts(executables));
            ulong generation = 0;
            foreach (var (key, game) in games)
            {
                generation++;
                var source = game is null
                    ? new SourceStart("unavailable", [], Fault: "host.capability_missing")
                    : await sources.StartAsync(game, generation, rpc, token).ConfigureAwait(false);
                if (source.Running is { } producer) producers.Add(producer);
                await rpc.CallAsync("sources.status", new()
                {
                    ["game"] = key,
                    ["detector"] = source.Detector,
                    ["fileIds"] = source.FileIds,
                    ["executables"] = game?.Executables ?? [],
                    ["sourceGeneration"] = generation,
                    ["running"] = source.Running is not null,
                }, token).ConfigureAwait(false);
                if (source.Fault is { } code) ObservationRelay.Report(rpc, key, generation, source.Detector, code);
            }

            var watcher = new ProcessWatcher(processFacts);
            await PublishProcessesAsync(await watcher.PollAsync(token).ConfigureAwait(false), token).ConfigureAwait(false);
            foreach (var producer in producers) producer.EnableObservations();
            processPump = watcher.RunAsync(PublishProcessesAsync, foreground.Token);
        }
        finally { transition.Release(); }
    }

    private Dictionary<string, GameSettings?> ReadGameSettings(JsonElement settings)
    {
        var result = new Dictionary<string, GameSettings?>(StringComparer.Ordinal);
        foreach (var key in GameSettings.GameKeys)
        {
            if (!GameSettings.Enabled(settings, key)) continue;
            try { result.Add(key, GameSettings.Read(settings, key, assets)); }
            catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or ArgumentException)
            {
                result.Add(key, null);
            }
        }
        return result;
    }

    private async Task<string> LoadAsync(ConfigSlot slot, string name, CancellationToken ct)
    {
        var result = await config.ReadAsync(slot, ct).ConfigureAwait(false);
        if (result.Status == ReadStatus.Found) await rpc.UploadAsync(name, result.Document, ct).ConfigureAwait(false);
        return HostCallbacks.ReadStatusName(result.Status);
    }

    private bool TrustedProcess(ProcessFact fact) => executables.Contains(fact.ExecutablePath);

    private async ValueTask PublishProcessesAsync(ProcessWatchUpdate update, CancellationToken ct)
    {
        if (update is not ProcessWatchUpdate.Observed(var snapshot))
        {
            await rpc.CallAsync("process.failed", [], ct).ConfigureAwait(false);
            return;
        }
        var trusted = snapshot.Processes.Where(TrustedProcess).ToArray();
        try
        {
            await rpc.CallAsync("process.snapshot", new()
            {
                ["startedAt"] = HostRpc.Utc(snapshot.StartedAt),
                ["processes"] = trusted.Select(HostCallbacks.EncodeProcess).ToArray(),
                ["uninspected"] = snapshot.UninspectedPids,
            }, ct).ConfigureAwait(false);
        }
        catch (CoreException error) when (error.Status == CoreStatus.TooLarge)
        {
            await rpc.CallAsync("process.failed", [], ct).ConfigureAwait(false);
            return;
        }
        var timestamp = Stopwatch.GetTimestamp();
        var age = DateTimeOffset.UtcNow - snapshot.StartedAt;
        bool confirmedIdle() => !ct.IsCancellationRequested && trusted.Length == 0 && snapshot.UninspectedPids.Count == 0 &&
            age >= TimeSpan.Zero && age + Stopwatch.GetElapsedTime(timestamp) < ProcessWatcher.PollInterval;
        foreach (var producer in producers) await producer.MaintainAsync(confirmedIdle, ct).ConfigureAwait(false);
    }

    private void OnNotification(JsonElement packet)
    {
        if (packet.GetProperty("method"u8).ValueEquals("sources.stop"u8))
        {
            _ = foreground.CancelAsync();
            return;
        }
        callbacks.Enqueue(packet);
    }

    public async Task StopAsync(TimeSpan timeout)
    {
        if (timeout <= TimeSpan.Zero || timeout.TotalMilliseconds > uint.MaxValue)
            throw new ArgumentOutOfRangeException(nameof(timeout));
        using var limit = new CancellationTokenSource(timeout);
        var start = Stopwatch.GetTimestamp();
        var ct = limit.Token;
        await transition.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            if (closed) return;
            producerStop ??= StopProducersAsync();
            await producerStop.WaitAsync(ct).ConfigureAwait(false);
            if (initialized && !actorStopped)
            {
                while (true)
                {
                    var reply = await rpc.CallAsync("core.stop", [], ct).ConfigureAwait(false);
                    if (reply.GetProperty("stopped"u8).GetBoolean()) break;
                    await Task.Delay(TimeSpan.FromMilliseconds(20), ct).ConfigureAwait(false);
                }
                actorStopped = true;
            }
            callbacks.Complete();
            bool callbackFailed = false;
            if (callbackPump is not null)
            {
                try { await callbackPump.WaitAsync(ct).ConfigureAwait(false); }
                catch (BootstrapException error) when (error.Code == "rpc.stopping")
                {
                    // The actor already stopped and rejected a terminal worker reply.
                }
                catch (Exception) when (callbackPump.IsFaulted) { callbackFailed = true; }
            }
            var remaining = timeout - Stopwatch.GetElapsedTime(start);
            if (remaining <= TimeSpan.Zero) throw new BootstrapException("core.unresponsive");
            var status = await core.ShutdownAsync((uint)Math.Ceiling(remaining.TotalMilliseconds)).ConfigureAwait(false);
            if (status != CoreStatus.Ok) throw new CoreException(status, "core.unresponsive");
            closed = true;
            if (callbackFailed) throw new BootstrapException("core.faulted");
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { throw new BootstrapException("core.unresponsive"); }
        finally { transition.Release(); }
    }

    private async Task StopProducersAsync()
    {
        await foreground.CancelAsync().ConfigureAwait(false);
        try
        {
            if (processPump is not null) await processPump.ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (foreground.IsCancellationRequested) { }
        catch (Exception ex) when (ex is CoreException or BootstrapException or TimeoutException)
        {
            // After a process reporting fault, still release every native source before the core.
        }
        finally { await Task.WhenAll(producers.Select(source => source.DisposeAsync().AsTask())).ConfigureAwait(false); }
    }

    public async ValueTask DisposeAsync()
    {
        try { await StopAsync(TimeSpan.FromSeconds(5)).ConfigureAwait(false); }
        finally
        {
            if (closed)
            {
                await core.DisposeAsync().ConfigureAwait(false);
                rpc.Dispose();
                callbackLifetime.Dispose();
                foreground.Dispose();
                transition.Dispose();
            }
        }
    }
}
