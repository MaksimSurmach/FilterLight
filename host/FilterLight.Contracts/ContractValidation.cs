using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.Json;
using Corvus.Text.Json;
using Corvus.Text.Json.Validator;
using JsonElement = System.Text.Json.JsonElement;

namespace FilterLight.Contracts;

public readonly record struct FieldViolation(string Path);

public readonly record struct ValidationResult(bool IsValid, IReadOnlyList<FieldViolation> Violations)
{
    public const string InvalidParamsCode = "rpc.invalid_params";
}

/// <summary>Draft 7 validation against local documents before wire DTO decoding.</summary>
public sealed class ContractValidation
{
    internal const string SchemaPrefix = "https://filterlight.local/schemas/";
    private readonly Dictionary<string, JsonSchema> validators;

    public ContractValidation(IReadOnlyDictionary<string, string>? documents = null)
    {
        var utf8Documents = (documents ?? LoadCanonicalSchemas())
            .ToDictionary(pair => pair.Key, pair => Encoding.UTF8.GetBytes(pair.Value), StringComparer.Ordinal);
        var options = new JsonSchema.Options(
            alwaysAssertFormat: true,
            additionalDocumentResolver: Resolve);

        validators = utf8Documents.Keys.ToDictionary(
            id => id,
            id => JsonSchema.FromUri(id, options, false),
            StringComparer.Ordinal);

        bool Resolve(string id, out ReadOnlyMemory<byte> utf8Json)
        {
            if (utf8Documents.TryGetValue(id, out var document))
            {
                utf8Json = document;
                return true;
            }

            utf8Json = default;
            return false;
        }
    }

    public ValidationResult Validate(string schemaId, JsonElement value)
    {
        var validator = validators[schemaId];
        using var collector = JsonSchemaResultsCollector.Create(JsonSchemaResultsLevel.Basic);
        if (validator.Validate(value.GetRawText(), collector))
        {
            return new ValidationResult(true, []);
        }

        var paths = new SortedSet<string>(StringComparer.Ordinal);
        foreach (var result in collector.EnumerateResults())
        {
            if (!result.IsMatch)
            {
                paths.Add(result.GetDocumentEvaluationLocationText());
            }
        }

        return new ValidationResult(false, paths.Select(path => new FieldViolation(path)).ToArray());
    }

    public static T Decode<T>(
        string schemaId,
        JsonElement value,
        ContractValidation validator)
        where T : notnull
    {
        ArgumentNullException.ThrowIfNull(validator);
        var validation = validator.Validate(schemaId, value);
        if (!validation.IsValid)
        {
            throw new InvalidContractParamsException(validation.Violations);
        }

        return value.Deserialize<T>(Generated.Converter.Settings)
            ?? throw new System.Text.Json.JsonException("The generated contract did not produce a value.");
    }

    public static byte[] Encode<T>(T value) => JsonSerializer.SerializeToUtf8Bytes(value, Generated.Converter.Settings);

    internal static IReadOnlyDictionary<string, string> LoadCanonicalSchemas()
    {
        const string prefix = "FilterLight.Schema.";
        var assembly = typeof(ContractValidation).Assembly;
        var documents = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var resource in assembly.GetManifestResourceNames())
        {
            if (!resource.StartsWith(prefix, StringComparison.Ordinal))
            {
                continue;
            }

            var schemaId = SchemaPrefix + resource[prefix.Length..].Replace('\\', '/');
            using var stream = assembly.GetManifestResourceStream(resource)
                ?? throw new InvalidOperationException("The embedded contract schema is missing.");
            using var text = new StreamReader(stream);
            documents.Add(schemaId, text.ReadToEnd());
        }

        return documents;
    }
}

public sealed class InvalidContractParamsException(IReadOnlyList<FieldViolation> violations)
    : Exception("The contract input is invalid.")
{
    public string Code { get; } = ValidationResult.InvalidParamsCode;
    public IReadOnlyList<FieldViolation> Violations { get; } = violations;
}
