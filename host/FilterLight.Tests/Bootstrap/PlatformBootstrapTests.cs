using System;
using System.Collections.Concurrent;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Contracts.Generated;
using FilterLight.Host.Bootstrap;
using FilterLight.Interop;
using FilterLight.Platform.Storage;
using Xunit;

namespace FilterLight.Tests.Bootstrap;

public sealed class PlatformBootstrapTests
{
    private static CancellationToken TestCancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task PreviewRequiresAnExistingLocalSiblingAndNeverSelectsTheGeneratedCopy()
    {
        using var profile = new TestProfile();
        var game = GameSettings.Read(Projection(profile, 1, profile.Install), "poe1", profile.Root);
        Directory.CreateDirectory(profile.MyGames);
        try
        {
            var sibling = Path.Combine(profile.MyGames, "Strict.filter");
            await File.WriteAllTextAsync(sibling, "Show\n", TestCancellation);
            await File.WriteAllTextAsync(game.GeneratedFilter!, "Show\n", TestCancellation);
            Assert.Equal(sibling, WindowsGameSources.InspectionSettings(game, sibling, true).OriginalFilter);
            Assert.Equal(Original(profile), game.OriginalFilter);
            Assert.Throws<BootstrapException>(() => WindowsGameSources.InspectionSettings(game, sibling, false));
            foreach (var path in new[] { game.GeneratedFilter!, Path.Combine(profile.Install, "outside.filter"),
                Path.Combine(profile.MyGames, "missing.filter"), sibling + ".exe", Path.Combine(profile.MyGames, "..", "Strict.filter") })
                Assert.Throws<BootstrapException>(() => WindowsGameSources.InspectionSettings(game, path, true));
        }
        finally { Directory.Delete(profile.MyGames, recursive: true); }
    }

