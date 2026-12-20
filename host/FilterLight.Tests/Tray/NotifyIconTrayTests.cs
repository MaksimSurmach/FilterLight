using System;
using FilterLight.Contracts.Generated;
using FilterLight.Host.Tray;
using Xunit;

namespace FilterLight.Tests.Tray;

public sealed class NotifyIconTrayTests
{
    [Theory]
    [InlineData("Starting", 181, 184, 192)]
    [InlineData("Ready", 54, 215, 143)]
    [InlineData("Degraded", 255, 211, 83)]
    [InlineData("Failed", 255, 91, 99)]
    public void StatusIconsKeepDistinctColors(string state, int red, int green, int blue)
    {
        using var icon = NotifyIconTray.Load(state);
        using var image = icon.ToBitmap();
        var pixel = image.GetPixel(16, 5);
        Assert.Equal((red, green, blue), ((int)pixel.R, (int)pixel.G, (int)pixel.B));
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
