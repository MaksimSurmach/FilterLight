using System;
using System.Collections.Concurrent;
using System.Linq;
using System.Collections.Generic;
using System.Text.Json;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Lifecycle;
using FilterLight.Host.Messages;
using FilterLight.Interop;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Probes;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;
using FilterLight.Tests.Bootstrap;
using Xunit;

namespace FilterLight.Tests.Lifecycle;

public sealed class DesktopTests
{
    private sealed class Clock : TimeProvider
    {
        internal long Seconds { get; set; }
        public override long GetTimestamp() => Seconds * TimestampFrequency;
    }

    [Fact]
    public async Task WatchdogStopsSourcesBeforeRestartOffer()
    {
        var clock = new Clock();
        var watchdog = new Watchdog(clock);
        List<string> order = [];
        Task Stop() { order.Add("stop"); return Task.CompletedTask; }
        void Offer() => order.Add("offer");
        Assert.Equal(TimeSpan.FromSeconds(2), Watchdog.Interval);
        clock.Seconds = 4;
        Assert.True(await watchdog.CheckAsync(false, Stop, Offer));
        clock.Seconds = 5;
        Assert.True(await watchdog.CheckAsync(true, Stop, Offer));
        clock.Seconds = 10;
        Assert.True(await watchdog.CheckAsync(false, Stop, Offer));
        Assert.Empty(order);
        clock.Seconds = 11;
        Assert.False(await watchdog.CheckAsync(false, Stop, Offer));
        Assert.Equal(["stop", "offer"], order);
    }

    [Theory]
    [InlineData("timeout")]
    [InlineData("io")]
    [InlineData("access")]
    public async Task WatchdogRestartSurvivesFailedCoreShutdownAndDisposal(string fault)
    {
        using var workspace = new TestProfile();
        var order = new ConcurrentQueue<string>();
        var core = new TestCore(order, workspace.GameConfig)
        {
            ShutdownResult = CoreStatus.TimedOut,
            ShutdownError = fault switch
            {
                "io" => new System.IO.IOException(),
                "access" => new UnauthorizedAccessException(),
                _ => null,
            },
        };
        var process = new TestProcesses(workspace.Executable, workspace.ForeignExecutable);
        var clock = new Clock();
        var monitor = new Watchdog(clock);
        await using (var app = new HostApplication(core.Connect, new TestConfig(order), new TestSecrets(),
            new TestSources(order), workspace.Root, _ => process))
        {
            await app.StartAsync(TestContext.Current.CancellationToken);
            clock.Seconds = 6;
            Assert.False(await monitor.CheckAsync(false, app.EmergencyStopAsync, () => order.Enqueue("restart")));
        }
        Assert.Equal(["source.dispose", "core.shutdown", "restart"],
            order.Where(item => item is "source.dispose" or "core.shutdown" or "restart"));
    }

    [Fact]
    public void FullscreenNeverStealsFocus()
    {
        var clock = new Clock();
        var guard = new FocusGuard(clock);
        Assert.False(guard.Defer(false));
        Assert.True(guard.Defer(true));
        clock.Seconds = 7;
        Assert.True(guard.Defer(false));
        clock.Seconds = 11;
        Assert.True(guard.Defer(false));
        Assert.True(guard.Defer(true));
        clock.Seconds = 12;
        Assert.True(guard.Defer(false));
        clock.Seconds = 17;
        Assert.False(guard.Defer(false));
    }

    [Fact]
    public void MissingCoreShowsNativeEmergencyDialog()
    {
        var message = Emergency.Describe(new DllNotFoundException("private-path"));
        Assert.Equal("core.startup_failed", message.Code);
        Assert.Equal(Severity.Critical, message.Severity);
        Assert.Equal("FilterLight could not start its core library. Detection and actions are unavailable. Restart FilterLight. If the problem persists, reinstall the application.", message.Text);
        var mismatch = Emergency.Describe(new CoreException(CoreStatus.Invalid, "core.abi_mismatch") { ActualAbiVersion = 42 });
        Assert.Equal("FilterLight could not start because the core library uses interface version 42. This application requires version 1. Reinstall FilterLight to restore matching components.", mismatch.Text);
    }

    [Fact]
    public void TrayListsDistinctSavedDropsPerGame()
    {
        var document = JsonSerializer.SerializeToElement(new
        {
            filters = new
            {
                poe1 = new { bindings = new[] { new { eventName = "coin" }, new { eventName = "coin" } } },
                poe2 = new { bindings = new[] { new { eventName = "coin" } } },
            }
        });
        Assert.Equal([new Drop("poe1", "coin"), new Drop("poe2", "coin")], Drop.Choices(document));
    }

    [Fact]
    public async Task TrayHeartbeatAndPauseUseTheNativeActor()
    {
        using var profile = new TestProfile();
        using var config = WindowsConfigStore.ForProfile(profile.Root);
        using var secrets = WindowsSecretStore.ForProfile(profile.Root);
        var sources = new WindowsGameSources(new EnvironmentProbe(), new AudioImporter(), profile.Root);
        await using var application = new HostApplication(callback => new CoreClient(callback), config, secrets,
            sources, profile.Root, paths => new WindowsProcessFacts(paths));
        var ct = TestContext.Current.CancellationToken;
        await application.StartAsync(ct);
        await application.HeartbeatAsync(ct);
        Assert.Empty(await application.DropsAsync(ct));
        await application.SetPausedAsync(true, ct);
        await application.SetPausedAsync(false, ct);
        await application.EmergencyStopAsync();
    }
}
