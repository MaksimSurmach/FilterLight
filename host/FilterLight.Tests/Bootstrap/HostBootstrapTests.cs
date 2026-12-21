using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Contracts.Generated;
using FilterLight.Host.Bootstrap;
using FilterLight.Interop;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;
using FilterLight.Platform.SystemEvents;
using Xunit;

namespace FilterLight.Tests.Bootstrap;

public sealed class HostBootstrapTests
{
    private static CancellationToken TestCancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task ShutdownCancelsPendingRefreshAndDrainsAnAcceptedConfigWrite()
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, TestProfile.EmptyConfig);
        core.AddBlob(44, [1]);
        var refreshing = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var cancelled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var writing = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        int reads = 0;
        var secrets = new TestSecrets
        {
            OnRead = async ct =>
            {
                Interlocked.Increment(ref reads);
                refreshing.TrySetResult();
                try { await Task.Delay(Timeout.InfiniteTimeSpan, ct); }
                finally { cancelled.TrySetResult(); }
            },
        };
        var store = new TestConfig(order)
        {
            BeforeWrite = async ct =>
            {
                writing.SetResult();
                await cancelled.Task.WaitAsync(ct);
                ct.ThrowIfCancellationRequested();
            },
        };
        await using var application = new HostApplication(core.Connect, store, secrets, new TestSources(order),
            workspace.Root, _ => new TestProcesses(workspace.Executable, workspace.ForeignExecutable));
        await application.StartAsync(TestCancellation);
        const string reference = "secret://targets/ha-oauth/fixture/v1";
        core.Notify("secrets.get", new { operationId = 1, reference });
        core.Notify("secrets.get", new { operationId = 2, reference });
        core.Notify("storage.write", new { operationId = 3, document = 44, expectedPrimary = (long?)null, backup = "SaveLastGood" });
        await Task.WhenAll(refreshing.Task, writing.Task).WaitAsync(TimeSpan.FromSeconds(4), TestCancellation);
        await application.StopAsync(TimeSpan.FromSeconds(5));
        Assert.True(cancelled.Task.IsCompletedSuccessfully);
        Assert.Equal(1, reads);
        AssertOrdered(order, "core.stop", "write", "storage.complete", "core.shutdown");
    }

    [Theory]
    [InlineData("secret://targets/ha-oauth/fixture/v1")]
    [InlineData("secret://targets/ordinary/v1")]
    public async Task FailureInEitherCredentialQueueReachesHostCompletion(string reference)
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, workspace.GameConfig);
        await using var application = new HostApplication(core.Connect, new TestConfig(order), new TestSecrets(),
            new TestSources(order), workspace.Root, _ => new TestProcesses(workspace.Executable, workspace.ForeignExecutable));
        await application.StartAsync(TestCancellation);
        var completion = application.WaitForCompletionAsync(TestCancellation);
        core.Notify("secrets.get", new { operationId = "bad-id", reference });
        await Assert.ThrowsAsync<InvalidOperationException>(() => completion.WaitAsync(TimeSpan.FromSeconds(4), TestCancellation));
        var error = await Assert.ThrowsAsync<BootstrapException>(() => application.StopAsync(TimeSpan.FromSeconds(5)));
        Assert.Equal("core.faulted", error.Code);
    }

    [Fact]
    public async Task StartupLoadsConfigBeforeSourcesAndFiltersProcessFacts()
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var store = new TestConfig(order) { Primary = new byte[HostRpc.ChunkBytes + 1], LastGood = [1] };
        var core = new TestCore(order, workspace.GameConfig);
        var sources = new TestSources(order);
        var process = new TestProcesses(workspace.Executable, workspace.ForeignExecutable);
        await using var application = new HostApplication(core.Connect, store, new TestSecrets(), sources, workspace.Root, _ => process);

        await application.StartAsync(TestCancellation);

        AssertOrdered(order, "core.init", "read.Primary", "chunk.primary.0", "chunk.primary.32768", "read.LastGood",
            "chunk.lastGood.0", "config.load", "source.start", "sources.status", "targets.start", "process.snapshot", "source.enable");
        var snapshot = core.Last("process.snapshot");
        Assert.EndsWith("Z", snapshot.GetProperty("startedAt"u8).GetString(), StringComparison.Ordinal);
        var fact = Assert.Single(snapshot.GetProperty("processes"u8).EnumerateArray());
        Assert.Equal(21u, fact.GetProperty("pid"u8).GetUInt32());
        Assert.Equal(workspace.Executable, fact.GetProperty("exePath"u8).GetString());
        Assert.EndsWith("Z", fact.GetProperty("processStartTime"u8).GetString(), StringComparison.Ordinal);
        Assert.Equal(1, snapshot.GetProperty("uninspected"u8).GetArrayLength());

        await application.StopAsync(TimeSpan.FromSeconds(3));
        AssertOrdered(order, "source.dispose", "core.stop", "core.shutdown");
    }

    [Fact]
    public async Task SystemReportsUseHostRpcAndStopBeforeTheCore()
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, TestProfile.EmptyConfig);
        var reported = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        async Task Watch(Func<SystemObservation, CancellationToken, ValueTask> publish, CancellationToken ct)
        {
            await publish(new SystemObservation.Suspended(), ct);
            await publish(new SystemObservation.Resumed(), ct);
            await publish(new SystemObservation.NetworkChanged(new NetworkReachability(Reachability.Reachable, Reachability.Offline)), ct);
            reported.SetResult();
            try { await Task.Delay(Timeout.InfiniteTimeSpan, ct); }
            finally { order.Enqueue("system.stop"); }
        }

        await using var application = new HostApplication(core.Connect, new TestConfig(order), new TestSecrets(), new TestSources(order),
            workspace.Root, _ => new TestProcesses(workspace.Executable, workspace.ForeignExecutable), Watch);
        await application.StartAsync(TestCancellation);
        await reported.Task.WaitAsync(TestCancellation);
        Assert.Equal(["suspended", "resumed", "networkChanged"], core.Requests
            .Where(item => item.Method == "system.report").Select(item => item.Fields.GetProperty("kind"u8).GetString()));
        Assert.InRange(core.Last("targets.start").GetProperty("utcOffsetMinutes"u8).GetInt32(), -840, 840);
        Assert.InRange(core.Last("system.report").GetProperty("utcOffsetMinutes"u8).GetInt32(), -840, 840);
        Assert.Equal("reachable", core.Last("system.report").GetProperty("lan"u8).GetString());
        Assert.Equal("offline", core.Last("system.report").GetProperty("internet"u8).GetString());
        await application.StopAsync(TimeSpan.FromSeconds(3));
        AssertOrdered(order, "targets.start", "system.report", "system.stop", "core.stop", "core.shutdown");
    }

    [Fact]
    public async Task StalledPumpCannotKeepSoundObservationsEnabledDuringShutdown()
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, workspace.GameConfig);
        var sources = new TestSources(order);
        var blockedPump = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        await using var application = new HostApplication(core.Connect, new TestConfig(order), new TestSecrets(), sources,
            workspace.Root, _ => new TestProcesses(workspace.Executable, workspace.ForeignExecutable), (_, _) => blockedPump.Task);
        await application.StartAsync(TestCancellation);
        Assert.NotNull(sources.Active);
        sources.Active.Emit(21, workspace.Executable);
        Assert.Contains(core.Observations, packet => packet.Observation.GetProperty("kind"u8).ValueEquals("fileOpen"u8));

        var shutdown = application.StopAsync(TimeSpan.FromSeconds(5));
        try
        {
            await sources.Active.Disposed.WaitAsync(TimeSpan.FromSeconds(2), TestCancellation);
            Assert.False(shutdown.IsCompleted);
            int before = core.Observations.Count(packet => packet.Observation.GetProperty("kind"u8).ValueEquals("fileOpen"u8));
            sources.Active.Emit(21, workspace.Executable);
            Assert.Equal(before, core.Observations.Count(packet => packet.Observation.GetProperty("kind"u8).ValueEquals("fileOpen"u8)));
            Assert.DoesNotContain("core.stop", order);
        }
        finally { blockedPump.TrySetResult(); }
        await shutdown;
        AssertOrdered(order, "source.disable", "source.dispose", "core.stop", "core.shutdown");
    }

    [Fact]
    public async Task RejectedConfigWriteCompletesWithoutChangingThePrimary()
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var store = new TestConfig(order) { Primary = [1, 2, 3], RejectWrite = true };
        var core = new TestCore(order, TestProfile.EmptyConfig);
        core.AddBlob(44, [5, 6]);
        core.AddBlob(45, store.Primary);
        await using var application = new HostApplication(core.Connect, store, new TestSecrets(), new TestSources(order), workspace.Root,
            _ => new TestProcesses(workspace.Executable, workspace.ForeignExecutable));
        await application.StartAsync(TestCancellation);

        var write = core.Expect("storage.complete");
        core.Notify("storage.write", new { operationId = 40, document = 44, expectedPrimary = 45, backup = "SaveLastGood" });
        var rejected = await write.WaitAsync(TestCancellation);
        Assert.Equal("PrimaryChanged", rejected.GetProperty("outcome"u8).GetString());
        Assert.Equal(new byte[] { 1, 2, 3 }, store.Primary);
        Assert.Equal(ConfigBackup.SaveLastGood, store.LastWrite?.Backup);
        Assert.Equal(new byte[] { 1, 2, 3 }, store.LastWrite!.ExpectedPrimary!.Value.ToArray());

        var read = core.Expect("storage.complete");
        core.Notify("storage.read", new { operationId = 41 });
        Assert.Equal("found", (await read.WaitAsync(TestCancellation)).GetProperty("primary"u8).GetString());
        Assert.Equal(new byte[] { 1, 2, 3 }, core.Last("config.chunk").GetProperty("data"u8).GetBytesFromBase64());
    }

    [Fact]
    public async Task CallbackRoutesTrustedPidAndChunkedSecret()
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, workspace.GameConfig);
        var process = new TestProcesses(workspace.Executable, workspace.ForeignExecutable);
        var secret = Enumerable.Repeat((byte)0x3e, HostRpc.ChunkBytes + 7).ToArray();
        await using var application = new HostApplication(core.Connect, new TestConfig(order), new TestSecrets(secret),
            new TestSources(order), workspace.Root, _ => process);
        await application.StartAsync(TestCancellation);

        var lookup = core.Expect("process.complete");
        core.Notify("process.lookup", new { operationId = 13, pid = 21 });
        var found = (await lookup.WaitAsync(TestCancellation)).GetProperty("process"u8);
        Assert.Equal(workspace.Executable, found.GetProperty("exePath"u8).GetString());
        lookup = core.Expect("process.complete");
        core.Notify("process.lookup", new { operationId = 14, pid = 22 });
        Assert.False((await lookup.WaitAsync(TestCancellation)).TryGetProperty("process"u8, out _));

        var request = core.Expect("secrets.complete");
        core.Notify("secrets.get", new { operationId = 15, reference = "secret://fixture/bootstrap/v1" });
        var complete = await request.WaitAsync(TestCancellation);
        var first = core.Last("secrets.chunk");
        Assert.Equal(0, first.GetProperty("offset"u8).GetInt32());
        Assert.Equal(HostRpc.ChunkBytes, complete.GetProperty("offset"u8).GetInt32());
        Assert.True(first.GetProperty("data"u8).GetBytesFromBase64().AsSpan().SequenceEqual(secret.AsSpan(0, HostRpc.ChunkBytes)));
        Assert.True(complete.GetProperty("data"u8).GetBytesFromBase64().AsSpan().SequenceEqual(secret.AsSpan(HostRpc.ChunkBytes)));
    }

    [Fact]
    public void ConfirmedGameSettingsRejectsGeneratedFilterCollisionAndInstallWrites()
    {
        using var workspace = new TestProfile();
        var conflict = JsonSerializer.SerializeToElement(new
        {
            games = new { poe1 = new { enabled = true, installPath = workspace.Install, myGamesPath = workspace.MyGames } },
            filters = new { poe1 = new { source = new { kind = "local", path = Path.Combine(workspace.MyGames, "original.filter") }, generatedName = "ORIGINAL.filter" } },
        });
        Assert.Throws<InvalidDataException>(() => GameSettings.Read(conflict, "poe1", workspace.Root));
        var installWrites = JsonSerializer.SerializeToElement(new
        {
            games = new { poe1 = new { enabled = true, installPath = workspace.Install, myGamesPath = Path.Combine(workspace.Install, "filters") } },
        });
        Assert.Throws<InvalidDataException>(() => GameSettings.Read(installWrites, "poe1", workspace.Root));
    }

    [Fact]
    public void OriginalAudioStaysInsideTheConfirmedGameFolder()
    {
        var root = Directory.CreateTempSubdirectory("FilterLight-References-");
        try
        {
            var folder = root.CreateSubdirectory("Game").FullName;
            var install = root.CreateSubdirectory(Path.Combine("Game", "install")).FullName;
            var sibling = root.CreateSubdirectory("GameOther").FullName;
            var game = GameSettings.Read(JsonSerializer.SerializeToElement(new
            {
                games = new { poe1 = new { enabled = true, installPath = install, myGamesPath = folder } }
            }), "poe1", root.FullName);
            foreach (string directory in new[] { folder, sibling, install })
                File.WriteAllBytes(Path.Combine(directory, "local.WAV"), [1]);
            File.WriteAllBytes(Path.Combine(folder, "settings.ini"), [2]);
            var allowed = Path.Combine(folder, "local.WAV");
            Assert.Equal(allowed, WindowsGameSources.OriginalAudio(game, allowed.Replace('\\', '/')));
            Assert.Equal(allowed, WindowsGameSources.OriginalAudio(game, "local.WAV"));
            foreach (string rejected in new[]
            {
                Path.Combine(sibling, "local.WAV"), Path.Combine(install, "local.WAV"),
                @"..\GameOther\local.WAV", "local.WAV:other.wav", "settings.ini", @"\local.WAV",
                "C:local.WAV", @"\\example.invalid\share\local.wav", @"\\.\pipe\audio.wav",
                @"\\?\" + allowed
            })
            {
                var error = Assert.Throws<BootstrapException>(() => WindowsGameSources.OriginalAudio(game, rejected));
                Assert.Equal("sound.invalid_audio", error.Code);
            }
        }
        finally { root.Delete(recursive: true); }
    }

    private static void AssertOrdered(ConcurrentQueue<string> queue, params string[] expected)
    {
        var entries = queue.ToArray();
        int next = 0;
        foreach (var marker in expected)
        {
            int position = Array.IndexOf(entries, marker, next);
            Assert.True(position >= 0, $"Missing ordered marker: {marker}");
            next = position + 1;
        }
    }
}

