using System;
using System.Collections.Generic;
using System.Text.Json;
using FilterLight.Host.Messages;
using Xunit;

namespace FilterLight.Tests;

public sealed class MessageCatalogTests
{
    private static readonly Dictionary<string, GoldenCase> Cases = Load<Dictionary<string, GoldenCase>>("golden");

    public static TheoryData<string> CaseNames => new(Cases.Keys);

    [Theory]
    [MemberData(nameof(CaseNames))]
    public void RendersSharedGoldenMessage(string name)
    {
        var fixture = Cases[name];
        var catalog = new MessageCatalog(fixture.Translations);
        var result = catalog.Render(fixture.Code, Enum.Parse<Severity>(fixture.Severity), fixture.Parameters);

        Assert.Equal(fixture.Expected.Code, result.Code);
        Assert.Equal(fixture.Expected.Severity, result.Severity.ToString());
        Assert.Equal(fixture.Expected.Text, result.Text);
    }

    [Fact]
    public void EveryCatalogEntryHasAnEnglishGoldenMessageAtItsDefaultSeverity()
    {
        var english = Load<JsonElement>("en");
        Assert.Equal(1, english.GetProperty("schemaVersion").GetInt32());
        Assert.Equal("en", english.GetProperty("language").GetString());

        var catalog = new MessageCatalog();
        foreach (var entry in english.GetProperty("messages").EnumerateObject())
        {
            Assert.True(Cases.TryGetValue(entry.Name, out var fixture), $"Missing golden message for {entry.Name}");
            Assert.Equal(entry.Name, fixture.Code);
            Assert.Equal(entry.Value.GetProperty("defaultSeverity").GetString(), fixture.Severity);
            Assert.Null(fixture.Translations);

            var message = catalog.Render(fixture.Code, Enum.Parse<Severity>(fixture.Severity), fixture.Parameters);
            var invalid = english.GetProperty("fallbacks").GetProperty("invalidParameters").GetString()!
                .Replace("{code}", entry.Name, StringComparison.Ordinal);
            Assert.NotEqual(invalid, message.Text);
        }
    }

    private static T Load<T>(string name) where T : notnull
    {
        using var resource = typeof(MessageCatalogTests).Assembly.GetManifestResourceStream($"FilterLight.Tests.Messages.{name}.json")
            ?? throw new InvalidOperationException($"Missing message test resource {name}.");
        return JsonSerializer.Deserialize<T>(resource, JsonSerializerOptions.Web)
            ?? throw new InvalidOperationException($"Message test resource {name} is empty.");
    }

    private sealed record GoldenCase(
        string Code,
        string Severity,
        IReadOnlyDictionary<string, JsonElement> Parameters,
        ExpectedMessage Expected,
        IReadOnlyDictionary<string, string>? Translations = null);

    private sealed record ExpectedMessage(string Code, string Severity, string Text);
}
