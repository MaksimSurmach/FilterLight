using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace FilterLight.Host.Messages;

public sealed partial class MessageCatalog : IMessageCatalog
{
    private static readonly JsonSerializerOptions CatalogJson = new(JsonSerializerDefaults.Web)
    {
        RespectNullableAnnotations = true,
        RespectRequiredConstructorParameters = true,
    };

    private static readonly CatalogDocument? EmbeddedEnglish = LoadEnglish(
        () => typeof(MessageCatalog).Assembly.GetManifestResourceStream("FilterLight.Messages.en.json"));

    private readonly CatalogDocument? english;
    private readonly IReadOnlyDictionary<string, string>? translations;

    public MessageCatalog(IReadOnlyDictionary<string, string>? translations = null)
        : this(EmbeddedEnglish, translations)
    {
    }

    private MessageCatalog(CatalogDocument? english, IReadOnlyDictionary<string, string>? translations)
    {
        this.english = english;
        this.translations = translations;
    }

    internal static MessageCatalog FromResource(Func<Stream?> openResource) => new(LoadEnglish(openResource), null);

    internal static MessageCatalog Localized(IReadOnlyDictionary<string, string> strings)
    {
        var translations = new Dictionary<string, string>(strings, StringComparer.Ordinal);
        if (EmbeddedEnglish is not null)
            foreach (var (code, entry) in EmbeddedEnglish.Messages)
                if (entry is not null && strings.TryGetValue(entry.Template, out var text))
                    translations[code] = text;
        return new MessageCatalog(translations);
    }

    public RenderedMessage Render(string code, Severity severity, IReadOnlyDictionary<string, JsonElement> parameters)
    {
        ArgumentNullException.ThrowIfNull(code);
        ArgumentNullException.ThrowIfNull(parameters);

        var safeCode = ProblemCode().IsMatch(code) ? code : "unknown.error";
        if (english is null)
        {
            return RenderEmergency(safeCode, severity);
        }

        if (!english.Messages.TryGetValue(code, out var entry))
        {
            return new(safeCode, severity, english.Fallbacks.UnknownCode.Replace("{code}", safeCode, StringComparison.Ordinal));
        }

        if (entry is null || string.IsNullOrWhiteSpace(entry.Template))
        {
            return RenderEmergency(safeCode, severity);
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

            return RenderEmergency(safeCode, severity);
        }

        return new(safeCode, severity, english.Fallbacks.InvalidParameters.Replace("{code}", safeCode, StringComparison.Ordinal));
    }

    private static RenderedMessage RenderEmergency(string safeCode, Severity severity)
    {
        var text = safeCode switch
        {
            "core.abi_mismatch" => "FilterLight could not start because its core library is incompatible. Reinstall FilterLight.",
            "core.startup_failed" => "FilterLight could not start its core library. Restart FilterLight. If the problem persists, reinstall the application.",
            "core.faulted" or "core.invariant_failed" or "core.unresponsive" =>
                "FilterLight stopped processing events. Restart FilterLight and copy the diagnostic report if the error recurs.",
            "ui.setup_unavailable" => "FilterLight setup is unavailable. Retry setup or copy the diagnostic report.",
            _ => $"FilterLight could not display details for this error ({safeCode}). Copy the diagnostic report.",
        };

        return new(safeCode, severity, text);
    }

    private Dictionary<string, string>? ResolveParameters(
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
            if (!specifications.TryGetValue(name, out var specification) || specification is null)
            {
                return null;
            }

            if (specification.Values is { } choices)
            {
                if (value.ValueKind != JsonValueKind.String || value.GetString() is not { } choice ||
                    !choices.TryGetValue(choice, out var label) || string.IsNullOrWhiteSpace(label))
                {
                    return null;
                }

                values.Add(name, translations is not null && translations.TryGetValue(label, out string? translated) ? translated : label);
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

    private static CatalogDocument? LoadEnglish(Func<Stream?> openResource)
    {
        try
        {
            using var resource = openResource();
            if (resource is null)
            {
                return null;
            }

            var catalog = JsonSerializer.Deserialize<CatalogDocument>(resource, CatalogJson);
            return catalog is { SchemaVersion: 1, Language: "en", Messages.Count: > 0 } &&
                catalog.Fallbacks.UnknownCode.Contains("{code}", StringComparison.Ordinal) &&
                catalog.Fallbacks.InvalidParameters.Contains("{code}", StringComparison.Ordinal)
                ? catalog
                : null;
        }
        catch (Exception error) when (error is JsonException or IOException or BadImageFormatException)
        {
            // Return the independent text path so the host can report the original failure.
            return null;
        }
    }

    [GeneratedRegex(@"\A[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*)+\z", RegexOptions.CultureInvariant | RegexOptions.NonBacktracking)]
    private static partial Regex ProblemCode();

    [GeneratedRegex(@"\{([a-z][a-zA-Z0-9]*)\}|[{}]", RegexOptions.CultureInvariant)]
    private static partial Regex Placeholder();

    private sealed record CatalogDocument(int SchemaVersion, string Language, Fallbacks Fallbacks, IReadOnlyDictionary<string, Entry> Messages);

    private sealed record Fallbacks(string UnknownCode, string InvalidParameters);

    private sealed record Entry(string Template, IReadOnlyDictionary<string, Parameter> Parameters);

    private sealed record Parameter(IReadOnlyDictionary<string, string>? Values = null, long? Minimum = null, long? Maximum = null);
}
