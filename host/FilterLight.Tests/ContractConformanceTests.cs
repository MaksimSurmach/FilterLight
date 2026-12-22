using System;
using System.IO;
using System.Text.Json;
using System.Text.Json.Nodes;
using FilterLight.Contracts;
using FilterLight.Contracts.Generated;
using Xunit;

namespace FilterLight.Tests;

public sealed class ContractConformanceTests
{
    private const string SchemaPrefix = "https://filterlight.local/schemas/";

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void ContractsMatchFixtureVerdicts(bool valid)
    {
        var repo = FindCheckout();
        var validator = new ContractValidation();
        var verdict = valid ? "valid" : "invalid";
        var schemaDirectory = Path.Combine(repo, "schemas");
        var schemas = Directory.GetFiles(schemaDirectory, "*.schema.json", SearchOption.AllDirectories);
        Assert.NotEmpty(schemas);

        foreach (var schema in schemas)
        {
            var relativePath = Path.GetRelativePath(schemaDirectory, schema).Replace('\\', '/');
            var id = SchemaPrefix + relativePath;
            var stem = relativePath[..^".schema.json".Length];
            var cases = Directory.GetFiles(Path.Combine(repo, "tests", "contracts", "fixtures", stem, verdict), "*.json");
            Assert.NotEmpty(cases);
            foreach (var fixture in cases)
            {
                using var value = JsonDocument.Parse(File.ReadAllText(fixture));
                Assert.True(
                    validator.Validate(id, value.RootElement).IsValid == valid,
                    Path.GetRelativePath(repo, fixture));
                if (valid)
                {
                    using var serialized = JsonDocument.Parse(EncodeDto(stem, id, value.RootElement, validator));
                    var expected = JsonNode.Parse(value.RootElement.GetRawText());
                    switch (stem, Path.GetFileName(fixture))
                    {
                        case ("domain/app-view", "additive-response-field.json"):
                            expected?.AsObject().Remove("futureViewField");
                            expected?["summary"]?.AsObject().Remove("futureStatusField");
                            break;
                        case ("rpc/hello", "additive.json"):
                            expected?.AsObject().Remove("extra");
                            break;
                        case ("rpc/response", "older_client_accepts_added_response_field.json"):
                            expected?.AsObject().Remove("futureField");
                            break;
                    }
                    Assert.True(
                        JsonElement.DeepEquals(JsonSerializer.SerializeToElement(expected), serialized.RootElement),
                        "DTO changed known data: " + Path.GetRelativePath(repo, fixture));
                    Assert.True(
                        validator.Validate(id, serialized.RootElement).IsValid,
                        "DTO serialized to an invalid document: " + Path.GetRelativePath(repo, fixture));
                }
            }
        }
    }

    [Fact]
    public void ContractsRejectInvalidParametersWithSafePaths()
    {
        var validator = new ContractValidation();
        using var value = JsonDocument.Parse("""{"pid":"fixture"}""");
        var result = validator.Validate(SchemaPrefix + "domain/session-id.schema.json", value.RootElement);
        Assert.False(result.IsValid);
        Assert.Contains(result.Violations, problem => problem.Path == "/pid");
        Assert.Equal("rpc.invalid_params", ValidationResult.InvalidParamsCode);
    }

    [Fact]
    public void ContractsPreserveNullAndIgnoreAdditiveResponseFields()
    {
        var response = """
            {"id":42,"jsonrpc":"2.0","result":null,"futureField":"ignored"}
            """;
        var validator = new ContractValidation();
        using var json = JsonDocument.Parse(response);
        Assert.True(validator.Validate(SchemaPrefix + "rpc/response.schema.json", json.RootElement).IsValid);

        var dto = ContractValidation.Decode<RpcResponse>(SchemaPrefix + "rpc/response.schema.json", json.RootElement, validator);
        using var serialized = JsonDocument.Parse(ContractValidation.Encode(dto));
        Assert.Equal(JsonValueKind.Null, serialized.RootElement.GetProperty("result"u8).ValueKind);
        Assert.False(serialized.RootElement.TryGetProperty("futureField"u8, out _));
    }

    private static byte[] EncodeDto(string stem, string id, JsonElement value, ContractValidation validator) => stem switch
    {
        "config/config-document" => RoundTrip<ConfigDocument>(id, value, validator),
        "config/pipeline-config" => RoundTrip<PipelineConfig>(id, value, validator),
        "config/secret-ref" => RoundTrip<string>(id, value, validator),
        "config/target-config" => RoundTrip<TargetConfig>(id, value, validator),
        "domain/action-result" => RoundTrip<ActionResult>(id, value, validator),
        "domain/app-view" => RoundTrip<AppView>(id, value, validator),
        "domain/event-envelope" => RoundTrip<EventEnvelope>(id, value, validator),
        "domain/game-context" => RoundTrip<GameContext>(id, value, validator),
        "domain/health" => RoundTrip<Health>(id, value, validator),
        "domain/problem" => RoundTrip<Problem>(id, value, validator),
        "domain/run-trace" => RoundTrip<RunTrace>(id, value, validator),
        "domain/session-id" => RoundTrip<SessionId>(id, value, validator),
        "domain/source-observation" => RoundTrip<SourceObservation>(id, value, validator),
        "domain/state-delta" => RoundTrip<StateDelta>(id, value, validator),
        "domain/tray-view" => RoundTrip<TrayView>(id, value, validator),
        "plugins/plugin-manifest" => RoundTrip<PluginManifest>(id, value, validator),
        "rpc/filter-inspection" => RoundTrip<FilterRulePage>(id, value, validator),
        "rpc/sound-folders" => RoundTrip<SoundFolderResult>(id, value, validator),
        "rpc/game-discovery" => RoundTrip<GameDiscoveryResult>(id, value, validator),
        "rpc/ha-login" => RoundTrip<HaLogin>(id, value, validator),
        "rpc/ha-scan" => RoundTrip<HaScan>(id, value, validator),
        "rpc/light-inventory" => RoundTrip<LightInventory>(id, value, validator),
        "rpc/hello" => RoundTrip<HelloResult>(id, value, validator),
        "rpc/lagged" => RoundTrip<LaggedParams>(id, value, validator),
        "rpc/notification" => RoundTrip<RpcNotification>(id, value, validator),
        "rpc/operation" => RoundTrip<OperationReceipt>(id, value, validator),
        "rpc/request" => RoundTrip<RpcRequest>(id, value, validator),
        "rpc/response" => RoundTrip<RpcResponse>(id, value, validator),
        "rpc/ui-method" => RoundTrip<UiMethodEnum>(id, value, validator),
        _ => throw new InvalidOperationException("The fixture has no generated DTO mapping."),
    };

    private static byte[] RoundTrip<T>(string id, JsonElement value, ContractValidation validator)
        where T : notnull =>
        ContractValidation.Encode(ContractValidation.Decode<T>(id, value, validator));

    private static string FindCheckout()
    {
        for (var directory = new DirectoryInfo(AppContext.BaseDirectory); directory is not null; directory = directory.Parent)
        {
            if (File.Exists(Path.Combine(directory.FullName, "FilterLight.slnx")))
            {
                return directory.FullName;
            }
        }

        throw new InvalidOperationException("The FilterLight checkout could not be located.");
    }
}
