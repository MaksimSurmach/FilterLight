using System;
using System.IO;
using System.Text;
using static FilterLight.Platform.Detectors.CloudFiles.NativeCloud;

namespace FilterLight.Platform.Detectors.CloudFiles;

public enum RootState { Missing, Owned, Foreign }

public sealed class CloudRoot
{
    public string DirectoryPath { get; }
    internal byte[] Identity { get; }
    private readonly Guid owner;
    private CloudRoot(string path, string game, Guid id)
    {
        DirectoryPath = path;
        owner = id;
        Identity = Encoding.UTF8.GetBytes($"FilterLight/{game}/{id:N}");
    }

    /// The caller supplies the approved FilterLight sound directory, never an arbitrary sync root.
    public static CloudRoot Open(string sounds, string game)
    {
        if (game is not ("poe1" or "poe2")) throw new ArgumentOutOfRangeException(nameof(game));
        if (!Path.IsPathFullyQualified(sounds)) throw new ArgumentException("Expected absolute sounds directory.", nameof(sounds));
        var root = Path.Combine(sounds, game, "cloudfiles");
        var marker = Path.Combine(root, ".filterlight-owner");
        var fresh = !Directory.Exists(root);
        EnsureLocal(root);
        if (fresh)
        {
            var parent = Directory.CreateDirectory(Path.Combine(sounds, game));
            EnsureLocal(parent.FullName);
            if (WindowsCloudApi.Query(parent.FullName, []) != RootState.Missing) throw new IOException("Nested sync roots are unsupported.");
            Directory.CreateDirectory(root);
            EnsureLocal(root);
            using var stream = new FileStream(marker, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            stream.Write(Guid.NewGuid().ToByteArray());
            stream.Flush(true);
        }
        if (!File.Exists(marker) || (File.GetAttributes(marker) & FileAttributes.ReparsePoint) != 0 || new FileInfo(marker).Length != 16)
            throw new IOException("Missing sound directory ownership.");
        return new CloudRoot(root, game, new Guid(File.ReadAllBytes(marker)));
    }

    /// <summary>Registers the owned root if needed and verifies one hydrated placeholder.</summary>
    public void PrepareOwnedSound(CloudSound sound)
    {
        var api = new WindowsCloudApi();
        if (api.Inspect(this) == RootState.Missing) api.Register(this);
        _ = api.Prepare(this, sound);
    }

    internal static void EnsureLocal(string path)
    {
        for (var dir = new DirectoryInfo(path); dir != null; dir = dir.Parent)
        {
            if (dir.LinkTarget != null) throw new IOException("Linked directories are unsupported.");
        }
    }

    internal void Verify()
    {
        EnsureLocal(DirectoryPath);
        var marker = Path.Combine(DirectoryPath, ".filterlight-owner");
        if ((File.GetAttributes(marker) & FileAttributes.ReparsePoint) != 0 || new FileInfo(marker).Length != 16 ||
            new Guid(File.ReadAllBytes(marker)) != owner)
            throw new IOException("Sound directory ownership changed.");
    }
}

public readonly record struct CloudSound(string Name, string Id);
public readonly record struct CloudOpen(string FileId, ulong Generation, uint? ProcessId, string? ImagePath, string Path, DateTimeOffset ObservedAt);

internal interface ICloudApi
{
    RootState Inspect(CloudRoot root);
    void Register(CloudRoot root);
    long Prepare(CloudRoot root, CloudSound sound);
    IDisposable Connect(CloudRoot root, Action<long, uint?, string?, string> receive, Action failure);
}

internal sealed unsafe class WindowsCloudApi : ICloudApi
{
    internal static void Check(int hr)
    {
        if (hr < 0) throw new IOException("Cloud Files operation failed.", hr);
    }
    internal static RootState Query(string path, ReadOnlySpan<byte> expected)
    {
        RootInfo info = default;
        var hr = CfGetSyncRootInfoByPath(path, 1, &info, (uint)sizeof(RootInfo), out var returned);
        if (hr is unchecked((int)0x80070186) or unchecked((int)0x80070195) or unchecked((int)0x80070178)) return RootState.Missing;
        Check(hr);
        if (expected.IsEmpty || info.Length != expected.Length || returned < 1056 + info.Length) return RootState.Foreign;
        return new ReadOnlySpan<byte>(info.Identity, expected.Length).SequenceEqual(expected) ? RootState.Owned : RootState.Foreign;
    }

    public RootState Inspect(CloudRoot root)
    {
        root.Verify();
        if (Query(Path.GetDirectoryName(root.DirectoryPath)!, []) != RootState.Missing) return RootState.Foreign;
        return Query(root.DirectoryPath, root.Identity);
    }
    public void Register(CloudRoot root)
    {
        root.Verify();
        fixed (char* name = "FilterLight", version = "1.0")
        fixed (byte* identity = root.Identity)
        {
            Registration reg = new()
            {
                Size = (uint)sizeof(Registration),
                Name = name,
                Version = version,
                Identity = identity,
                Length = (uint)root.Identity.Length,
                Provider = new Guid("10152777-beb9-4384-8dae-1e4d7e0f0191")
            };
            // ALWAYS_FULL for both hydration and population. No update or dehydration flags.
            Policies policies = new() { Size = (uint)sizeof(Policies), Hydration = 3, Population = 3 };
            Check(CfRegisterSyncRoot(root.DirectoryPath, &reg, &policies, 0));
        }
    }
    public long Prepare(CloudRoot root, CloudSound sound)
    {
        if (Inspect(root) != RootState.Owned) throw new IOException("Root registration changed.");
        if (string.IsNullOrEmpty(sound.Name) || sound.Name != Path.GetFileName(sound.Name) || sound.Name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 ||
            !sound.Name.EndsWith(".wav", StringComparison.OrdinalIgnoreCase) || string.IsNullOrWhiteSpace(sound.Id)) throw new ArgumentException("Invalid sound name.", nameof(sound));
        var path = Path.Combine(root.DirectoryPath, sound.Name);
        var file = new FileInfo(path);
        if (file.LinkTarget != null || file.Length == 0 || (file.Attributes & FileAttributes.Offline) != 0) throw new IOException("Sound must be fully local.");
        var identity = Encoding.UTF8.GetBytes(sound.Id);
        if (identity.Length > 4096) throw new ArgumentException("File identity too large.", nameof(sound));
        using var handle = File.OpenHandle(path, FileMode.Open, FileAccess.ReadWrite, FileShare.ReadWrite);
        Placeholder info = default;
        var hr = CfGetPlaceholderInfo(handle, 1, &info, (uint)sizeof(Placeholder), out var returned);
        if (hr == unchecked((int)0x80070178))
        {
            fixed (byte* id = identity)
            {
                Check(CfConvertToPlaceholder(handle, id, (uint)identity.Length, 1, 0, 0));
            }
            hr = CfGetPlaceholderInfo(handle, 1, &info, (uint)sizeof(Placeholder), out returned);
        }
        Check(hr);
        if (info.Length != identity.Length || returned < 60 + info.Length ||
            !new ReadOnlySpan<byte>(info.Identity, identity.Length).SequenceEqual(identity)) throw new IOException("Unexpected placeholder identity.");
        return info.FileId;
    }

    public IDisposable Connect(CloudRoot root, Action<long, uint?, string?, string> receive, Action failure) =>
        new RootConnection(root, receive, failure);
}
