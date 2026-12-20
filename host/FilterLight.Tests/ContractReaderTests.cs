using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Nodes;
using FilterLight.Contracts;
using Xunit;

namespace FilterLight.Tests;

public sealed class ContractReaderTests
{
    private static readonly string Root = FindRoot();
    private static readonly JsonElement SharedCases = LoadJson("schemas/fixtures/output-cases.json");

    public static TheoryData<int> CaseIndices => new(Enumerable.Range(0, SharedCases.GetArrayLength()));

    [Theory]
    [MemberData(nameof(CaseIndices))]
    public void ReadsSharedOutputCases(int index)
    {
        var reader = new ContractReader();
        var strict = new ContractValidation();
        var fixtureCase = SharedCases[index];
        var fixturePath = fixtureCase.GetProperty("fixture"u8).GetString()!;
        var family = string.Join('/', fixturePath.Split('/').Take(2));
        var schemaId = SchemaId(family);
        var path = fixtureCase.GetProperty("path"u8).GetString()!;
        var original = LoadFixture(fixturePath);
        var input = ReplaceAtPath(original, path, fixtureCase.GetProperty("value"u8));
        var unchanged = input.GetRawText();

        Assert.True(strict.Validate(schemaId, original).IsValid);
        var canonical = reader.Read(schemaId, original);
        Assert.True(canonical.Validation.IsValid);
        Assert.False(canonical.RequiresSnapshot);
        Assert.True(JsonElement.DeepEquals(original, Assert.IsType<JsonElement>(canonical.Value)));
        Assert.False(strict.Validate(schemaId, input).IsValid);
        var result = reader.Read(schemaId, input);
        if (fixtureCase.TryGetProperty("reject"u8, out var reject) && reject.GetBoolean())
        {
            Assert.False(result.Validation.IsValid);
            Assert.Null(result.Value);
        }
        else
        {
            Assert.True(result.Validation.IsValid);
            Assert.Equal(family == "domain/state-delta", result.RequiresSnapshot);
            var expected = ReplaceAtPath(original, path, fixtureCase.GetProperty("expected"u8));
            Assert.True(JsonElement.DeepEquals(expected, Assert.IsType<JsonElement>(result.Value)));
        }

        Assert.Equal(unchanged, input.GetRawText());
    }

    [Fact]
    public void PreservesAdditivePropertiesOnPluginsWhileRegistrationStaysStrict()
    {
        var plugin = JsonNode.Parse(LoadFixture("plugins/plugin-manifest/valid/home-assistant.json").GetRawText())!;
        plugin["futureField"] = new JsonObject { ["kind"] = "FutureKind" };
        var id = SchemaId("plugins/plugin-manifest");
        var input = JsonSerializer.SerializeToElement(plugin);

        Assert.False(new ContractValidation().Validate(id, input).IsValid);
        var result = new ContractReader().Read(id, input);
        Assert.True(result.Validation.IsValid);
        Assert.False(result.RequiresSnapshot);
        Assert.True(JsonElement.DeepEquals(input, Assert.IsType<JsonElement>(result.Value)));
    }

    [Fact]
    public void KeepsKnownPluginKindValidationWhenAcceptingNewKinds()
    {
        var plugin = LoadFixture("plugins/plugin-manifest/valid/home-assistant.json");
        var reader = new ContractReader();
        var id = SchemaId("plugins/plugin-manifest");
        var malformedSource = ReplaceAtPath(plugin, "/kind", JsonSerializer.SerializeToElement("source"));
        var futurePlugin = ReplaceAtPath(plugin, "/kind", JsonSerializer.SerializeToElement("FutureKind"));

        Assert.False(reader.Read(id, malformedSource).Validation.IsValid);
        var result = reader.Read(id, futurePlugin);
        Assert.True(result.Validation.IsValid);
        Assert.False(result.RequiresSnapshot);
        var expected = ReplaceAtPath(plugin, "/kind", JsonSerializer.SerializeToElement("Unknown"));
        Assert.True(JsonElement.DeepEquals(expected, Assert.IsType<JsonElement>(result.Value)));
    }

    private static JsonElement ReplaceAtPath(JsonElement source, string path, JsonElement replacement)
    {
        var root = JsonNode.Parse(source.GetRawText()) ?? throw new InvalidOperationException("Missing fixture root.");
        var keys = path[1..].Split('/').Select(segment => segment
            .Replace("~1", "/", StringComparison.Ordinal)
            .Replace("~0", "~", StringComparison.Ordinal)).ToArray();
        var parent = root;
        foreach (var key in keys.AsSpan(0, keys.Length - 1))
        {
            var value = parent is JsonArray array
                ? array[int.Parse(key, System.Globalization.CultureInfo.InvariantCulture)]
                : parent[key];
            parent = value ?? throw new InvalidOperationException("Invalid fixture path.");
        }

        var node = JsonNode.Parse(replacement.GetRawText());
        if (parent is JsonArray items)
        {
            items[int.Parse(keys[^1], System.Globalization.CultureInfo.InvariantCulture)] = node;
        }
        else
        {
            parent[keys[^1]] = node;
        }
        return JsonSerializer.SerializeToElement(root);
    }

    private static string SchemaId(string name) => $"https://filterlight.local/schemas/{name}.schema.json";

    private static JsonElement LoadFixture(string name) => LoadJson("tests/contracts/fixtures/" + name);

    private static JsonElement LoadJson(string name)
    {
        using var document = JsonDocument.Parse(File.ReadAllText(Path.Combine(Root, name)));
        return document.RootElement.Clone();
    }

    private static string FindRoot()
    {
        for (var directory = new DirectoryInfo(AppContext.BaseDirectory); directory is not null; directory = directory.Parent)
        {
            if (File.Exists(Path.Combine(directory.FullName, "schemas", "fixtures", "output-cases.json")))
            {
                return directory.FullName;
            }
        }
        throw new InvalidOperationException("The shared output fixture directory is missing.");
    }
}
