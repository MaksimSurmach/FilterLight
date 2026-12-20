using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Storage;

/// <summary>One instance per host. Wait for all I/O before disposing it.</summary>
public sealed class WindowsConfigStore : IConfigStore, IDisposable
{
    internal const int MaximumDocumentBytes = 4 * 1024 * 1024;
    private const string PrimaryFile = "config.json";
    private const string LastGoodFile = "config.last-good.json";
    private const string MigrationBackupFile = "config.json.bak";

    private readonly string? directory;
    private readonly StorageFiles files;
    private readonly StorageWorker worker = new();
    private bool readOnly;
    private bool awaitingPrimaryRead;

    public WindowsConfigStore()
        : this(StorageFiles.KnownDirectory(Environment.SpecialFolder.ApplicationData, string.Empty), new StorageFiles())
    {
    }

    public static WindowsConfigStore ForProfile(string profile) => new(profile, new StorageFiles());

    internal WindowsConfigStore(string? directory, StorageFiles files)
    {
        this.directory = directory;
        this.files = files;
    }

    public Task<ReadResult> ReadAsync(ConfigSlot slot, CancellationToken ct)
    {
        var name = slot switch
        {
            ConfigSlot.Primary => PrimaryFile,
            ConfigSlot.LastGood => LastGoodFile,
            ConfigSlot.MigrationBackup => MigrationBackupFile,
            _ => throw new ArgumentOutOfRangeException(nameof(slot)),
        };
        return worker.RunAsync(
            () => Read(slot, name, ct),
            () => new ReadResult(ReadStatus.Failed, default, StorageFault.Read(StorageFailure.Busy)),
            ct);
    }

    public Task<WriteResult> WriteAsync(CommitRequest request, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(request);
        return worker.RunAsync(() => Write(request, ct), () => Reject(StorageFault.Write(StorageFailure.Busy)), ct);
    }

    public void Dispose() => worker.Dispose();

    private ReadResult Read(ConfigSlot slot, string name, CancellationToken ct)
    {
        try
        {
            var bytes = files.Read(PathFor(name), MaximumDocumentBytes, ct);
            if (slot == ConfigSlot.Primary)
            {
                awaitingPrimaryRead = false;
            }

            return bytes is null
                ? new ReadResult(ReadStatus.Missing, default, null)
                : new ReadResult(ReadStatus.Found, bytes, null);
        }
        catch (Exception error) when (StorageFault.IsFileFailure(error))
        {
            if (slot == ConfigSlot.Primary)
            {
                readOnly = true;
            }

            return new ReadResult(
                slot == ConfigSlot.Primary ? ReadStatus.ReadOnly : ReadStatus.Failed, default, ReadFault(error));
        }
    }

    private WriteResult Write(CommitRequest request, CancellationToken ct)
    {
        if (readOnly)
        {
            return Reject(StorageFault.Write(StorageFailure.ReadOnly));
        }

        if (awaitingPrimaryRead)
        {
            return Indeterminate();
        }

        if (request.Document.Length > MaximumDocumentBytes || request.ExpectedPrimary?.Length > MaximumDocumentBytes)
        {
            return Reject(StorageFault.Write(StorageFailure.TooLarge));
        }

        var backupName = request.Backup switch
        {
            ConfigBackup.PreserveExisting => null,
            ConfigBackup.SaveLastGood => LastGoodFile,
            ConfigBackup.SaveMigrationBackup => MigrationBackupFile,
            _ => throw new ArgumentOutOfRangeException(nameof(request)),
        };

        string primaryPath;
        byte[]? current;
        try
        {
            primaryPath = PathFor(PrimaryFile);
            current = files.Read(primaryPath, MaximumDocumentBytes, ct);
        }
        catch (Exception error) when (StorageFault.IsFileFailure(error))
        {
            readOnly = true;
            return Reject(ReadFault(error));
        }

        if (!Matches(current, request.ExpectedPrimary) || (backupName is not null && current is null))
        {
            return Reject(StorageFault.Write(StorageFailure.PriorDocumentChanged));
        }

        if (backupName is not null)
        {
            var backupPath = PathFor(backupName);
            // The main file still contains the validated bytes if preparing its backup fails.
            var failure = files.Write(backupPath, current, FilePublication.ReplaceOrCreate, ct);
            if (failure is { } backupFailure)
            {
                return Reject(StorageFault.Write(backupFailure == StorageFailure.Indeterminate
                    ? StorageFailure.Io
                    : backupFailure));
            }
        }

        var publication = current is null ? FilePublication.Create : FilePublication.Replace;
        var result = files.Write(primaryPath, request.Document.Span, publication, ct);
        return result switch
        {
            null => new WriteResult(WriteStatus.Committed, null),
            StorageFailure.Indeterminate => Indeterminate(),
            _ => Reject(StorageFault.Write(result.Value)),
        };
    }

    private WriteResult Indeterminate()
    {
        awaitingPrimaryRead = true;
        return new WriteResult(WriteStatus.Indeterminate, StorageFault.Write(StorageFailure.Indeterminate));
    }

    private string PathFor(string name) => Path.Combine(StorageFiles.RequireDirectory(directory), name);

    private static bool Matches(byte[]? current, ReadOnlyMemory<byte>? expected) =>
        current is null ? expected is null : expected is { } bytes && current.AsSpan().SequenceEqual(bytes.Span);

    private static WriteResult Reject(StorageFault fault) => new(WriteStatus.Rejected, fault);

    private static StorageFault ReadFault(Exception error) => StorageFault.Read(
        error is StorageFileTooLargeException ? StorageFailure.TooLarge : StorageFault.Classify(error));
}