    [Fact]
    public async Task InspectionIsLimitedToTheCommittedFilterAndGenerationRearmsOwnedSources()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = Projection(profile, 1, profile.Install);
        var core = new TestCore(order, configuration);
        var sources = new FixtureAssets(order);
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(configuration));
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        var foreign = await Request(core, 1, "filters.inspect", new { game = "poe1", config = 1, path = profile.Executable });
        Assert.Equal("rpc.invalid_params", ErrorCode(foreign));
        Assert.DoesNotContain("inspect", order);

        var approved = await Request(core, 2, "filters.inspect", new { game = "poe1", config = 1, path = Original(profile) });
        Assert.Equal("fixture", approved.GetProperty("result"u8).GetProperty("blocks"u8)[0].GetProperty("blockId"u8).GetString());

        var generated = await Request(core, 3, "filters.regenerate", new { game = "poe1", config = 1 });
        Assert.True(generated.TryGetProperty("result"u8, out _));
        var entries = order.ToArray();
        Assert.True(Array.IndexOf(entries, "source.dispose") < Array.IndexOf(entries, "publish"));
        Assert.True(Array.IndexOf(entries, "publish") < Array.LastIndexOf(entries, "source.enable"));
        Assert.Equal(1, sources.LastRevision);
    }

    [Fact]
    public async Task CommittedSettingsRetirePreviousBindingsAndRejectOlderRequests()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var initial = Projection(profile, 1, profile.Install);
        var newInstall = Path.Combine(profile.Root, "another-game");
        var updated = Projection(profile, 2, newInstall);
        var core = new TestCore(order, initial);
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(initial));
        core.AddBlob(2, JsonSerializer.SerializeToUtf8Bytes(updated));
        var sources = new FixtureAssets(order);
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        var reported = core.Expect("sources.status");
        core.Notify("platform.request", new { operationId = 0, method = "settings.changed", @params = new { config = 2 } });
        var disabled = await reported.WaitAsync(TestCancellation);
        Assert.False(disabled.GetProperty("running"u8).GetBoolean());
        Assert.Contains("source.dispose", order);
        Assert.Contains(disabled.GetProperty("executables"u8).EnumerateArray(), exe => exe.GetString() == Path.Combine(newInstall, "PathOfExileSteam.exe"));

        var stale = await Request(core, 1, "sources.restart", new { game = "poe1", config = 1 });
        Assert.Equal("rpc.busy", ErrorCode(stale));
        var restart = await Request(core, 2, "sources.restart", new { game = "poe1", config = 2 });
        Assert.True(restart.TryGetProperty("result"u8, out _));
        Assert.Equal(2, sources.LastRevision);
        Assert.DoesNotContain("publish", order);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task BindingCommitRearmsOrReportsUnavailableWithoutPublishing(bool rejectOldGeneration)
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var initial = Projection(profile, 1, profile.Install);
        var updated = Projection(profile, 2, profile.Install, block: "updated");
        var core = new TestCore(order, initial)
        {
            Reject = (method, fields) => rejectOldGeneration && method == "sources.status" &&
                fields.GetProperty("running"u8).GetBoolean() && fields.GetProperty("sourceGeneration"u8).GetUInt64() > 1
                ? StaleSource()
                : null,
        };
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(initial));
        core.AddBlob(2, JsonSerializer.SerializeToUtf8Bytes(updated));
        var sources = new FixtureAssets(order);
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        core.Notify("platform.request", new { operationId = 0, method = "settings.changed", @params = new { config = 2 } });
        var inspection = await Request(core, 1, "filters.inspect", new { game = "poe1", config = 2, path = Original(profile) });
        Assert.True(inspection.TryGetProperty("result"u8, out _));

        var status = core.Last("sources.status");
        Assert.Equal(!rejectOldGeneration, status.GetProperty("running"u8).GetBoolean());
        Assert.True(status.GetProperty("sourceGeneration"u8).GetUInt64() > 1);
        Assert.Equal(2, sources.LastRevision);
        Assert.Contains("source.dispose", order);
        Assert.DoesNotContain("publish", order);
        if (rejectOldGeneration)
        {
            Assert.Contains(core.Observations, item => item.Observation.GetProperty("kind"u8).ValueEquals("sourceFault"u8) &&
                item.Observation.GetProperty("code"u8).ValueEquals("filter.source_changed"u8));
        }
    }

    [Fact]
    public async Task StaleStartupKeepsOtherGameAndTargetsRunningUntilExplicitRegeneration()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = JsonSerializer.SerializeToElement(new
        {
            revision = 1,
            games = new
            {
                poe1 = new { enabled = true, installPath = profile.Install, myGamesPath = profile.MyGames },
                poe2 = new
                {
                    enabled = true,
                    installPath = Path.Combine(profile.Root, "poe2-install"),
                    myGamesPath = Path.Combine(profile.Root, "poe2-my-games")
                },
            },
            sources = new { },
            filters = new
            {
                poe1 = new
                {
                    source = new { kind = "template" },
                    generatedName = "poe1-owned.filter",
                    bindings = new[] { new { blockId = "new", eventName = "currency" } }
                },
                poe2 = new
                {
                    source = new { kind = "template" },
                    generatedName = "poe2-owned.filter",
                    bindings = new[] { new { blockId = "valid", eventName = "currency" } }
                },
            },
            sounds = new { },
        });
        var core = new TestCore(order, configuration)
        {
            Reject = (method, fields) => method == "sources.status" &&
                fields.GetProperty("running"u8).GetBoolean() && fields.GetProperty("fileIds"u8)[0].ValueEquals("old"u8)
                ? StaleSource()
                : null,
        };
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(configuration));
        var sources = new FixtureAssets(order, staleGame: "poe1");
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        JsonElement Reported(string game) => core.Requests
            .Last(request => request.Method == "sources.status" && request.Fields.GetProperty("game"u8).GetString() == game).Fields;

        var stale = sources.Started["poe1"];
        var healthy = sources.Started["poe2"];
        Assert.True(stale.Disposed.IsCompletedSuccessfully);
        Assert.False(healthy.Disposed.IsCompleted);
        Assert.False(Reported("poe1").GetProperty("running"u8).GetBoolean());
        Assert.True(Reported("poe2").GetProperty("running"u8).GetBoolean());
        Assert.Contains("targets.start", order);

        var rearm = await Request(core, 1, "sources.restart", new { game = "poe1", config = 1 });
        Assert.Equal("filter.source_changed", ErrorCode(rearm));
        Assert.False(Reported("poe1").GetProperty("running"u8).GetBoolean());
        Assert.Contains(core.Observations, item => item.Observation.GetProperty("kind"u8).ValueEquals("sourceFault"u8) &&
            item.Observation.GetProperty("game"u8).ValueEquals("poe1"u8) &&
            item.Observation.GetProperty("code"u8).ValueEquals("filter.source_changed"u8));
        Assert.DoesNotContain("publish", order);

        var regenerated = await Request(core, 2, "filters.regenerate", new { game = "poe1", config = 1 });
        Assert.True(regenerated.TryGetProperty("result"u8, out _));
        Assert.True(Reported("poe1").GetProperty("running"u8).GetBoolean());
        Assert.True(Reported("poe2").GetProperty("running"u8).GetBoolean());
        Assert.Same(healthy, sources.Started["poe2"]);
        Assert.False(healthy.Disposed.IsCompleted);
        healthy.Emit(21, Path.Combine(profile.Root, "poe2-install", "PathOfExileSteam.exe"));
        Assert.Contains(core.Observations, item => item.Observation.GetProperty("kind"u8).ValueEquals("fileOpen"u8) &&
            item.Observation.GetProperty("game"u8).ValueEquals("poe2"u8));
    }

    [Fact]
    public async Task NoPublishedGenerationLeavesSetupUsableWithoutAStaleBindingFault()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = Projection(profile, 1, profile.Install);
        var core = new TestCore(order, configuration);
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(configuration));
        var sources = new FixtureAssets(order) { NoPublishedGeneration = true };
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        Assert.False(core.Last("sources.status").GetProperty("running"u8).GetBoolean());
        Assert.Contains("targets.start", order);
        Assert.DoesNotContain(core.Observations, item => item.Observation.GetProperty("kind"u8).ValueEquals("sourceFault"u8));
        Assert.DoesNotContain("publish", order);
        var inspection = await Request(core, 1, "filters.inspect", new { game = "poe1", config = 1, path = Original(profile) });
        Assert.True(inspection.TryGetProperty("result"u8, out _));
    }

    [Fact]
    public async Task OtherRegistrationFailuresStillFailStartupAndDisposeTheSource()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = Projection(profile, 1, profile.Install);
        var core = new TestCore(order, configuration)
        {
            Reject = (method, fields) => method == "sources.status" && fields.GetProperty("running"u8).GetBoolean()
                ? new Error { Code = -32602, Message = "Invalid", Data = new Data { Code = "rpc.invalid_params" } }
                : null,
        };
        var sources = new FixtureAssets(order);
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        var failure = await Assert.ThrowsAsync<BootstrapException>(() => application.StartAsync(TestCancellation));
        Assert.Equal("rpc.invalid_params", failure.Code);
        Assert.True(sources.Started["poe1"].Disposed.IsCompletedSuccessfully);
        Assert.DoesNotContain("targets.start", order);
    }

    private static Error StaleSource() =>
        new() { Code = -32000, Message = "Stale generation", Data = new Data { Code = "rpc.stale_generation" } };

    [Theory]
    [InlineData("win32", "host.capability_missing")]
    [InlineData("unsupported", "host.capability_missing")]
    [InlineData("unexpected", "rpc.internal")]
    public async Task PlatformFailureCompletesTheOperationAndLeavesThePumpRunning(string failure, string code)
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = Projection(profile, 1, profile.Install);
        var core = new TestCore(order, configuration);
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(configuration));
        var sources = new FixtureAssets(order)
        {
            InspectFailure = failure switch
            {
                "win32" => new Win32Exception(5),
                "unsupported" => new NotSupportedException(),
                _ => new InvalidOperationException(),
            },
        };
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        var fields = new { game = "poe1", config = 1, path = Original(profile) };
        var first = await Request(core, 1, "filters.inspect", fields);
        Assert.Equal(code, ErrorCode(first));
        sources.InspectFailure = null;
        var next = await Request(core, 2, "filters.inspect", fields);
        Assert.True(next.TryGetProperty("result"u8, out _));
    }

    [Fact]
    public async Task UnexpectedCoreCompletionFailureLeavesThePlatformPumpRunning()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = Projection(profile, 1, profile.Install);
        var core = new TestCore(order, configuration)
        {
            Reject = (method, fields) => method == "platform.complete" && fields.GetProperty("operationId"u8).GetInt64() == 1
                ? throw new CoreException(CoreStatus.CallbackFailed)
                : null,
        };
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(configuration));
        await using var application = Application(core, new FixtureAssets(order), new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        var fields = new { game = "poe1", config = 1, path = Original(profile) };
        await Request(core, 1, "filters.inspect", fields);
        var next = await Request(core, 2, "filters.inspect", fields);
        Assert.True(next.TryGetProperty("result"u8, out _));
    }

    [Fact]
    public async Task SecretsAreScopedToTargetsAndTemporaryBytesAreCleared()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, TestProfile.EmptyConfig);
        var secrets = new RecordingSecrets();
        await using var application = Application(core, new FixtureAssets(order), secrets, profile, order);
        await application.StartAsync(TestCancellation);

        const string fixture = "synthetic-platform-fixture";
        var rejected = await Request(core, 1, "secrets.set", new { id = "other/id/token", value = fixture });
        Assert.Equal("rpc.invalid_params", ErrorCode(rejected));
        Assert.True(secrets.Bytes.IsEmpty);
        var saved = await Request(core, 2, "secrets.set", new { id = "targets/fixture/token", value = fixture });
        var result = saved.GetProperty("result"u8);
        Assert.Single(result.EnumerateObject());
        Assert.Equal(RecordingSecrets.Reference, result.GetProperty("reference"u8).GetString());
        Assert.True(secrets.Bytes.ToArray().All(value => value == 0));
        Assert.Equal(fixture.Length, secrets.Bytes.Length);
        var deleted = await Request(core, 3, "secrets.delete", new { reference = RecordingSecrets.Reference });
        Assert.True(deleted.TryGetProperty("result"u8, out _));
        Assert.Equal(RecordingSecrets.Reference, secrets.Deleted);
    }

    [Fact]
    public async Task CancellationClearsAnInFlightCredentialBuffer()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, TestProfile.EmptyConfig);
        var secrets = new RecordingSecrets(waitForStop: true);
        await using var application = Application(core, new FixtureAssets(order), secrets, profile, order);
        await application.StartAsync(TestCancellation);

        core.Notify("platform.request", new
        {
            operationId = 1,
            method = "secrets.set",
            @params = new
            {
                id = "targets/fixture/token",
                value = "synthetic-interrupted-fixture",
            }
        });
        await secrets.Started.Task.WaitAsync(TimeSpan.FromSeconds(2), TestCancellation);
        await application.StopAsync(TimeSpan.FromSeconds(3));
        Assert.False(secrets.Bytes.IsEmpty);
        Assert.True(secrets.Bytes.ToArray().All(value => value == 0));
    }

    [Fact]
    public async Task RejectedWorkerReplyDoesNotStopCallbackPump()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, profile.GameConfig)
        {
            Reject = (method, fields) => method == "process.complete" && fields.GetProperty("operationId"u8).GetInt32() == 31
                ? new Error { Code = -32602, Message = "Expired", Data = new Data { Code = "rpc.invalid_params" } }
                : null,
        };
        await using var application = Application(core, new FixtureAssets(order), new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);
        core.Notify("process.lookup", new { operationId = 31, pid = 21 });
        var completion = core.Expect("secrets.complete");
        core.Notify("secrets.get", new { operationId = 32, reference = RecordingSecrets.Reference });
        Assert.Equal(32, (await completion.WaitAsync(TestCancellation)).GetProperty("operationId"u8).GetInt32());
    }

    [Fact]
    public async Task UploadReadsBoundedTransferPagesAndReturnsOnlyOwnedId()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = Projection(profile, 1, profile.Install);
        var core = new TestCore(order, configuration);
        var sources = new FixtureAssets(order);
        core.AddBlob(1, JsonSerializer.SerializeToUtf8Bytes(configuration));
        byte[] fixture = Enumerable.Repeat((byte)41, HostRpc.ChunkBytes + 1).ToArray();
        core.AddBlob(2, fixture);
        await using var application = Application(core, sources, new TestSecrets(), profile, order);
        await application.StartAsync(TestCancellation);

        var uploaded = await Request(core, 1, "sounds.upload.finish", new
        {
            game = "poe1",
            config = 1,
            eventName = "currency",
            name = "clip.wav",
            data = 2,
        });
        Assert.Equal("owned-fixture", uploaded.GetProperty("result"u8).GetProperty("uploadedAssetId"u8).GetString());
        Assert.Equal(fixture, sources.Uploaded);
    }

    private static string Original(TestProfile profile) => Path.Combine(profile.MyGames, "original.filter");

    private static JsonElement Projection(TestProfile profile, int revision, string install, string block = "fixture") => JsonSerializer.SerializeToElement(new
    {
        revision,
        games = new { poe1 = new { enabled = true, installPath = install, myGamesPath = profile.MyGames } },
        sources = new { },
        filters = new
        {
            poe1 = new
            {
                source = new { kind = "local", path = Original(profile) },
                generatedName = "owned.filter",
                bindings = new[] { new { blockId = block, eventName = "currency" } }
            }
        },
        sounds = new { },
    });

    private static HostApplication Application(TestCore core, FixtureAssets assets, ISecretStore secrets, TestProfile profile,
        ConcurrentQueue<string> order) => new(core.Connect, new TestConfig(order), secrets, assets, profile.Root,
            _ => new TestProcesses(profile.Executable, profile.ForeignExecutable));

    private static async Task<JsonElement> Request(TestCore core, long operation, string method, object fields)
    {
        var completion = core.Expect("platform.complete");
        core.Notify("platform.request", new { operationId = operation, method, @params = fields });
        var reply = await completion.WaitAsync(TestCancellation);
        Assert.Equal(operation, reply.GetProperty("operationId"u8).GetInt64());
        return reply;
    }

    private static string? ErrorCode(JsonElement response) => response.GetProperty("error"u8).GetProperty("code"u8).GetString();

    private sealed class FixtureAssets(ConcurrentQueue<string> order, string? staleGame = null) : IGameSources, IPlatformGameAssets
    {
        private readonly TestSources sources = new(order);
        internal long LastRevision { get; private set; }
        internal byte[]? Uploaded { get; private set; }
        internal Exception? InspectFailure { get; set; }
        internal bool NoPublishedGeneration { get; init; }

        internal ConcurrentDictionary<string, TestSource> Started { get; } = new(StringComparer.Ordinal);

        public async Task<SourceStart> StartAsync(GameSettings game, ulong generation, HostRpc rpc, CancellationToken ct)
        {
            if (NoPublishedGeneration) return new SourceStart("unavailable", []);
            var source = await sources.StartAsync(game, generation, rpc, ct);
            if (source.Running is TestSource running) Started[game.Key] = running;
            return game.Key == staleGame ? source with { FileIds = ["old"] } : source;
        }

        public Task<JsonElement> InspectAsync(GameSettings game, long revision, JsonElement options, HostRpc rpc, CancellationToken ct)
        {
            order.Enqueue("inspect");
            if (InspectFailure is { } failure) return Task.FromException<JsonElement>(failure);
            return Task.FromResult(JsonSerializer.SerializeToElement(new { blocks = new[] { new { blockId = "fixture", line = 1, kind = "Show", bindable = true } }, importLines = Array.Empty<int>() }));
        }

        public Task<SourceStart> ReplaceAsync(GameSettings game, ulong generation, long revision, bool publish, HostRpc rpc, CancellationToken ct)
        {
            LastRevision = revision;
            if (publish)
            {
                order.Enqueue("publish");
                if (game.Key == staleGame) staleGame = null;
            }
            return StartAsync(game, generation, rpc, ct);
        }

        public Task RecheckAsync(GameSettings game, long revision, HostRpc rpc, CancellationToken ct) => Task.CompletedTask;
        public Task RestoreAsync(GameSettings game, string detector, string eventName, CancellationToken ct) => Task.CompletedTask;
        public Task PreviewAsync(GameSettings game, string eventName, CancellationToken ct) => Task.CompletedTask;
        public Task<string> UploadAsync(byte[] bytes, CancellationToken ct) { Uploaded = bytes; return Task.FromResult("owned-fixture"); }
    }

    private sealed class RecordingSecrets(bool waitForStop = false) : ISecretStore
    {
        internal const string Reference = "secret://targets/fixture/token/v1";
        internal ReadOnlyMemory<byte> Bytes { get; private set; }
        internal TaskCompletionSource Started { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal string? Deleted { get; private set; }
        public Task<SecretLease> GetAsync(SecretRef reference, CancellationToken ct) => throw new NotSupportedException();
        public async Task<SecretRef> SetAsync(SecretId id, ReadOnlyMemory<byte> value, CancellationToken ct)
        {
            Bytes = value;
            Started.TrySetResult();
            if (waitForStop) await Task.Delay(Timeout.InfiniteTimeSpan, ct);
            return SecretRef.Parse(Reference);
        }
        public Task DeleteAsync(SecretRef reference, CancellationToken ct)
        {
            Deleted = reference.Value;
            return Task.CompletedTask;
        }
    }
}
