using System;
using System.IO;
using System.Text.Json;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Filters;

namespace FilterLight.Host.Bootstrap;

internal sealed record GameSettings(
    string Key, GameId Id, string[] Executables, string GameDirectory, string Sounds,
    string Mode, string? OriginalFilter, string? GeneratedFilter, GameContextSettings Context, string[] Installations)
{
    internal int ProcessPollMs { get; init; } = 1000;
    internal static int Interval(JsonElement section, string name, int min, int max, int fallback) =>
        Property(section, name) is { ValueKind: JsonValueKind.Number } value && value.TryGetInt32(out int n) &&
        n >= min && n <= max ? n : fallback;

    internal string? DefaultSounds { get; init; }
    internal string? PreviousSounds { get; init; }
    internal bool ManualSounds { get; init; }
    internal bool Automatic { get; init; }
    internal string? RecoveryHash { get; init; }
    internal JsonElement SoundOptions { get; init; }
    internal bool RestoreMissing(string name) =>
        Property(Property(SoundOptions, name), "restoreMissing").ValueKind != JsonValueKind.False;

    internal static readonly string[] GameKeys = ["poe1", "poe2"];

    internal static bool Enabled(JsonElement config, string key) =>
        Property(Property(Property(config, "games"), key), "enabled").ValueKind == JsonValueKind.True;

    internal static GameSettings Read(JsonElement config, string key, string assets, bool folderSurvey = false)
    {
        var game = Property(Property(config, "games"), key);
        var sources = Property(Property(config, "sources"), key);
        var filter = Property(Property(config, "filters"), key);
        var install = LocalPath(RequiredText(game, "installPath"));
        var known = new System.Collections.Generic.HashSet<string>(StringComparer.OrdinalIgnoreCase) { install };
        foreach (var candidate in GameKeys)
        {
            var path = Text(Property(Property(config, "games"), candidate), "installPath");
            if (path is not null && Path.IsPathFullyQualified(path))
            {
                try { known.Add(Path.TrimEndingDirectorySeparator(Path.GetFullPath(path))); }
                catch (Exception ex) when (ex is IOException or ArgumentException) { }
            }
        }
        var gameDirectory = LocalPath(RequiredText(game, "myGamesPath"));
        var manual = folderSurvey ? null : Text(sources, "soundsDir");
        var standard = Path.Combine(assets, key);
        var sounds = manual is null ? standard : ValidateSounds(manual, known);
        foreach (var path in known)
            if (Contains(path, gameDirectory) || Contains(path, sounds)) throw new InvalidDataException("Game installation is read-only.");

        string[] executables = [Path.Combine(install, "PathOfExile.exe"), Path.Combine(install, "PathOfExileSteam.exe")];
        foreach (var executable in executables) _ = LocalPath(executable);

        var mode = Text(Property(sources, "filterSound"), "mode") ?? "auto";
        string? original = null, generated = null;
        if (filter.ValueKind == JsonValueKind.Object)
        {
            var source = Property(filter, "source");
            original = Text(source, "kind") == "local" ? LocalPath(RequiredText(source, "path")) : null;
            if (original is not null &&
                (!string.Equals(Path.GetDirectoryName(original), gameDirectory, StringComparison.OrdinalIgnoreCase) ||
                 !string.Equals(Path.GetExtension(original), ".filter", StringComparison.OrdinalIgnoreCase)))
                throw new InvalidDataException("The original filter must be in the confirmed My Games directory.");
            var name = Filename(RequiredText(filter, "generatedName"));
            if (!name.EndsWith(".filter", StringComparison.OrdinalIgnoreCase)) name += ".filter";
            generated = LocalPath(Path.Combine(gameDirectory, name));
            if (string.Equals(original, generated, StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException("The original filter and generated filter share a path.");
        }
        var log = Property(sources, "clientLog");
        var poll = Property(sources, "logPollMs");
        var context = new GameContextSettings(
            Property(log, "enabled").ValueKind != JsonValueKind.False,
            Text(game, "logPath") ?? Path.Combine(install, "logs", "Client.txt"),
            TimeSpan.FromMilliseconds(poll.ValueKind == JsonValueKind.Number ? poll.GetInt32() : 250),
            Property(sources, "checkGameSettings").ValueKind != JsonValueKind.False,
            Text(game, "iniPath"), Interval(Property(config, "health"), "gameSettingsIntervalSec", 5, 300, 30));
        return new(key, key == "poe1" ? GameId.Poe1 : GameId.Poe2, executables, gameDirectory, sounds, mode, original, generated, context, [.. known])
        {
            DefaultSounds = standard,
            ManualSounds = manual != null,
            PreviousSounds = Text(sources, "previousSoundsDir"),
            ProcessPollMs = Interval(sources, "processPollMs", 250, 5000, 1000),
            Automatic = Text(filter, "regeneration") == "automatic" && Property(filter, "bindings") is
            { ValueKind: JsonValueKind.Array } bindings && bindings.GetArrayLength() > 0,
            SoundOptions = Property(Property(config, "sounds"), key),
        };
    }

    internal static string ValidateSounds(string path, System.Collections.Generic.IEnumerable<string> installations)
    {
        if (path.Length is < 4 or > 1024 || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] != Path.DirectorySeparatorChar ||
            path.AsSpan(3).IndexOfAny(Path.GetInvalidPathChars()) >= 0)
            throw new InvalidDataException("Expected a local sound folder.");
        if (new DriveInfo(path).DriveType is not (DriveType.Fixed or DriveType.Removable or DriveType.Ram))
            throw new InvalidDataException("Expected a local drive.");
        var local = LocalPath(path);
        foreach (var segment in local[3..].Split(Path.DirectorySeparatorChar)) _ = Filename(segment);
        foreach (var install in installations)
            if (Contains(install, local) || Contains(local, install)) throw new InvalidDataException("Game installation is read-only.");
        return local;
    }

    internal static string LocalPath(string path)
    {
        if (!Path.IsPathFullyQualified(path)) throw new InvalidDataException("Expected a confirmed local path.");
        path = Path.TrimEndingDirectorySeparator(path);
        LocalFiles.Validate(path);
        return path;
    }

    internal static string Filename(string name)
    {
        if (string.IsNullOrEmpty(name) || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 ||
            name.EndsWith(' ') || name.EndsWith('.') || Path.GetFileName(name) != name || ReservedName(name))
            throw new InvalidDataException("Expected a single permitted filename.");
        return name;
    }

    private static bool ReservedName(string name)
    {
        var key = name.Split('.', 2)[0].TrimEnd().ToUpperInvariant();
        return key is "CON" or "PRN" or "AUX" or "NUL" or "CONIN$" or "CONOUT$" ||
            (key.Length == 4 && (key.StartsWith("COM", StringComparison.Ordinal) || key.StartsWith("LPT", StringComparison.Ordinal)) &&
             key[3] is >= '0' and <= '9' or '¹' or '²' or '³');
    }

    internal static bool Contains(string root, string path) =>
        path.Equals(root, StringComparison.OrdinalIgnoreCase) ||
        path.StartsWith(Path.EndsInDirectorySeparator(root) ? root : root + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase);

    internal static JsonElement Property(JsonElement value, string name) =>
        value.ValueKind == JsonValueKind.Object && value.TryGetProperty(name, out var property) ? property : default;

    internal static string? Text(JsonElement value, string name)
    {
        var property = Property(value, name);
        return property.ValueKind == JsonValueKind.String ? property.GetString() : null;
    }

    internal static string RequiredText(JsonElement value, string name) =>
        Text(value, name) ?? throw new InvalidDataException("Incomplete host settings.");

    internal static void CreateDirectory(string path)
    {
        _ = LocalPath(path);
        Directory.CreateDirectory(path);
        _ = LocalPath(path);
    }
}

internal sealed record GameContextSettings(bool LogEnabled, string LogPath, TimeSpan LogPoll, bool IniEnabled, string? IniPath, int IniSeconds = 30);
