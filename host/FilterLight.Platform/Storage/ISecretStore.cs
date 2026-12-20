using System;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Storage;

public interface ISecretStore
{
    /// <summary>Creates a new version. Keep the input buffer stable until the task finishes.</summary>
    Task<SecretRef> SetAsync(SecretId id, ReadOnlyMemory<byte> value, CancellationToken ct);

    Task<SecretLease> GetAsync(SecretRef reference, CancellationToken ct);

    Task DeleteAsync(SecretRef reference, CancellationToken ct);
}

/// <summary>A logical key supplied by the host.</summary>
public sealed class SecretId
{
    private SecretId(string value) => Value = value;

    internal string Value { get; }

    public static SecretId Parse(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        if (value.Length > SecretRef.MaximumLength - SecretRef.Prefix.Length - 33 || !SecretRef.IsValidPath(value))
        {
            throw new ArgumentException("Invalid logical secret identifier.", nameof(value));
        }

        return new SecretId(value);
    }
}

/// <summary>A case-sensitive reference that can be copied into an ordinary configuration DTO.</summary>
public sealed class SecretRef
{
    internal const string Prefix = "secret://";
    internal const int MaximumLength = 512;

    private SecretRef(string value) => Value = value;

    public string Value { get; }

    public static SecretRef Parse(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        if (value.Length > MaximumLength || !value.StartsWith(Prefix, StringComparison.Ordinal)
            || !value.AsSpan(Prefix.Length).Contains('/') || !IsValidPath(value.AsSpan(Prefix.Length)))
        {
            throw new ArgumentException("Invalid secret reference.", nameof(value));
        }

        return new SecretRef(value);
    }

    public override string ToString() => "SecretRef([redacted])";

    internal static SecretRef NewVersion(SecretId id) => new($"{Prefix}{id.Value}/{Guid.NewGuid():N}");

    internal static bool IsValidPath(ReadOnlySpan<char> path)
    {
        // Matches the ASCII segments in schemas/config/secret-ref.schema.json.
        var needsSegment = true;
        foreach (var character in path)
        {
            if (needsSegment)
            {
                if (!char.IsAsciiLetterOrDigit(character))
                {
                    return false;
                }

                needsSegment = false;
            }
            else if (character == '/')
            {
                needsSegment = true;
            }
            else if (!char.IsAsciiLetterOrDigit(character) && character != '_' && character != '-')
            {
                return false;
            }
        }

        return !needsSegment;
    }
}

/// <summary>Worker-owned plaintext. Release it promptly once the integration has consumed it.</summary>
public sealed class SecretLease : IDisposable
{
    private byte[]? bytes;

    internal SecretLease(byte[] bytes) => this.bytes = bytes;

    public ReadOnlySpan<byte> AsSpan() =>
        bytes ?? throw new ObjectDisposedException(nameof(SecretLease));

    public void Dispose()
    {
        var owned = Interlocked.Exchange(ref bytes, null);
        if (owned is not null)
        {
            CryptographicOperations.ZeroMemory(owned);
        }
    }
}

public sealed class SecretStoreException : Exception
{
    internal SecretStoreException(StorageFailure reason)
        : base("The requested FilterLight secret operation failed.")
    {
        Fault = StorageFault.Secret(reason);
    }

    public StorageFault Fault { get; }
}
