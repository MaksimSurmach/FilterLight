using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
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
        Assert.Equal(1, english.GetProperty("schemaVersion"u8).GetInt32());
        Assert.Equal("en", english.GetProperty("language"u8).GetString());

        var catalog = new MessageCatalog();
        foreach (var entry in english.GetProperty("messages"u8).EnumerateObject())
        {
            Assert.True(Cases.TryGetValue(entry.Name, out var fixture), $"Missing golden message for {entry.Name}");
            Assert.Equal(entry.Name, fixture.Code);
            Assert.Equal(entry.Value.GetProperty("defaultSeverity"u8).GetString(), fixture.Severity);
            Assert.Null(fixture.Translations);

            var message = catalog.Render(fixture.Code, Enum.Parse<Severity>(fixture.Severity), fixture.Parameters);
            var invalid = english.GetProperty("fallbacks"u8).GetProperty("invalidParameters"u8).GetString()!
                .Replace("{code}", entry.Name, StringComparison.Ordinal);
            Assert.NotEqual(invalid, message.Text);
        }
    }

    [Theory]
    [InlineData(null)]
    [InlineData("{")]
    [InlineData("{}")]
    [InlineData("""
        {
          "schemaVersion": 1,
          "language": "en",
          "messages": { "core.abi_mismatch": { "template": "{missing}", "parameters": {} } },
          "fallbacks": { "unknownCode": "Unknown error ({code}).", "invalidParameters": "Missing details ({code})." }
        }
        """)]
    public void MissingOrDamagedCatalogRendersHardcodedEmergencyText(string? resource)
    {
        var catalog = MessageCatalog.FromResource(() => resource is null ? null : new MemoryStream(Encoding.UTF8.GetBytes(resource)));
        var message = catalog.Render("core.abi_mismatch", Severity.Critical, new Dictionary<string, JsonElement>());

        Assert.Equal("core.abi_mismatch", message.Code);
        Assert.Equal(Severity.Critical, message.Severity);
        Assert.Equal("FilterLight could not start because its core library is incompatible. Reinstall FilterLight.", message.Text);
    }

    [Theory]
    [InlineData("core.startup_failed", "FilterLight could not start its core library. Restart FilterLight. If the problem persists, reinstall the application.")]
    [InlineData("core.faulted", "FilterLight stopped processing events. Restart FilterLight and copy the diagnostic report if the error recurs.")]
    [InlineData("core.invariant_failed", "FilterLight stopped processing events. Restart FilterLight and copy the diagnostic report if the error recurs.")]
    [InlineData("core.unresponsive", "FilterLight stopped processing events. Restart FilterLight and copy the diagnostic report if the error recurs.")]
    [InlineData("ui.setup_unavailable", "FilterLight setup is unavailable. Retry setup or copy the diagnostic report.")]
    public void MissingCatalogPreservesEachCriticalEmergencyMessage(string code, string expectedText)
    {
        var catalog = MessageCatalog.FromResource(() => null);
        var message = catalog.Render(code, Severity.Critical, new Dictionary<string, JsonElement>());

        Assert.Equal(code, message.Code);
        Assert.Equal(Severity.Critical, message.Severity);
        Assert.Equal(expectedText, message.Text);
    }

    [Fact]
    public void ResourceReadFailureUsesSafeCodeAndSuppliedSeverity()
    {
        var catalog = MessageCatalog.FromResource(() => throw new IOException("Synthetic unreadable resource."));
        var message = catalog.Render("malformed code", Severity.Unknown, new Dictionary<string, JsonElement>());

        Assert.Equal("unknown.error", message.Code);
        Assert.Equal(Severity.Unknown, message.Severity);
        Assert.Equal("FilterLight could not display details for this error (unknown.error). Copy the diagnostic report.", message.Text);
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
