using System;
using System.Collections.Generic;
using System.Drawing;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Messages;
using FilterLight.Host.Notifications;
using FilterLight.Platform.Diagnostics;
using FilterLight.Platform.Foreground;
using Xunit;

namespace FilterLight.Tests.Notifications;

public sealed class NotificationRoutingTests
{
    private static readonly DateTimeOffset Started = new(2026, 12, 20, 10, 0, 0, TimeSpan.Zero);

    [Fact]
    public async Task EventLogReceivesOnlyErrorAndCritical()
    {
        var rpc = new FakeRpc();
        var sink = new FakeEventSink(EventWriteResult.Written);
        var router = new NotificationRouter(rpc.CallAsync, new FakeForeground(), sink, new MessageCatalog());

        var view = await router.PollAsync(true, TestContext.Current.CancellationToken);

        Assert.True(view.GameFullscreen);
        Assert.Equal(3, view.Tray.Count);
        Assert.Equal(Severity.Critical, view.Tray.Severity);
        Assert.Equal("Live", view.Tray.Mode);
        Assert.Equal(["poe1"], view.Tray.Games);
        Assert.Equal(Started, view.Tray.LatestEventAt);
        Assert.Equal("fixture", view.Tray.LatestEventName);
        Assert.Single(view.Critical, episode => episode.Message.Code == "core.unresponsive");

        Assert.Collection(sink.Writes,
            episode =>
            {
                Assert.Equal(EventSeverity.Error, episode.Severity);
                Assert.Equal("ui.bind_failed", episode.Code);
                Assert.Equal("FilterLight could not start its local interface. Configured automations can continue. Retry opening the interface from the tray or copy the diagnostic report.", episode.Text);
            },
            episode =>
            {
                Assert.Equal(EventSeverity.Critical, episode.Severity);
                Assert.Equal("core.unresponsive", episode.Code);
            });

        var foreground = Assert.Single(rpc.Polls);
        Assert.True(foreground.GetProperty("allowModal"u8).GetBoolean());
        var facts = foreground.GetProperty("foreground"u8);
        Assert.Equal(37u, facts.GetProperty("pid"u8).GetUInt32());
        Assert.Equal(Started, facts.GetProperty("processStartTime"u8).GetDateTimeOffset());
        Assert.True(facts.GetProperty("fullscreen"u8).GetBoolean());
    }

    [Fact]
    public async Task EventSinkFailureDoesNotRecurse()
    {
        var rpc = new FakeRpc();
        var sink = new FakeEventSink(EventWriteResult.Unavailable);
        var router = new NotificationRouter(rpc.CallAsync, new FakeForeground(), sink, new MessageCatalog());
        var ct = TestContext.Current.CancellationToken;

        await router.PollAsync(true, ct);
        await router.PollAsync(true, ct);

        Assert.Equal(2, sink.Writes.Count);
        var report = Assert.Single(rpc.Reports);
        Assert.Equal("eventLogUnavailable", report.GetProperty("kind"u8).GetString());
        Assert.True(report.GetProperty("active"u8).GetBoolean());
    }

    [Theory]
    [InlineData(-1920, -180, 1920, 1080, true)]
    [InlineData(-1920, -180, 1920, 1040, false)]
    [InlineData(-1900, -180, 1920, 1080, false)]
    [InlineData(-1920, -180, 1920, 0, false)]
    public void NotificationFullscreenUsesEntireSelectedMonitor(int left, int top, int width, int height, bool expected)
    {
        var monitor = new Rectangle(-1920, -180, 1920, 1080);
        Assert.Equal(expected, WindowsForegroundWindow.CoversMonitor(new Rectangle(left, top, width, height), monitor));
    }

    private sealed class FakeForeground : IForegroundWindow
    {
        public ForegroundFact? Read(CancellationToken cancellationToken) => new(37, Started, true);
    }

    private sealed class FakeEventSink(EventWriteResult result) : IEventSink
    {
        internal List<ProblemEpisode> Writes { get; } = [];

        public Task<EventWriteResult> WriteAsync(ProblemEpisode episode, CancellationToken ct)
        {
            Writes.Add(episode);
            return Task.FromResult(result);
        }
    }

    private sealed class FakeRpc
    {
        private static readonly string[] Games = ["poe1"];

        internal List<JsonElement> Polls { get; } = [];
        internal List<JsonElement> Reports { get; } = [];

        internal Task<JsonElement> CallAsync(string method, Dictionary<string, object> fields, CancellationToken ct)
        {
            if (method == "notifications.report")
            {
                Reports.Add(JsonSerializer.SerializeToElement(fields));
                return Task.FromResult(JsonSerializer.SerializeToElement(new { }));
            }

            Assert.Equal("notifications.poll", method);
            Polls.Add(JsonSerializer.SerializeToElement(fields));
            var warning = Episode("1", "host.webview_unavailable", "Warning");
            var error = Episode("2", "ui.bind_failed", "Error");
            var critical = Episode("3", "core.unresponsive", "Critical");
            return Task.FromResult(JsonSerializer.SerializeToElement(new
            {
                gameFullscreen = true,
                tray = new
                {
                    count = 3,
                    severity = "Critical",
                    mode = "Live",
                    games = Games,
                    latestEvent = new { time = Started, name = "fixture" },
                },
                critical = Polls.Count == 1 ? new[] { critical } : [],
                eventLog = Polls.Count == 1 ? new[] { warning, error, critical } : [],
            }));
        }

        private static object Episode(string id, string code, string severity) =>
            new { id, code, severity, details = new { }, actions = new[] { new { kind = "Retry" } } };
    }
}
