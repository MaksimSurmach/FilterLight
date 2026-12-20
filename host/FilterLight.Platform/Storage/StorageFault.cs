using System;
using System.IO;

namespace FilterLight.Platform.Storage;

public enum StorageFailure
{
    AccessDenied,
    DiskFull,
    Indeterminate,
    ReadOnly,
    Busy,
    TooLarge,
    PriorDocumentChanged,
    Io,
    SecretUnavailable,
}

/// <summary>Safe to forward to the core. Contains no path, payload, or exception text.</summary>
public readonly record struct StorageFault(string Code, StorageFailure Failure)
{
    internal static StorageFault Read(StorageFailure failure) => new("storage.read_failed", failure);

    internal static StorageFault Write(StorageFailure failure) => failure switch
    {
        StorageFailure.DiskFull => new("storage.disk_full", failure),
        StorageFailure.Indeterminate => new("storage.commit_unknown", failure),
        _ => new("storage.write_failed", failure),
    };

    internal static StorageFault Secret(StorageFailure failure) => new("storage.secret_unavailable", failure);

    internal static bool IsFileFailure(Exception error) => error is IOException or UnauthorizedAccessException;

    internal static StorageFailure Classify(Exception error) => error.HResult switch
    {
        unchecked((int)0x80070005) => StorageFailure.AccessDenied, // ERROR_ACCESS_DENIED
        unchecked((int)0x80070027) or unchecked((int)0x80070070) => StorageFailure.DiskFull,
        _ when error is UnauthorizedAccessException => StorageFailure.AccessDenied,
        _ => StorageFailure.Io,
    };
}
