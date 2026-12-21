using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text.Json;

namespace FilterLight.Host.Messages;

internal sealed class AppLanguage
{
    private readonly Dictionary<string, string>? strings;
    internal string Code { get; }
    internal IMessageCatalog Messages { get; }

    internal static string Resolve(string? setting, string system)
    {
        if (setting is null or "auto")
        {
            string primary = system.Split('-')[0];
            setting = primary switch
            {
                "zh" => system is "zh-TW" or "zh-HK" or "zh-MO" || system.StartsWith("zh-Hant", StringComparison.OrdinalIgnoreCase)
                    ? "zh-TW" : "zh-CN",
                "pt" => "pt-BR",
                _ => primary,
            };
        }
        return setting is "ru" or "ja" or "ko" or "es" or "pt-BR" or "de" or "fr" or "zh-CN" or "zh-TW" ? setting : "en";
    }

    internal AppLanguage(string? setting, IMessageCatalog fallback)
    {
        Code = Resolve(setting, CultureInfo.CurrentUICulture.Name);
        Messages = fallback;
        if (Code == "en") return;
        try
        {
            using var stream = typeof(AppLanguage).Assembly.GetManifestResourceStream($"FilterLight.Locales.{Code}.json");
            if (stream is not null) strings = JsonSerializer.Deserialize<Dictionary<string, string>>(stream);
            if (strings is not null) Messages = MessageCatalog.Localized(strings);
        }
        catch (Exception ex) when (ex is IOException or JsonException)
        {
            System.Diagnostics.Trace.TraceWarning("FilterLight is using the English message catalog.");
        }
    }

    internal string Text(string source) =>
        strings is not null && strings.TryGetValue(source, out string? text) && !string.IsNullOrWhiteSpace(text) ? text : source;
}
