using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;

namespace FilterLight.Platform.Detectors.CloudFiles;

internal static partial class CloudImagePaths
{
    internal static (string Drive, string Device)[] ReadMappings()
    {
        string[] drives;
        try { drives = Environment.GetLogicalDrives(); }
        catch (IOException) { return []; }
        var mappings = new List<(string, string)>();
        foreach (var root in drives)
        {
            if (root is not [var letter, ':', '\\'] || !char.IsAsciiLetter(letter)) continue;
            var drive = root[..2];
            if (QueryMapping(drive) is { } device) mappings.Add((drive, device));
        }
        return [.. mappings];
    }

    internal static string Project(string path, ReadOnlySpan<(string Drive, string Device)> mappings)
    {
        string? drive = null;
        int length = 0;
        foreach (var (candidate, device) in mappings)
        {
            if (device.Length < length || path.Length <= device.Length || path[device.Length] != '\\' ||
                !path.StartsWith(device, StringComparison.OrdinalIgnoreCase)) continue;
            drive = device.Length == length ? null : candidate;
            length = device.Length;
        }
        // Preserve untranslatable evidence. The core will reject a non-DOS path
        // instead of treating the callback as if no conflicting image was reported.
        return drive is null ? path : string.Concat(drive, path.AsSpan(length));
    }

    private static unsafe string? QueryMapping(string drive)
    {
        // QueryDosDevice returns the active mapping first, then any older mappings.
        for (int capacity = 256; capacity <= 32_768; capacity *= 2)
        {
            var buffer = new char[capacity];
            int count;
            // SAFETY: the OS writes only within this pinned buffer during the synchronous call.
            fixed (char* output = buffer) count = QueryDosDevice(drive, output, capacity);
            if (count > 0)
            {
                var end = Array.IndexOf(buffer, '\0', 0, count);
                if (end > 0 && buffer.AsSpan(0, end).StartsWith(@"\Device\", StringComparison.OrdinalIgnoreCase))
                    return new string(buffer, 0, end).TrimEnd('\\');
                return null;
            }
            if (Marshal.GetLastPInvokeError() != 122) return null;
        }
        return null;
    }

    [LibraryImport("kernel32.dll", EntryPoint = "QueryDosDeviceW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static unsafe partial int QueryDosDevice(string device, char* buffer, int capacity);
}
