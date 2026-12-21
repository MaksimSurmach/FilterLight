using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Context;
using FilterLight.Platform.Filters;
using FilterLight.Platform.Processes;
using Microsoft.Win32;

namespace FilterLight.Platform.Discovery;

public sealed record GameDiscoveryFacts([property: JsonPropertyName("games")] IReadOnlyList<GameFacts> Games);
public sealed record GameFacts(
    [property: JsonPropertyName("game")] string Game,
    [property: JsonPropertyName("installPaths")] IReadOnlyList<string> InstallPaths,
    [property: JsonPropertyName("myGamesPath")] string? MyGamesPath,
    [property: JsonPropertyName("filtersComplete")] bool FiltersComplete,
    [property: JsonPropertyName("filters")] IReadOnlyList<FilterFact> Filters,
    [property: JsonPropertyName("selection")] IReadOnlyDictionary<string, string> Selection);
public sealed record FilterFact(
    [property: JsonPropertyName("fileName")] string FileName,
    [property: JsonPropertyName("generated")] bool Generated);

// The host reports local facts only. Installation choice and interpretation of INI values
// belong to the core. Never open an executable, original filter or game asset here.
public sealed class GameDiscovery
{
    private const string Standalone = "PathOfExile.exe";
    private const string Steam = "PathOfExileSteam.exe";
    private readonly string assets;
    private readonly Func<string> documents;
    private readonly Func<string, string, IEnumerable<string>> installations;
    private readonly IProcessFacts processes;