internal sealed class TestProfile : IDisposable
{
    internal string Root { get; } = Directory.CreateTempSubdirectory("FilterLight-Bootstrap-").FullName;
    internal string Install => Path.Combine(Root, "game");
    internal string MyGames => Path.Combine(Root, "my-games");
    internal string Executable => Path.Combine(Install, "PathOfExileSteam.exe");
    internal string ForeignExecutable => Path.Combine(Root, "foreign", "PathOfExileSteam.exe");

    internal JsonElement GameConfig => JsonSerializer.SerializeToElement(new
    {
        firstRun = false,
        games = new { poe1 = new { enabled = true, installPath = Install, myGamesPath = MyGames } },
    });
    internal static JsonElement EmptyConfig => JsonSerializer.SerializeToElement(new { firstRun = true, games = new { } });

    public void Dispose()
    {
        foreach (var file in Directory.EnumerateFiles(Root)) File.Delete(file);
        Directory.Delete(Root);
    }
}

internal sealed class TestProcesses(string executable, string foreign) : IProcessFacts
{
    internal static readonly DateTimeOffset Started = DateTimeOffset.UtcNow.AddMinutes(-1).ToOffset(TimeSpan.FromHours(-4));
    private readonly ProcessFact[] facts = [new(21, Started, executable), new(22, Started, foreign)];

