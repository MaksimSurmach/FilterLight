using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace FilterLight.Host.Messages;

public sealed partial class MessageCatalog(IReadOnlyDictionary<string, string>? translations = null) : IMessageCatalog
{
    private static readonly CatalogDocument English = LoadEnglish();

    public RenderedMessage Render(string code, Severity severity, IReadOnlyDictionary<string, JsonElement> parameters)
    {
        ArgumentNullException.ThrowIfNull(code);
        ArgumentNullException.ThrowIfNull(parameters);

        var safeCode = ProblemCode().IsMatch(code) ? code : "unknown.error";
        if (!English.Messages.TryGetValue(code, out var entry))
        {
            return new(safeCode, severity, English.Fallbacks.UnknownCode.Replace("{code}", safeCode, StringComparison.Ordinal));
        }

        var values = ResolveParameters(entry.Parameters, parameters);
        if (values is not null)
        {
            string? localized = null;
            if (translations is not null && translations.TryGetValue(code, out var translation) && translation.Length > 0)
            {
                localized = Interpolate(translation, values);
            }

            var text = localized ?? Interpolate(entry.Template, values);
            if (!string.IsNullOrEmpty(text))
            {
                return new(safeCode, severity, text);
            }
        }

        return new(safeCode, severity, English.Fallbacks.InvalidParameters.Replace("{code}", safeCode, StringComparison.Ordinal));
    }

    private static Dictionary<string, string>? ResolveParameters(
        IReadOnlyDictionary<string, Parameter> specifications,
        IReadOnlyDictionary<string, JsonElement> provided)
    {
        if (specifications.Count != provided.Count)
        {
            return null;
        }

        var values = new Dictionary<string, string>(StringComparer.Ordinal);
        foreach (var (name, value) in provided)
        {
            if (!specifications.TryGetValue(name, out var specification))
            {
                return null;
            }

            if (specification.Values is { } choices)
            {
                if (value.ValueKind != JsonValueKind.String || value.GetString() is not { } choice ||
                    !choices.TryGetValue(choice, out var label))
                {
                    return null;
                }

                values.Add(name, label);
            }
            else
            {
                if (specification.Minimum is not { } minimum || specification.Maximum is not { } maximum ||
                    value.ValueKind != JsonValueKind.Number || !value.TryGetDouble(out var number) ||
                    !double.IsInteger(number) || Math.Abs(number) > 9007199254740991 || number < minimum || number > maximum)
                {
                    return null;
                }

                values.Add(name, ((long)number).ToString(CultureInfo.InvariantCulture));
            }
        }

        return values;
    }

    private static string? Interpolate(string template, Dictionary<string, string> values)
    {
        var used = new HashSet<string>(StringComparer.Ordinal);
        var valid = true;
        var text = Placeholder().Replace(template, match =>
        {
            var name = match.Groups[1].Value;
            if (!values.TryGetValue(name, out var value))
            {
                valid = false;
                return string.Empty;
            }

            used.Add(name);
            return value;
        });
        return valid && used.Count == values.Count ? text : null;
    }

    private static CatalogDocument LoadEnglish()
    {
        using var resource = typeof(MessageCatalog).Assembly.GetManifestResourceStream("FilterLight.Messages.en.json")
            ?? throw new InvalidOperationException("The embedded FilterLight message catalog is missing.");
        var catalog = JsonSerializer.Deserialize<CatalogDocument>(resource, JsonSerializerOptions.Web);
        return catalog is { SchemaVersion: 1, Language: "en" }
            ? catalog
            : throw new InvalidOperationException("The embedded FilterLight message catalog is incompatible.");
    }

    [GeneratedRegex(@"\A[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)+\z", RegexOptions.CultureInvariant | RegexOptions.NonBacktracking)]
    private static partial Regex ProblemCode();

    [GeneratedRegex(@"\{([a-z][a-zA-Z0-9]*)\}|[{}]", RegexOptions.CultureInvariant)]
    private static partial Regex Placeholder();

    private sealed record CatalogDocument(int SchemaVersion, string Language, Fallbacks Fallbacks, IReadOnlyDictionary<string, Entry> Messages);

    private sealed record Fallbacks(string UnknownCode, string InvalidParameters);

    private sealed record Entry(string Template, IReadOnlyDictionary<string, Parameter> Parameters);

    private sealed record Parameter(IReadOnlyDictionary<string, string>? Values, long? Minimum, long? Maximum);
}
