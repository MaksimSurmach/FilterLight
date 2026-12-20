using System;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Storage;

/// <summary>One instance per host. Wait for all I/O before disposing it.</summary>
public sealed class WindowsSecretStore : ISecretStore, IDisposable
{
    internal const int MaximumSecretBytes = 64 * 1024;
    private const int MaximumBlobBytes = 128 * 1024;

    private readonly string? directory;
    private readonly StorageFiles files = new();
    private readonly StorageWorker worker = new();

    public WindowsSecretStore()
        : this(StorageFiles.KnownDirectory(Environment.SpecialFolder.LocalApplicationData, "secrets"))
    {
    }

    public static WindowsSecretStore ForProfile(string profile) => new(Path.Combine(profile, "secrets"));

    internal WindowsSecretStore(string? directory) => this.directory = directory;

    public Task<SecretRef> SetAsync(SecretId id, ReadOnlyMemory<byte> value, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(id);
        return worker.RunAsync(
            () => Set(id, value, ct),
            () => throw new SecretStoreException(StorageFailure.Busy),
            ct);
    }

    public Task<SecretLease> GetAsync(SecretRef reference, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(reference);
        return worker.RunAsync(
            () => Get(reference, ct),
            () => throw new SecretStoreException(StorageFailure.Busy),
            ct);
    }

    public Task DeleteAsync(SecretRef reference, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(reference);
        return worker.RunAsync(
            () =>
            {
                Delete(reference, ct);
                return true;
            },
            () => throw new SecretStoreException(StorageFailure.Busy),
            ct);
    }

    public void Dispose() => worker.Dispose();

    private SecretRef Set(SecretId id, ReadOnlyMemory<byte> value, CancellationToken ct)
    {
        if (value.Length > MaximumSecretBytes)
        {
            throw new SecretStoreException(StorageFailure.TooLarge);
        }

        ct.ThrowIfCancellationRequested();
        var reference = SecretRef.NewVersion(id);
        try
        {
            var binding = BindingFor(reference);
            var blob = ProtectedData.Protect(value.Span, DataProtectionScope.CurrentUser, binding);
            var result = files.Write(PathFor(binding), blob, FilePublication.Create, ct);
            if (result is { } failure)
            {
                throw new SecretStoreException(failure);
            }

            return reference;
        }
        catch (Exception error) when (IsSecretStorageFailure(error))
        {
            throw new SecretStoreException(SecretFailure(error));
        }
    }

    private SecretLease Get(SecretRef reference, CancellationToken ct)
    {
        try
        {
            var binding = BindingFor(reference);
            var blob = files.Read(PathFor(binding), MaximumBlobBytes, ct);
            if (blob is null)
            {
                throw new SecretStoreException(StorageFailure.SecretUnavailable);
            }

            var plaintext = ProtectedData.Unprotect(blob.AsSpan(), DataProtectionScope.CurrentUser, binding);
            if (plaintext.Length > MaximumSecretBytes || ct.IsCancellationRequested)
            {
                CryptographicOperations.ZeroMemory(plaintext);
                ct.ThrowIfCancellationRequested();
                throw new SecretStoreException(StorageFailure.TooLarge);
            }

            return new SecretLease(plaintext);
        }
        catch (Exception error) when (IsSecretStorageFailure(error))
        {
            throw new SecretStoreException(SecretFailure(error));
        }
    }

    private void Delete(SecretRef reference, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        try
        {
            File.Delete(PathFor(BindingFor(reference)));
        }
        catch (DirectoryNotFoundException)
        {
            // Deleting an already absent version succeeds, including before the first Set.
        }
        catch (Exception error) when (IsSecretStorageFailure(error))
        {
            throw new SecretStoreException(SecretFailure(error));
        }
    }

    // Hashing keeps filenames short and case-sensitive on Windows. The same bytes bind a
    // protected blob to its reference so exchanging two files cannot substitute a credential.
    private static byte[] BindingFor(SecretRef reference) => SHA256.HashData(Encoding.ASCII.GetBytes(reference.Value));

    private string PathFor(byte[] binding) =>
        Path.Combine(StorageFiles.RequireDirectory(directory), Convert.ToHexString(binding) + ".dpapi");

    private static bool IsSecretStorageFailure(Exception error) =>
        StorageFault.IsFileFailure(error) || error is CryptographicException;

    private static StorageFailure SecretFailure(Exception error) => error switch
    {
        CryptographicException => StorageFailure.SecretUnavailable,
        StorageFileTooLargeException => StorageFailure.TooLarge,
        _ => StorageFault.Classify(error),
    };
}
