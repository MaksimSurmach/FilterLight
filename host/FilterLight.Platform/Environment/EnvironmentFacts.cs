using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Detectors.CloudFiles;
using FilterLight.Platform.Filters;
using Microsoft.Win32;

namespace FilterLight.Platform.Probes;

public sealed record GamePaths(string Sounds, string MyGames);
public enum CloudLocation { Unknown, Outside, Inside, UnsupportedVolume }
public sealed record EnvironmentFacts(bool WindowsSupported, bool CloudLibrary, bool DriverRunning,
    bool DriverDisabled, bool Ntfs, bool OutsideSyncRoots, bool SoundAccess, bool GameAccess)
{
    public CloudLocation Location { get; init; }
}

public sealed record OwnedSound(string Sounds, string Game);

public interface IEnvironmentProbe
{
    Task<EnvironmentFacts> InspectAsync(GamePaths paths, CancellationToken ct);
    Task<ProbeResult> ProbeOpenAsync(DetectorKind kind, OwnedSound probe, CancellationToken ct);
    Task<IntegrityReport> CheckFilterAsync(IFilterPublisher publisher, GameId game, CancellationToken ct);
}

public sealed partial class EnvironmentProbe : IEnvironmentProbe
{
    public Task<IntegrityReport> CheckFilterAsync(IFilterPublisher publisher, GameId game, CancellationToken ct) =>
        publisher.CheckAsync(game, ct);

    public Task<EnvironmentFacts> InspectAsync(GamePaths paths, CancellationToken ct) =>
        Task.Run(() => Inspect(paths, ct), ct);

    private static EnvironmentFacts Inspect(GamePaths paths, CancellationToken ct)
    {
        bool dll = NativeLibrary.TryLoad("cldapi.dll", typeof(EnvironmentProbe).Assembly,
            DllImportSearchPath.System32, out var handle);
        if (dll) NativeLibrary.Free(handle);
        bool driverDisabled;
        try
        {
            driverDisabled = Registry.GetValue(@"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\CldFlt", "Start", null) is 4;
        }
        catch (Exception ex) when (ex is UnauthorizedAccessException or IOException or System.Security.SecurityException)
        {
            driverDisabled = false;
        }
        var location = dll ? TryCheck(() => SyncRootQuery.Location(paths.Sounds, ct)) : CloudLocation.Unknown;
        return new EnvironmentFacts(OperatingSystem.IsWindowsVersionAtLeast(10, 0, 16299), dll, Driver.Running(), driverDisabled,
            TryCheck(() => new DriveInfo(paths.Sounds).DriveFormat.Equals("NTFS", StringComparison.OrdinalIgnoreCase)),
            location == CloudLocation.Outside,
            CanWrite(paths.Sounds), CanWrite(paths.MyGames))
        { Location = location };
    }

    private static T TryCheck<T>(Func<T> check) where T : struct
    {
        try { return check(); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or DllNotFoundException or EntryPointNotFoundException)
        {
            return default;
        }
    }

    internal static bool OutsideRoots(string folder, Func<string, RootState> inspect)
    {
        for (var dir = new DirectoryInfo(folder); dir != null; dir = dir.Parent)
            if (dir.LinkTarget != null || (dir.Exists && inspect(dir.FullName) != RootState.Missing))
                return false;
        return true;
    }

    private static bool CanWrite(string folder) => TryCheck(() =>
    {
        if (!Path.IsPathFullyQualified(folder) || !Directory.Exists(folder)) return false;
        CloudRoot.EnsureLocal(folder);
        using var test = new FileStream(Path.Combine(folder, Path.GetRandomFileName()), FileMode.CreateNew,
            FileAccess.ReadWrite, FileShare.None, 4096, FileOptions.DeleteOnClose);
        test.WriteByte(42);
        test.Position = 0;
        return test.ReadByte() == 42;
    });

    // Minimal query-only Service Control Manager surface for the CldFlt driver.
    private static partial class Driver
    {
        [LibraryImport("advapi32.dll", EntryPoint = "OpenSCManagerW")]
        private static partial nint OpenManager(nint machine, nint database, uint access);
        [LibraryImport("advapi32.dll", EntryPoint = "OpenServiceW", StringMarshalling = StringMarshalling.Utf16)]
        private static partial nint OpenService(nint manager, string name, uint access);
        [LibraryImport("advapi32.dll", EntryPoint = "QueryServiceStatus")]
        private static partial int Query(nint service, out Status status);
        [LibraryImport("advapi32.dll", EntryPoint = "CloseServiceHandle")]
        private static partial int Close(nint handle);

        [StructLayout(LayoutKind.Sequential)]
        private struct Status { internal uint Type, State, Accepted, Error, Specific, Checkpoint, Wait; }

        internal static bool Running()
        {
            var manager = OpenManager(0, 0, 1);
            if (manager == 0) return false;
            try
            {
                var service = OpenService(manager, "CldFlt", 4);
                if (service == 0) return false;
                try { return Query(service, out var status) != 0 && status.State == 4; }
                finally { _ = Close(service); }
            }
            finally { _ = Close(manager); }
        }
    }
}