    public Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken) =>
        Task.FromResult(new ProcessSnapshot(DateTimeOffset.UtcNow, facts, [23]));

    public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken) =>
        Task.FromResult(facts.SingleOrDefault(fact => fact.Pid == pid));
}

internal sealed class TestSources(ConcurrentQueue<string> order, bool announceDetector = false) : IGameSources
{
    internal TestSource? Active { get; private set; }
    public async Task<SourceStart> StartAsync(GameSettings game, ulong generation, HostRpc rpc, CancellationToken ct)
    {
        order.Enqueue("source.start");
        if (announceDetector)
        {
            var decision = await rpc.CallAsync("env.report", new()
            {
                ["game"] = game.Key,
                ["windowsSupported"] = true,
                ["cloudLibrary"] = true,
                ["driverRunning"] = true,
                ["driverDisabled"] = false,
                ["ntfs"] = true,
                ["outsideSyncRoots"] = true,
                ["soundAccess"] = true,
                ["gameAccess"] = true,
                ["cloud"] = "detected",
                ["oplock"] = "pending",
            }, ct);
            Assert.Equal("cloudfiles", decision.GetProperty("decision"u8).GetString());
        }
        Active = new TestSource(order, new ObservationRelay(game, generation, "cloudfiles", rpc));
        return new SourceStart("cloudfiles", ["currency"], Active);
    }
}

