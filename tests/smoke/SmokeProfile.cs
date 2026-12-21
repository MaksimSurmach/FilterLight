using FilterLight.Platform.Detectors.CloudFiles;

namespace FilterLight.Smoke;

internal sealed class SmokeProfile : IDisposable
{
    private const string Prefix = "FilterLight-M1-";
    private const string Marker = ".filterlight-smoke-owner";
    private readonly DirectoryInfo directory = Directory.CreateTempSubdirectory(Prefix);
    internal string Root => directory.FullName;
    internal string Token { get; } = Guid.NewGuid().ToString("N");

    internal string Game { get; }

    internal SmokeProfile(string game)
    {
        Game = game;
        File.WriteAllText(Path.Combine(Root, Marker), Token);
    }

    internal static string ValidateSound(string root, string token, string path, string game)
    {
        Validate(root, token);
        if (!Path.IsPathFullyQualified(path) || Path.GetFullPath(path) != path)
            throw new InvalidDataException("Unapproved smoke sound path.");
        var relative = Path.GetRelativePath(Path.Combine(root, "sounds"), path);
        if (relative.Split(Path.DirectorySeparatorChar) is not [var id, var key, "plain" or "cloudfiles", "currency.wav"] ||
            game is not ("poe1" or "poe2") || key != game || !Guid.TryParseExact(id, "N", out _) || new FileInfo(path).LinkTarget is not null)
            throw new InvalidDataException("Unapproved smoke sound path.");
        for (var parent = Directory.GetParent(path); parent is not null; parent = parent.Parent)
            if (parent.LinkTarget is not null) throw new InvalidDataException("Linked smoke directory.");
        return path;
    }

    private static void Validate(string root, string token)
    {
        var temp = Path.TrimEndingDirectorySeparator(Path.GetFullPath(Path.GetTempPath()));
        if (!Path.IsPathFullyQualified(root) || Path.GetFullPath(root) != root ||
            !string.Equals(Path.GetDirectoryName(root), temp, StringComparison.OrdinalIgnoreCase) ||
            !Path.GetFileName(root).StartsWith(Prefix, StringComparison.Ordinal) ||
            !Guid.TryParseExact(token, "N", out _))
            throw new InvalidDataException("Expected a disposable smoke profile.");
        for (var parent = new DirectoryInfo(root); parent is not null; parent = parent.Parent)
            if (parent.LinkTarget is not null) throw new InvalidDataException("Linked smoke profile.");
        var marker = new FileInfo(Path.Combine(root, Marker));
        if (!marker.Exists || marker.LinkTarget is not null || marker.Length != token.Length || File.ReadAllText(marker.FullName) != token)
            throw new InvalidDataException("Smoke ownership marker changed.");
    }

    public void Dispose()
    {
        Validate(Root, Token);
        var sounds = Path.Combine(Root, "sounds");
        bool cleanupFailed = false;
        if (Directory.Exists(sounds))
        {
            CloudRoot.EnsureLocal(sounds);
            foreach (var generation in Directory.EnumerateDirectories(sounds))
            {
                var name = Path.GetFileName(generation);
                if (name != "probe" && !Guid.TryParseExact(name, "N", out _)) continue;
                var candidate = Path.Combine(generation, Game, "cloudfiles");
                try
                {
                    CloudRoot.EnsureLocal(candidate);
                    if (!File.Exists(Path.Combine(candidate, ".filterlight-owner"))) continue;
                    var root = CloudRoot.Open(generation, Game);
                    switch (new WindowsCloudApi().Inspect(root))
                    {
                        case RootState.Owned:
                            WindowsCloudApi.Check(NativeCloud.CfUnregisterSyncRoot(root.DirectoryPath));
                            break;
                        case RootState.Missing: break;
                        default: throw new IOException("Unverified smoke sync-root ownership.");
                    }
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or System.Runtime.InteropServices.ExternalException)
                {
                    cleanupFailed = true;
                }
            }
        }
        if (cleanupFailed) throw new IOException("Could not clean up an owned smoke sync root.");
        directory.Delete(recursive: true);
    }
}
