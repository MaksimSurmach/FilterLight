using System;
using System.IO;

namespace FilterLight.Tests.Storage;

internal sealed class StorageTestDirectory : IDisposable
{
    internal string Path { get; } = Directory.CreateTempSubdirectory("FilterLight-Storage-").FullName;

    public void Dispose()
    {
        foreach (var file in Directory.EnumerateFiles(Path))
        {
            File.Delete(file);
        }

        Directory.Delete(Path);
    }
}
