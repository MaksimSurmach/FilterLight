using System;
using System.IO;

namespace FilterLight.Host.Probe;

internal static class Reader
{
    internal static int Open(string path)
    {
        try
        {
            if (!Path.IsPathFullyQualified(path) || path[1] != ':' || !char.IsAsciiLetter(path[0]) ||
                Path.GetFullPath(path) != path || Path.GetFileName(path) != "_probe.wav" ||
                new FileInfo(path).LinkTarget != null) return 2;
            var parent = Directory.GetParent(path);
            if (parent == null || parent.Name is not ("plain" or "cloudfiles")) return 2;
            for (var dir = parent; dir != null; dir = dir.Parent)
                if (dir.LinkTarget != null) return 2;
            var marker = new FileInfo(Path.Combine(parent.FullName, ".filterlight-owner"));
            if (marker.LinkTarget != null || marker.Length != 16) return 2;
            using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            var buffer = new byte[65536];
            return file.ReadAtLeast(buffer, buffer.Length, throwOnEndOfStream: false) == 0 ? 1 : 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return 1;
        }
    }
}
