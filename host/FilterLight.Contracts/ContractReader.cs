using System;
using System.Collections.Generic;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace FilterLight.Contracts;

/// <summary>Validation and compatible projection of an API output.</summary>
public readonly record struct OutputReadResult(ValidationResult Validation, JsonElement? Value, bool RequiresSnapshot);

/// <summary>Reads output-only values with compatibility for newer API minor versions.</summary>
public sealed class ContractReader
{
    private const string ReaderSchemaPrefix = "https://filterlight.local/output-reader-schemas/";
    private static readonly ReaderMetadata Metadata =
        JsonSerializer.Deserialize<ReaderMetadata>(OutputReaderData.Json, JsonSerializerOptions.Web)
        ?? throw new InvalidOperationException("Output reader metadata is missing.");

    private readonly ContractValidation strict = new();
    private readonly ContractValidation compatible = new(BuildReaderSchemas());

    public OutputReadResult Read(string schemaId, JsonElement value)
    {
        var readerRoot = Metadata.Roots.TryGetValue(schemaId, out var route);
        var validation = readerRoot
            ? compatible.Validate(ReaderSchemaId(schemaId), value)
            : strict.Validate(schemaId, value);
        if (!validation.IsValid)
        {
            return new(validation, null, false);
        }

        if (route is null)
        {
            return new(validation, value.Clone(), false);
        }

        var requiresSnapshot = false;
        var normalized = Normalize(route, JsonNode.Parse(value.GetRawText()), ref requiresSnapshot);
        return new(validation, JsonSerializer.SerializeToElement(normalized), requiresSnapshot);
    }

    private static Dictionary<string, string> BuildReaderSchemas()
    {
        var documents = new Dictionary<string, JsonNode>(StringComparer.Ordinal);
        foreach (var (schemaId, schema) in ContractValidation.LoadCanonicalSchemas())
        {
            documents.Add(schemaId, JsonNode.Parse(schema)
                ?? throw new InvalidOperationException("Output reader schema is missing."));
        }

        foreach (var patch in Metadata.Patches)
        {
            var projection = documents[patch.SchemaId];
            var parent = projection;
            foreach (var segment in patch.Path.AsSpan(0, patch.Path.Length - 1))
            {
                parent = AtSegment(parent, segment)
                    ?? throw new InvalidOperationException("Output reader metadata does not match the canonical schemas.");
            }
            var key = patch.Path[^1];
            if (AtSegment(parent, key) is null)
            {
                throw new InvalidOperationException("Output reader metadata does not match the canonical schemas.");
            }

            var replacement = JsonNode.Parse(patch.Value.GetRawText());
            if (parent is JsonArray array)
            {
                array[int.Parse(key, System.Globalization.CultureInfo.InvariantCulture)] = replacement;
            }
            else
            {
                parent[key] = replacement;
            }
        }

        // Corvus caches compiled schemas by URI across validation instances.
        // Give the output projections a separate local URI namespace.
        var readerSchemas = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var (schemaId, projection) in documents)
        {
            RewriteSchemaIds(projection);
            readerSchemas.Add(ReaderSchemaId(schemaId), projection.ToJsonString());
        }
        return readerSchemas;
    }

    private static string ReaderSchemaId(string schemaId) =>
        ReaderSchemaPrefix + schemaId[ContractValidation.SchemaPrefix.Length..];

    private static void RewriteSchemaIds(JsonNode? node)
    {
        if (node is JsonObject record)
        {
            RewriteReference(record, "$id");
            RewriteReference(record, "$ref");
            foreach (var (_, child) in record)
            {
                RewriteSchemaIds(child);
            }
        }
        else if (node is JsonArray array)
        {
            foreach (var child in array)
            {
                RewriteSchemaIds(child);
            }
        }
    }

    private static void RewriteReference(JsonObject record, string key)
    {
        if (record[key] is JsonValue value && value.TryGetValue<string>(out var reference) &&
            reference.StartsWith(ContractValidation.SchemaPrefix, StringComparison.Ordinal))
        {
            record[key] = ReaderSchemaId(reference);
        }
    }

    private static JsonNode? AtSegment(JsonNode node, string key) =>
        node is JsonArray array
            ? array[int.Parse(key, System.Globalization.CultureInfo.InvariantCulture)]
            : node[key];

    private static JsonNode? Normalize(string route, JsonNode? value, ref bool requiresSnapshot)
    {
        var instruction = Metadata.Normalizers[route];
        if (instruction.Values is { } values &&
            value is JsonValue scalar && scalar.TryGetValue<string>(out var token) &&
            Array.IndexOf(values, token) < 0)
        {
            return JsonValue.Create(Metadata.Fallback);
        }

        if (instruction.Items is { } nextItem && value is JsonArray items)
        {
            for (var index = 0; index < items.Count; index++)
            {
                var old = items[index];
                var normalized = Normalize(nextItem, old, ref requiresSnapshot);
                if (!ReferenceEquals(old, normalized))
                {
                    items[index] = normalized;
                }
            }
        }

        if (value is not JsonObject record)
        {
            return value;
        }

        if (instruction.Tag is { } tag)
        {
            var name = record[tag]?.GetValue<string>();
            if (name is null ||
                instruction.Variants is not { } variants ||
                !variants.TryGetValue(name, out var next))
            {
                requiresSnapshot |= instruction.RequiresSnapshot;
                return new JsonObject { [tag] = Metadata.Fallback };
            }

            return next is null ? value : Normalize(next, value, ref requiresSnapshot);
        }

        if (instruction.Fields is { } fields)
        {
            foreach (var (key, next) in fields)
            {
                if (!record.TryGetPropertyValue(key, out var old))
                {
                    continue;
                }

                var normalized = Normalize(next, old, ref requiresSnapshot);
                if (!ReferenceEquals(old, normalized))
                {
                    record[key] = normalized;
                }
            }
        }
        return value;
    }

    private sealed record ReaderMetadata(
        string Fallback,
        Dictionary<string, string?> Roots,
        Dictionary<string, Normalizer> Normalizers,
        SchemaPatch[] Patches);

    private sealed record SchemaPatch(string SchemaId, string[] Path, JsonElement Value);

    private sealed record Normalizer(
        string[]? Values,
        Dictionary<string, string>? Fields,
        string? Items,
        string? Tag,
        Dictionary<string, string?>? Variants,
        bool RequiresSnapshot);
}
