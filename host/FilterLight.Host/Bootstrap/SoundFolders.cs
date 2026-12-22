using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Probes;

namespace FilterLight.Host.Bootstrap;

internal sealed partial class WindowsGameSources
{
    // Only use user-scoped locations. Never enumerate drives or write to a volume root.
    private static IEnumerable<string> Locations(GameSettings game)
    {
        if (game.DefaultSounds == null) yield break;
        yield return game.DefaultSounds;
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData, Environment.SpecialFolderOption.DoNotVerify);
        if (local.Length > 0 && string.Equals(game.DefaultSounds, Path.Combine(local, "FilterLight", "sounds", game.Key), StringComparison.OrdinalIgnoreCase))
        {
            var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile, Environment.SpecialFolderOption.DoNotVerify);
            if (profile.Length > 0 && !string.Equals(Path.GetPathRoot(profile), Path.GetPathRoot(local), StringComparison.OrdinalIgnoreCase))
                yield return Path.Combine(profile, "FilterLight", "sounds", game.Key);
        }
        yield return Path.Combine(game.GameDirectory, "FilterLight", "sounds", game.Key);
    }

    private static bool FolderError(Exception ex) =>
        ex is IOException or InvalidDataException or UnauthorizedAccessException or ArgumentException or NotSupportedException;

    // A prior path is only a candidate. The existing destination hash and verified
    // generation marker, not a path string, establish which copy may be replaced.
    internal string? PublishedRoot(GameSettings game)
    {
        if (game.GeneratedFilter == null || !File.Exists(game.GeneratedFilter)) return null;
        foreach (var path in Locations(game).Prepend(game.Sounds).Append(game.PreviousSounds).Distinct(StringComparer.OrdinalIgnoreCase))
        {
            if (path == null) continue;
            try
            {
                var root = GameSettings.ValidateSounds(path, game.Installations);
                if (Publisher(game with { Sounds = root }, "off").OwnsCurrentCopy()) return root;
            }
            catch (Exception ex) when (FolderError(ex)) { /* An inaccessible folder cannot establish ownership. */ }
        }
        return null;
    }

    internal async Task<(GameSettings Game, string? Detector)> ChooseAsync(GameSettings game, long? revision, HostRpc rpc,
        bool reopen, CancellationToken ct, bool plainCopy = false)
    {
        var search = !reopen && !game.ManualSounds && game.DefaultSounds == game.Sounds && game.Mode is "auto" or "cloudfiles";
        var paths = search ? Locations(game).Distinct(StringComparer.OrdinalIgnoreCase) : new[] { game.Sounds };
        EnvironmentFacts last = new(false, false, false, false, false, false, false, false);
        var fallback = new List<(GameSettings Game, EnvironmentFacts Facts)>();
        foreach (var path in paths)
        {
            ct.ThrowIfCancellationRequested();
            EnvironmentFacts facts;
            try
            {
                if (search) _ = GameSettings.ValidateSounds(path, game.Installations);
                GameSettings.CreateDirectory(path);
                facts = await environment.InspectAsync(new GamePaths(path, game.GameDirectory), ct).ConfigureAwait(false);
            }
            catch (Exception ex) when (search && FolderError(ex)) { continue; }
            last = facts;
            var candidate = game with { Sounds = path };
            var detector = await SelectDetectorAsync(candidate, facts, revision, rpc, ct, survey: search, cloud: plainCopy ? "failed" : "pending").ConfigureAwait(false);
            if (!search || detector == "cloudfiles") return (candidate, detector);
            if (detector == "defer") fallback.Add((candidate, facts));
        }
        foreach (var (candidate, facts) in fallback)
        {
            var detector = await SelectDetectorAsync(candidate, facts, revision, rpc, ct, cloud: "failed").ConfigureAwait(false);
            if (detector != null) return (candidate, detector);
        }
        if (search && fallback.Count == 0)
            _ = await SelectDetectorAsync(game, last, revision, rpc, ct, cloud: "failed").ConfigureAwait(false);
        return (game, null);
    }

    internal static string DescribeFolder(EnvironmentFacts facts) => facts switch
    {
        { SoundAccess: false } => "unavailable",
        { Ntfs: false } or { Location: CloudLocation.UnsupportedVolume } => "unsupported_volume",
        { Location: CloudLocation.Inside } => "sync_root",
        { CloudLibrary: false } or { DriverRunning: false } or { DriverDisabled: true } or { WindowsSupported: false } => "oplock",
        { OutsideSyncRoots: true } => "candidate",
        _ => "unknown",
    };

    // Inspect the closest existing parent of a draft location. A real open is
    // only probed when arming the detector, never on a settings page load.
    internal async Task<object> FoldersAsync(GameSettings game, string? requested, CancellationToken ct)
    {
        var folders = new List<object>();
        var paths = requested == null ? Locations(game).Prepend(game.Sounds) : new[] { requested };
        foreach (var path in paths.Distinct(StringComparer.OrdinalIgnoreCase))
        {
            ct.ThrowIfCancellationRequested();
            var status = "unavailable";
            try
            {
                var local = GameSettings.ValidateSounds(path, game.Installations);
                var dir = new DirectoryInfo(local);
                while (!dir.Exists)
                {
                    if (File.Exists(dir.FullName) || dir.Parent == null) throw new InvalidDataException();
                    dir = dir.Parent;
                }
                var facts = await environment.InspectAsync(new GamePaths(dir.FullName, game.GameDirectory), ct).ConfigureAwait(false);
                status = DescribeFolder(facts);
            }
            catch (Exception ex) when (FolderError(ex)) { /* Report the individual failed choice. */ }
            folders.Add(new { path, status });
        }
        var result = new Dictionary<string, object> { ["folders"] = folders };
        if (PublishedRoot(game) is { } active) result["active"] = active;
        return result;
    }
}