internal sealed class TestSource(ConcurrentQueue<string> order, ObservationRelay relay) : IRunningSource
{
    private readonly TaskCompletionSource disposed = new(TaskCreationOptions.RunContinuationsAsynchronously);
    internal Task Disposed => disposed.Task;
    public void EnableObservations() { relay.Enable(); order.Enqueue("source.enable"); }
    public void DisableObservations() { relay.Disable(); order.Enqueue("source.disable"); }
    public Task MaintainAsync(Func<bool> confirmedIdle, CancellationToken ct) => Task.CompletedTask;
    public ValueTask DisposeAsync()
    {
        relay.Disable();
        order.Enqueue("source.dispose");
        disposed.TrySetResult();
        return ValueTask.CompletedTask;
    }
    internal void Emit(uint pid, string image) => relay.Open(new FilterLight.Platform.Detectors.CloudFiles.CloudOpen(
        "currency", 1, pid, image, "synthetic", DateTimeOffset.UtcNow));
}

internal sealed class TestConfig(ConcurrentQueue<string> order) : IConfigStore
{
    internal Func<CancellationToken, Task>? BeforeWrite { get; init; }
    internal byte[]? Primary { get; init; }
    internal byte[]? LastGood { get; init; }
    internal bool RejectWrite { get; init; }
    internal CommitRequest? LastWrite { get; private set; }

