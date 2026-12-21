using System.Collections.Generic;
using System.Text.Json;
using FilterLight.Host.Messages;
using Xunit;

namespace FilterLight.Tests.Tray;

public sealed class LanguageTests
{
    [Theory]
    [InlineData("ru", "Открыть")]
    [InlineData("ja", "開く")]
    [InlineData("ko", "열기")]
    [InlineData("zh-CN", "打开")]
    [InlineData("zh-TW", "開啟")]
    [InlineData("es", "Abrir")]
    [InlineData("pt-BR", "Abrir")]
    [InlineData("de", "Öffnen")]
    [InlineData("fr", "Ouvrir")]
    public void EmbeddedTrayAndNotificationCatalogsUseTheSavedLanguage(string code, string open)
    {
        var fallback = new MessageCatalog();
        var language = new AppLanguage(code, fallback);
        Assert.Equal(open, language.Text("Open"));
        Assert.Equal("Future command", language.Text("Future command"));
        var parameters = new Dictionary<string, JsonElement>();
        var warning = language.Messages.Render("host.history_unavailable", Severity.Warning, parameters);
        Assert.NotEqual(fallback.Render(warning.Code, warning.Severity, parameters).Text, warning.Text);
    }
}
