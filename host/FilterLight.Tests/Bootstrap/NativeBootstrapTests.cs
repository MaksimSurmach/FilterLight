using System;
using System.Collections.Concurrent;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Interop;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Probes;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;
using Xunit;

namespace FilterLight.Tests.Bootstrap;

public sealed class NativeBootstrapTests
{
    [Fact]
    public async Task IsolatedFirstRunStartsAndShutsDownNativeCore()
    {
        using var profile = new TestProfile();
        using var config = WindowsConfigStore.ForProfile(profile.Root);
        using var secrets = WindowsSecretStore.ForProfile(profile.Root);
        CoreClient? client = null;
        var sources = new WindowsGameSources(new EnvironmentProbe(), new AudioImporter(), profile.Root);
        await using var application = new HostApplication(callback => client = new CoreClient(callback), config, secrets,
            sources, profile.Root, paths => new WindowsProcessFacts(paths));

        var ct = TestContext.Current.CancellationToken;
        await application.StartAsync(ct);
        Assert.Equal(CoreStatus.Ok, client!.Status);
        using var rpc = new HostRpc(client);
        var snapshot = await rpc.CallAsync("status.snapshot", [], ct);
        Assert.Equal(JsonValueKind.Object, snapshot.ValueKind);

        await application.StopAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(CoreStatus.Ok, client.FinalHealth);
    }

    [Fact]
    public async Task NativeBootstrapAcceptsOwnedOpenOnlyFromTrustedSession()
    {
        using var profile = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var configuration = JsonSerializer.SerializeToUtf8Bytes(new
        {
            schemaVersion = 1,
            revision = 0,
            commitId = "fixture-native-bootstrap",
            games = new { poe1 = new { enabled = true, installPath = profile.Install, myGamesPath = profile.MyGames } },
            filters = new
            {
                poe1 = new
                {
                    source = new { kind = "template" },
                    generatedName = "fixture.filter",
                    bindings = new[] { new { blockId = "first", eventName = "currency" } }
                }
            },
            targets = Array.Empty<object>(),
            pipelines = Array.Empty<object>(),
        });
        var sources = new TestSources(order, announceDetector: true);
        CoreClient? client = null;
        var store = new TestConfig(order) { Primary = configuration };
        await using var application = new HostApplication(callback => client = new CoreClient(callback), store,
            new TestSecrets(), sources, profile.Root, _ => new TestProcesses(profile.Executable, profile.ForeignExecutable));

        var ct = TestContext.Current.CancellationToken;
        await application.StartAsync(ct);
        Assert.NotNull(sources.Active);
        using var rpc = new HostRpc(client!);
        var initial = await rpc.CallAsync("status.snapshot", [], ct);
        long baseline = initial.GetProperty("rejectedOpens"u8).GetInt64();
        sources.Active.Emit(21, profile.ForeignExecutable);
        var rejected = await ReadUntilAsync(rpc, view => view.GetProperty("rejectedOpens"u8).GetInt64() > baseline, ct);
        Assert.False(IsHighOrigin(rejected));

        sources.Active.Emit(21, profile.Executable);
        var accepted = await ReadUntilAsync(rpc, IsHighOrigin, ct);
        Assert.Equal(rejected.GetProperty("rejectedOpens"u8).GetInt64(), accepted.GetProperty("rejectedOpens"u8).GetInt64());
        await application.StopAsync(TimeSpan.FromSeconds(5));
        Assert.Contains("source.dispose", order);
    }

    private static bool IsHighOrigin(JsonElement view) => view.TryGetProperty("lastOrigin"u8, out var origin) &&
        origin.ValueKind == JsonValueKind.String && origin.ValueEquals("high"u8);

    private static async Task<JsonElement> ReadUntilAsync(HostRpc rpc, Func<JsonElement, bool> condition, CancellationToken ct)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(5));
        while (true)
        {
            var snapshot = await rpc.CallAsync("status.snapshot", [], timeout.Token);
            if (condition(snapshot)) return snapshot;
            await Task.Yield();
        }
    }
}
