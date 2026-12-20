using System;
using System.IO;
using System.Threading;

namespace FilterLight.Platform.Storage;

internal class StorageFiles
{
    internal static string? KnownDirectory(Environment.SpecialFolder folder, string child)
    {
        var path = Environment.GetFolderPath(folder, Environment.SpecialFolderOption.DoNotVerify);
        return path.Length == 0 ? null : Path.Combine(path, "FilterLight", child);
    }

    internal static string RequireDirectory(string? directory) =>
        directory ?? throw new UnauthorizedAccessException("The Windows user data directory is unavailable.");

    internal virtual byte[]? Read(string path, int maximumLength, CancellationToken ct)
    {
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
            var length = stream.Length;
            if (length > maximumLength)
            {
                throw new StorageFileTooLargeException();
            }

            var bytes = new byte[(int)length];
            stream.ReadExactly(bytes);
            ct.ThrowIfCancellationRequested();
            return bytes;
        }
        catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException)
        {
            return null;
        }
    }

    internal StorageFailure? Write(
        string path, ReadOnlySpan<byte> bytes, FilePublication publication, CancellationToken ct)
    {
        var directory = Path.GetDirectoryName(path)!;
        var temporary = Path.Combine(directory, $".filterlight-{Guid.NewGuid():N}.tmp");
        var ownsTemporary = false;
        try
        {
            ct.ThrowIfCancellationRequested();
            Directory.CreateDirectory(directory);
            using (var stream = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                ownsTemporary = true;
                WriteAndFlush(stream, bytes);
            }

            var replace = publication switch
            {
                FilePublication.Replace => true,
                FilePublication.ReplaceOrCreate => DestinationExists(path),
                _ => false,
            };
            // Cancellation applies until publication begins. Report publication's actual outcome
            // even if the caller cancelled while a Windows rename was already in flight.
            ct.ThrowIfCancellationRequested();
            try
            {
                Publish(temporary, path, replace);
                return null;
            }
            catch (Exception error) when (StorageFault.IsFileFailure(error))
            {
                var failure = StorageFault.Classify(error);
                return failure == StorageFailure.Io ? StorageFailure.Indeterminate : failure;
            }
        }
        catch (Exception error) when (StorageFault.IsFileFailure(error))
        {
            return StorageFault.Classify(error);
        }
        finally
        {
            if (ownsTemporary)
            {
                TryRemoveTemporary(temporary);
            }
        }
    }

    internal virtual void WriteAndFlush(FileStream stream, ReadOnlySpan<byte> bytes)
    {
        stream.Write(bytes);
        stream.Flush(flushToDisk: true);
    }

    internal virtual void Publish(string temporary, string destination, bool replace)
    {
        if (replace)
        {
            File.Replace(temporary, destination, destinationBackupFileName: null);
        }
        else
        {
            File.Move(temporary, destination);
        }
    }

    private static bool DestinationExists(string path)
    {
        try
        {
            _ = File.GetAttributes(path);
            return true;
        }
        catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException)
        {
            return false;
        }
    }

    private static void TryRemoveTemporary(string temporary)
    {
        try
        {
            File.Delete(temporary);
        }
        catch (Exception error) when (StorageFault.IsFileFailure(error))
        {
            // An orphaned temporary file belongs to this user and is never read as a storage slot.
            // Cleanup cannot override the original commit outcome.
        }
    }
}

internal enum FilePublication
{
    Create,
    Replace,
    ReplaceOrCreate,
}

internal sealed class StorageFileTooLargeException : IOException;