    public Task<ReadResult> ReadAsync(ConfigSlot slot, CancellationToken ct)
    {
        order.Enqueue("read." + slot);
        var data = slot == ConfigSlot.Primary ? Primary : LastGood;
        return Task.FromResult(data is null ? new ReadResult(ReadStatus.Missing, default, null) : new ReadResult(ReadStatus.Found, data, null));
    }

    public async Task<WriteResult> WriteAsync(CommitRequest request, CancellationToken ct)
    {
        if (BeforeWrite != null) await BeforeWrite(ct);
        LastWrite = request;
        order.Enqueue("write");
        return RejectWrite
            ? new WriteResult(WriteStatus.Rejected, new StorageFault("storage.write_failed", StorageFailure.PriorDocumentChanged))
            : new WriteResult(WriteStatus.Committed, null);
    }
}

internal sealed class TestSecrets(byte[]? value = null) : ISecretStore
{
    internal Func<CancellationToken, Task>? OnRead { get; init; }
    public async Task<SecretLease> GetAsync(SecretRef reference, CancellationToken ct)
    {
        if (OnRead != null) await OnRead(ct);
        return value is null ? throw new SecretStoreException(StorageFailure.SecretUnavailable) : new SecretLease((byte[])value.Clone());
    }
    public Task<SecretRef> SetAsync(SecretId id, ReadOnlyMemory<byte> data, CancellationToken ct) => throw new NotSupportedException();
    public Task DeleteAsync(SecretRef reference, CancellationToken ct) => throw new NotSupportedException();
}

