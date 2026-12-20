using System;
using FilterLight.Contracts.Generated;
using FilterLight.Host.Tray;
using Xunit;

namespace FilterLight.Tests.Tray;

public sealed class NotifyIconTrayTests
{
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
