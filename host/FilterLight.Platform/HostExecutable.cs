using System;
using System.IO;
using System.Reflection;

namespace FilterLight.Platform;

internal static class HostExecutable
{
    // A self-extracting bundle stores its UI in BaseDirectory. Its apphost stays at
    // ProcessPath, including any version suffix or filename chosen by the user.
    internal static string PathName => Resolve(Assembly.GetEntryAssembly()?.GetName().Name,
        Environment.ProcessPath, AppContext.BaseDirectory);

    internal static string Resolve(string? entry, string? process, string contentDirectory)
    {
        if (entry == "FilterLight" && process is not null &&
            !Path.GetFileName(process).Equals("dotnet.exe", StringComparison.OrdinalIgnoreCase))
            return process;
        // Test harnesses and framework-dependent launches use the adjacent apphost.
        return Path.Combine(contentDirectory, "FilterLight.exe");
    }
}