internal sealed class TestCore(ConcurrentQueue<string> order, JsonElement configuration) : ICoreClient
{
    private readonly ConcurrentDictionary<string, JsonElement> received = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<string, TaskCompletionSource<JsonElement>> waits = new(StringComparer.Ordinal);
    private readonly ConcurrentDictionary<long, byte[]> blobs = new();
    private Action<JsonElement>? notify;
    internal ConcurrentQueue<(string Method, JsonElement Fields)> Requests { get; } = new();
    internal ConcurrentQueue<(JsonElement Observation, int Bytes)> Observations { get; } = new();
    internal Func<string, JsonElement, Error?>? Reject { get; init; }

    internal ICoreClient Connect(Action<JsonElement> callback) { notify = callback; return this; }
    internal JsonElement Last(string method) => received[method];
    internal void AddBlob(long id, byte[] document) => blobs[id] = document;
    internal void Notify<T>(string method, T fields) => notify!(JsonSerializer.SerializeToElement(new { jsonrpc = "2.0", method, @params = fields }));
    internal Task<JsonElement> Expect(string method)
    {
        var completion = new TaskCompletionSource<JsonElement>(TaskCreationOptions.RunContinuationsAsynchronously);
        Assert.True(waits.TryAdd(method, completion));
        return completion.Task.WaitAsync(TimeSpan.FromSeconds(3));
    }

    public CoreStatus TryPush(ReadOnlySpan<byte> message)
    {
        using var value = JsonDocument.Parse(message.ToArray());
        Observations.Enqueue((value.RootElement.Clone(), message.Length));
        return CoreStatus.Ok;
    }

    public Task<RpcResponse> CallAsync(RpcRequest request, CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        var fields = JsonSerializer.SerializeToElement(request.Params?.AnythingMap);
        received[request.Method] = fields;
        Requests.Enqueue((request.Method, fields));
        order.Enqueue(request.Method == "config.chunk" ? $"chunk.{fields.GetProperty("slot"u8).GetString()}.{fields.GetProperty("offset"u8).GetInt32()}" : request.Method);
        if (waits.TryRemove(request.Method, out var waiter)) waiter.TrySetResult(fields);
        var id = new RpcResponseId { Integer = request.Id.Integer };
        if (Reject?.Invoke(request.Method, fields) is { } error)
            return Task.FromResult(new RpcResponse { Id = id, Jsonrpc = Jsonrpc.The20, Error = error });
        var result = request.Method switch
        {
            "config.load" => configuration,
            "core.stop" => JsonSerializer.SerializeToElement(new { stopped = true }),
            "host.read" => ReadBlob(fields),
            _ => JsonSerializer.SerializeToElement(new { }),
        };
        return Task.FromResult(new RpcResponse { Id = id, Jsonrpc = Jsonrpc.The20, Result = result });
    }

    private JsonElement ReadBlob(JsonElement fields)
    {
        var bytes = blobs[fields.GetProperty("blobId"u8).GetInt64()].AsMemory(fields.GetProperty("offset"u8).GetInt32());
        return JsonSerializer.SerializeToElement(new { data = bytes[..Math.Min(bytes.Length, HostRpc.ChunkBytes)], done = bytes.Length <= HostRpc.ChunkBytes });
    }

    internal CoreStatus ShutdownResult { get; init; } = CoreStatus.Ok;
    internal Exception? ShutdownError { get; init; }
    public Task<CoreStatus> ShutdownAsync(uint milliseconds)
    {
        order.Enqueue("core.shutdown");
        return ShutdownError is null ? Task.FromResult(ShutdownResult) : Task.FromException<CoreStatus>(ShutdownError);
    }
    public ValueTask DisposeAsync() => ValueTask.CompletedTask;
}
