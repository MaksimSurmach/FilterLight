using System;
using System.IO;
using System.Text;
using FilterLight.Platform.Audio;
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
        LocalFiles.Validate(root);
        var marker = Path.Combine(root, ".filterlight-owner");
        var fresh = !Directory.Exists(root);
        if (fresh)
        {
            var parent = Directory.CreateDirectory(Path.Combine(sounds, game));
            EnsureLocal(parent.FullName);
            if (SyncRootQuery.QueryDirectory(parent.FullName) != RootState.Missing) throw new IOException("Nested sync roots are unsupported.");
            Directory.CreateDirectory(root);
            EnsureLocal(root);
            using var stream = new FileStream(marker, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            stream.Write(Guid.NewGuid().ToByteArray());
            stream.Flush(true);
        }
        return OpenExisting(root);
    }

    internal static CloudRoot OpenExisting(string root)
    {
        LocalFiles.Validate(root);
        var game = Path.GetFileName(Path.GetDirectoryName(root));
        if (game is not ("poe1" or "poe2") || Path.GetFileName(root) != "cloudfiles")
            throw new IOException("Expected a FilterLight Cloud Files directory.");
        return new CloudRoot(root, game, ReadOwner(root));
    }

    /// <summary>Registers the owned root if needed and verifies one hydrated placeholder.</summary>
    public void PrepareOwnedSound(CloudSound sound) => PrepareOwnedSound(new WindowsCloudApi(), sound);

    internal long PrepareOwnedSound(ICloudApi api, CloudSound sound)
    {
        if (EnsureRegistered(api) != RootState.Owned) throw new IOException("Root registration changed.");
        return api.PrepareVerified(this, sound);
    }

    internal RootState EnsureRegistered(ICloudApi api)
    {
        // Inspect starts an isolated apphost. Only registration changes the
        // state between this query and preparation of the first sound.
        var state = api.Inspect(this);
        if (state != RootState.Missing) return state;
        api.Register(this);
        return api.Inspect(this);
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
        if (ReadOwner(DirectoryPath) != owner)
            throw new IOException("Sound directory ownership changed.");
    }

    private static Guid ReadOwner(string directory)
    {
        var marker = Path.Combine(directory, ".filterlight-owner");
        if (!File.Exists(marker) || (File.GetAttributes(marker) & FileAttributes.ReparsePoint) != 0)
            throw new IOException("Invalid sound directory ownership marker.");
        using var file = LocalFiles.Read(marker);
        Span<byte> identity = stackalloc byte[16];
        if (file.Length != identity.Length) throw new IOException("Invalid sound directory ownership marker.");
        file.ReadExactly(identity);
        if (file.ReadByte() != -1) throw new IOException("Invalid sound directory ownership marker.");
        return new Guid(identity);
    }
}

public readonly record struct CloudSound(string Name, string Id);
public readonly record struct CloudOpen(string FileId, ulong Generation, uint? ProcessId, string? ImagePath, string Path, DateTimeOffset ObservedAt);

internal interface ICloudApi
{
    RootState Inspect(CloudRoot root);
    void Register(CloudRoot root);
    long PrepareVerified(CloudRoot root, CloudSound sound);
    IDisposable Connect(CloudRoot root, Action<CloudNotification> receive, Action failure);
}

internal readonly record struct CloudNotification(long FileId, uint? ProcessId, string? ImagePath, string Path, DateTimeOffset ObservedAt)
{
    internal static bool IsInternal(uint? pid, uint? peer = null) =>
        pid.HasValue && (pid == Environment.ProcessId || pid == peer);
}

internal sealed unsafe class WindowsCloudApi : ICloudApi
{
    internal static void Check(int hr)
    {
        if (hr < 0) throw new IOException("Cloud Files operation failed.", hr);
    }
    public RootState Inspect(CloudRoot root)
    {
        root.Verify();
        return SyncRootQuery.InspectOwnedRoot(root.DirectoryPath, root.Identity);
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
    long ICloudApi.PrepareVerified(CloudRoot root, CloudSound sound)
    {
        root.Verify();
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

    public IDisposable Connect(CloudRoot root, Action<CloudNotification> receive, Action failure) =>
        CloudProviderProcess.Connect(root, receive, failure);
}
