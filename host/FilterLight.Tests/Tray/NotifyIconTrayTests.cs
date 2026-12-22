using FilterLight.Host.Messages;
using System;
using FilterLight.Contracts.Generated;
using FilterLight.Host.Tray;
using Xunit;

namespace FilterLight.Tests.Tray;

public sealed class NotifyIconTrayTests
{
    [Fact]
    public void PollTimeoutDescribesRecoveryWithoutExposingExceptionDetails()
    {
        var expected = new RenderedMessage("rpc.timeout", Severity.Error,
            "FilterLight could not confirm completion in time. Check the current status before trying again.");
        var catalog = new MessageCatalog();
        Assert.Equal(expected, NotifyIconTray.DescribeFailure(catalog, new TimeoutException("private")));
        Assert.Equal(expected, NotifyIconTray.DescribeFailure(catalog, new OperationCanceledException()));
        Assert.Equal(new RenderedMessage("rpc.internal", Severity.Error,
            "FilterLight could not complete the request. Check Status for related problems before trying again."),
            NotifyIconTray.DescribeFailure(catalog, new System.IO.IOException("private")));
    }

    [Fact]
    public void HistoryWarningCountsOncePerSnapshotAndRecoversWithoutHidingOtherProblems()
    {
        var catalog = new MessageCatalog();
        var view = new TrayView { Mode = ModeEnum.Live, ActiveProblems = 0, AvailableCommands = [] };
        Assert.Equal(new RenderedMessage("host.history_unavailable", Severity.Warning,
            "FilterLight could not save diagnostic history. Check profile folder permissions and free space. Recording will retry automatically."),
            NotifyIconTray.IncludeHistory(view, catalog, true));
        Assert.Equal("FilterLight — Live · 1 problem · Warning", NotifyIconTray.StatusText(view));
        var next = new TrayView { Mode = ModeEnum.Live, ActiveProblems = 1, Severity = ProblemSeverity.Critical, AvailableCommands = [] };
        Assert.Null(NotifyIconTray.IncludeHistory(next, catalog, false));
        Assert.Equal(1, next.ActiveProblems);
        NotifyIconTray.IncludeHistory(next, catalog, true);
        Assert.Equal(2, next.ActiveProblems);
        Assert.Equal(ProblemSeverity.Critical, next.Severity);
    }

    [Fact]
    public void TrayStatesHaveDistinctImages()
    {
        var images = new System.Collections.Generic.HashSet<string>(StringComparer.Ordinal);
        foreach (var state in new[] { "Starting", "Ready", "Degraded", "Failed" })
        {
            using var icon = NotifyIconTray.Load(state);
            using var image = icon.ToBitmap();
            using var stream = new System.IO.MemoryStream();
            image.Save(stream, System.Drawing.Imaging.ImageFormat.Png);
            Assert.True(images.Add(Convert.ToBase64String(stream.ToArray())), state);
        }
    }

    [Fact]
    public void TooltipIncludesModeWorstProblemGameAndLatestEvent()
    {
        var view = new TrayView
        {
            Mode = ModeEnum.LogOnly,
            ActiveProblems = 2,
            Severity = ProblemSeverity.Critical,
            AvailableCommands = [],
        };
        var text = NotifyIconTray.Tooltip(NotifyIconTray.StatusText(view), "Path of Exile 2", "Last event: divine");
        Assert.Equal("FilterLight — Log only · 2 problems · Critical · Path of Exile 2 · Last event: divine", text);
    }

    [Fact]
    public void TooltipBoundsTextWithoutSplittingASurrogatePairOrIncludingControlCharacters()
    {
        string game = new string('x', 119) + "\r\n" + "🎮";
        string text = NotifyIconTray.Tooltip("App", game, "Latest event");
        Assert.True(text.Length <= 127);
        Assert.DoesNotContain(text, char.IsControl);
        Assert.EndsWith("…", text, StringComparison.Ordinal);
        Assert.False(char.IsHighSurrogate(text[^2]));
    }
}