    public GameDiscovery(string assets) : this(assets,
        () => Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments, Environment.SpecialFolderOption.DoNotVerify),
        InstallationFolders, new WindowsProcessFacts([Standalone, Steam]))
    { }

    internal GameDiscovery(string assets, Func<string> documents,
        Func<string, string, IEnumerable<string>> installations, IProcessFacts processes)
    {
        this.assets = assets;
        this.documents = documents;
        this.installations = installations;
        this.processes = processes;
    }

    public Task<GameDiscoveryFacts> FindAsync(CancellationToken ct) => Task.Run(async () =>
    {
        string root;
        try { root = documents(); }
        catch (Exception ex) when (Unavailable(ex)) { root = ""; }
        IReadOnlyList<ProcessFact> running;
        try { running = (await processes.SnapshotAsync(ct).ConfigureAwait(false)).Processes; }
        catch (ProcessFactsException) { running = []; }
        var facts = new GameDiscoveryFacts([
            await InspectAsync(ContextGame.Poe1, "poe1", "Path of Exile", "238960", root, running, ct).ConfigureAwait(false),
            await InspectAsync(ContextGame.Poe2, "poe2", "Path of Exile 2", "2694490", root, running, ct).ConfigureAwait(false)
        ]);
        // Account for JSON escaping, including non-ASCII names. Bounded paths and INI
        // fields fit by themselves. Retain the selected filename first on each side.
        while (facts.Games.Any(game => game.Filters.Count > 1) && JsonSerializer.SerializeToUtf8Bytes(facts).Length > 60000)
        {
            facts = new GameDiscoveryFacts(facts.Games.Select(f => f.Filters.Count <= 1 ? f : f with
            {
                Filters = f.Filters.Take(f.Filters.Count / 2).ToArray(),
                FiltersComplete = false
            }).ToArray());
        }
        return facts;
    }, ct);

    private async Task<GameFacts> InspectAsync(ContextGame game, string key, string title, string steamId,
        string root, IReadOnlyList<ProcessFact> running, CancellationToken ct)
    {
        var found = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var active = running.Take(32).Select(f => Path.GetDirectoryName(f.ExecutablePath))
            .OfType<string>().Where(path => title.Equals(Path.GetFileName(path), StringComparison.OrdinalIgnoreCase));
        foreach (var folder in active.Concat(installations(title, steamId)).Take(96))
        {
            ct.ThrowIfCancellationRequested();
            try
            {
                var path = Path.TrimEndingDirectorySeparator(folder.Replace('/', '\\'));
                if (!LocalEntry(path, true)) continue;
                if (LocalEntry(Path.Combine(path, Standalone), false) || LocalEntry(Path.Combine(path, Steam), false))
                    found.Add(path);
                if (found.Count >= 4) break;
            }
            catch (Exception ex) when (Unavailable(ex)) { /* Ignore this stale registration. */ }
        }

        string? directory = null;
        var filters = new List<FilterFact>();
        bool complete = false;
        var selection = new Dictionary<string, string>();
        try
        {
            var path = Path.Combine(root, "My Games", title);
            if (LocalEntry(path, true))
            {
                directory = path;
                if (LocalEntry(Path.Combine(path, UserIniReader.Filename(game)), false))
                {
                    var keys = await new UserIniReader(root).ReadApprovedKeysAsync(game, ct).ConfigureAwait(false);
                    if (keys.Selected is { Length: > 0 and <= 256 }) selection["itemFilter"] = keys.Selected;
                    if (keys.Loaded is { Length: > 0 and <= 256 }) selection["itemFilterLoadedSuccessfully"] = keys.Loaded;
                }
                var journals = JournalNames(Path.Combine(assets, key), ct);
                complete = CollectFilters(key, path, selection.GetValueOrDefault("itemFilter"), journals, filters, ct);
            }
        }
        catch (Exception ex) when (Unavailable(ex)) { /* Manual setup remains available for inaccessible folders. */ }
        return new(key, found.ToArray(), directory, complete, filters, selection);
    }

    private static bool CollectFilters(string key, string path, string? selected, HashSet<string> journals,
        List<FilterFact> filters, CancellationToken ct)
    {
        bool complete = true;
        int visited = 0;
        foreach (var entry in new DirectoryInfo(path).EnumerateFileSystemInfos())
        {
            ct.ThrowIfCancellationRequested();
            if (++visited > 2048) return false;
            if (entry is not FileInfo file || !file.Extension.Equals(".filter", StringComparison.OrdinalIgnoreCase)) continue;
            if (file.Name.Length is <= 7 or > 128 || (file.Attributes & (FileAttributes.Offline | FileAttributes.ReparsePoint | FileAttributes.Device)) != 0)
            {
                complete = false;
                continue;
            }
            bool priority = file.Name.Equals(selected, StringComparison.OrdinalIgnoreCase);
            if (filters.Count == 48)
            {
                complete = false;
                if (!priority) continue;
                filters.RemoveAt(filters.Count - 1);
            }
            var fact = new FilterFact(file.Name, file.Name.StartsWith("FilterLight", StringComparison.OrdinalIgnoreCase)
                || journals.Contains(FilterPublisher.JournalPrefix(key, file.FullName)));
            if (priority) filters.Insert(0, fact);
            else filters.Add(fact);
        }
        return complete;
    }

    private static HashSet<string> JournalNames(string directory, CancellationToken ct)
    {
        var prefixes = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (!LocalEntry(directory, true)) return prefixes;
        foreach (var file in new DirectoryInfo(directory).EnumerateFileSystemInfos().Take(2048))
        {
            ct.ThrowIfCancellationRequested();
            // The journal prefix binds the destination path. A match is a conservative
            // hint only. Verifying ownership would require reading the user's filter.
            if (file is FileInfo && file.Name.Length == 139 && file.Name.EndsWith(".json", StringComparison.OrdinalIgnoreCase))
                prefixes.Add(file.Name[..70]);
        }
        return prefixes;
    }

    private static bool LocalEntry(string path, bool directory)
    {
        try
        {
            if (path.Length is < 4 or > 512 || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] != '\\'
                || path.AsSpan(2).Contains(':') || Path.GetFullPath(path) != path || new DriveInfo(path[..3]).DriveType != DriveType.Fixed)
                return false;
            // Check ancestors from the drive down before probing anything inside them.
            for (int i = 3; i <= path.Length; i++)
            {
                if (i != path.Length && path[i] != '\\') continue;
                var attributes = File.GetAttributes(path[..i]);
                if ((attributes & (FileAttributes.ReparsePoint | FileAttributes.Offline | FileAttributes.Device)) != 0 ||
                    attributes.HasFlag(FileAttributes.Directory) != (i < path.Length || directory)) return false;
            }
            LocalFiles.Validate(path);
            return true;
        }
        catch (Exception ex) when (Unavailable(ex)) { return false; }
    }

    private static IEnumerable<string> InstallationFolders(string title, string steamId)
    {
        // Steam sometimes leaves InstallLocation empty on secondary libraries.
        foreach (string view in new[] { @"SOFTWARE", @"SOFTWARE\WOW6432Node" })
        {
            string key = $@"HKEY_LOCAL_MACHINE\{view}\Microsoft\Windows\CurrentVersion\Uninstall";
            if (ReadPath($@"{key}\Steam App {steamId}", "InstallLocation") is string steam) yield return steam;
            if (ReadPath($@"{key}\{title}", "InstallLocation") is string standalone) yield return standalone;
        }
        if (ReadPath(@"HKEY_CURRENT_USER\Software\Valve\Steam", "SteamPath") is string client)
            yield return Path.Combine(client, "steamapps", "common", title);
        foreach (var location in new[] { Environment.SpecialFolder.ProgramFiles, Environment.SpecialFolder.ProgramFilesX86 })
        {
            string folder = Environment.GetFolderPath(location, Environment.SpecialFolderOption.DoNotVerify);
            yield return Path.Combine(folder, "Grinding Gear Games", title);
            yield return Path.Combine(folder, "Steam", "steamapps", "common", title);
        }
        string[] drives;
        try { drives = Environment.GetLogicalDrives(); }
        catch (Exception ex) when (Unavailable(ex)) { yield break; }
        foreach (var candidate in SteamLibraryFolders(title, drives)) yield return candidate;
    }

    // Probe only this conventional path. LocalEntry rejects non-fixed drives
    // before any filesystem lookup and checks every ancestor for redirection.
    internal static IEnumerable<string> SteamLibraryFolders(string title, IEnumerable<string> roots) =>
        roots.Select(root => Path.Combine(root, "SteamLibrary", "steamapps", "common", title));

    private static string? ReadPath(string key, string value)
    {
        try { return Registry.GetValue(key, value, null) as string; }
        catch (Exception ex) when (Unavailable(ex)) { return null; }
    }

    private static bool Unavailable(Exception error) => error is IOException or UnauthorizedAccessException
        or SecurityException or ArgumentException or NotSupportedException;
}
