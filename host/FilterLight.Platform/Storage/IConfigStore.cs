using System;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Storage;

public interface IConfigStore
{
    Task<ReadResult> ReadAsync(ConfigSlot slot, CancellationToken ct);

    Task<WriteResult> WriteAsync(CommitRequest request, CancellationToken ct);
}

public enum ConfigSlot
{
    Primary,
    LastGood,
    MigrationBackup,
}

public enum ConfigBackup
{
    PreserveExisting,
    SaveLastGood,
    SaveMigrationBackup,
}

/// <summary>
/// A native request from the core. The core owns validation and the commit ID within Document.
/// Use null for ExpectedPrimary only when the primary slot is missing. To publish a backup,
/// the core must have validated the expected bytes for the corresponding schema.
/// Keep input buffers stable until WriteAsync finishes.
/// </summary>
public sealed class CommitRequest(
    ReadOnlyMemory<byte> document, ReadOnlyMemory<byte>? expectedPrimary, ConfigBackup backup)
{
    public ReadOnlyMemory<byte> Document { get; } = document;

    public ReadOnlyMemory<byte>? ExpectedPrimary { get; } = expectedPrimary;

    public ConfigBackup Backup { get; } = backup;
}

public enum ReadStatus
{
    Found,
    Missing,
    ReadOnly,
    Failed,
}

public sealed class ReadResult
{
    internal ReadResult(ReadStatus status, ReadOnlyMemory<byte> document, StorageFault? fault)
    {
        Status = status;
        Document = document;
        Fault = fault;
    }

    public ReadStatus Status { get; }

    public ReadOnlyMemory<byte> Document { get; }

    public StorageFault? Fault { get; }
}

public enum WriteStatus
{
    Committed,
    Rejected,
    Indeterminate,
}

public sealed class WriteResult
{
    internal WriteResult(WriteStatus status, StorageFault? fault)
    {
        Status = status;
        Fault = fault;
    }

    public WriteStatus Status { get; }

    public StorageFault? Fault { get; }
}
