using System;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32.SafeHandles;

namespace FilterLight.Platform.Processes;

internal static partial class WindowsProcessQuery
{
    private const uint QueryLimitedInformation = 0x1000;
    private const uint Synchronize = 0x00100000;
    private const uint WaitSignaled = 0;
    private const uint WaitTimeout = 0x102;
    private const int AccessDenied = 5;
    private const int InvalidParameter = 87;
    private const int InsufficientBuffer = 122;
    private const int NotFound = 1168;
    private const int MaximumImageCharacters = 32_768;

    internal static ProcessFact? Lookup(uint pid, CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        using var process = OpenProcess(QueryLimitedInformation | Synchronize, false, pid);
        if (process.IsInvalid)
        {
            var error = Marshal.GetLastPInvokeError();
            if (error is InvalidParameter or NotFound)
            {
                return null;
            }

            throw Fault(error);
        }

        if (!IsRunning(process))
        {
            return null;
        }

        if (!GetProcessTimes(process, out var created, out _, out _, out _))
        {
            var error = Marshal.GetLastPInvokeError();
            return !IsRunning(process) ? null : throw Fault(error);
        }

        cancellationToken.ThrowIfCancellationRequested();
        var image = QueryImage(process, cancellationToken);
        if (image is null || !IsRunning(process))
        {
            return null;
        }

        cancellationToken.ThrowIfCancellationRequested();

        try
        {
            var fileTime = ((long)created.High << 32) | created.Low;
            return new ProcessFact(pid, DateTimeOffset.FromFileTime(fileTime).ToUniversalTime(), image);
        }
        catch (ArgumentOutOfRangeException)
        {
            throw new ProcessFactsException(ProcessFactsFault.Unavailable);
        }
    }

    private static string? QueryImage(SafeProcessHandle process, CancellationToken cancellationToken)
    {
        for (var capacity = 512; capacity <= MaximumImageCharacters; capacity *= 2)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var buffer = new char[capacity];
            var length = (uint)capacity;
            int error;

            // The pointer addresses a fixed buffer owned by this process. Windows
            // writes only the image path. The handle never grants memory access.
            unsafe
            {
                fixed (char* output = buffer)
                {
                    if (QueryFullProcessImageName(process, 0, output, ref length))
                    {
                        return length > 0 && length < buffer.Length
                            ? new string(buffer, 0, (int)length)
                            : throw new ProcessFactsException(ProcessFactsFault.Unavailable);
                    }
                    error = Marshal.GetLastPInvokeError();
                }
            }

            if (error != InsufficientBuffer)
            {
                return !IsRunning(process) ? null : throw Fault(error);
            }
        }

        throw new ProcessFactsException(ProcessFactsFault.Unavailable);
    }

    private static bool IsRunning(SafeProcessHandle process) =>
        WaitForSingleObject(process, 0) switch
        {
            WaitTimeout => true,
            WaitSignaled => false,
            _ => throw Fault(Marshal.GetLastPInvokeError()),
        };

    private static ProcessFactsException Fault(int error) =>
        new(error == AccessDenied ? ProcessFactsFault.AccessDenied : ProcessFactsFault.Unavailable);

    [StructLayout(LayoutKind.Sequential)]
    private struct FileTime
    {
        public uint Low;
        public uint High;
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial SafeProcessHandle OpenProcess(
        uint access, [MarshalAs(UnmanagedType.Bool)] bool inheritHandle, uint processId);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial uint WaitForSingleObject(SafeProcessHandle handle, uint milliseconds);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetProcessTimes(
        SafeProcessHandle process, out FileTime creation, out FileTime exit,
        out FileTime kernel, out FileTime user);

    [LibraryImport("kernel32.dll", EntryPoint = "QueryFullProcessImageNameW", SetLastError = true)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool QueryFullProcessImageName(
        SafeProcessHandle process, uint flags, char* image, ref uint size);
}
