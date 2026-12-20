using System;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading.Tasks;
using FilterLight.Platform.Storage;
using Xunit;

namespace FilterLight.Tests.Storage;

public sealed class SecretStorageTests
{
    [Fact]
    public async Task MissingSecretOnlyBlocksItsTarget()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsSecretStore(root.Path);
        var ct = TestContext.Current.CancellationToken;
        var sample = "synthetic input for a target"u8.ToArray();
        var available = await store.SetAsync(SecretId.Parse("targets/available/token"), sample, ct);
        var missing = SecretRef.Parse("secret://targets/missing/token/fake-version");

        var failure = await Assert.ThrowsAsync<SecretStoreException>(() => store.GetAsync(missing, ct));

        Assert.Equal(new StorageFault("storage.secret_unavailable", StorageFailure.SecretUnavailable), failure.Fault);
        Assert.DoesNotContain(missing.Value, failure.ToString(), StringComparison.Ordinal);
        Assert.DoesNotContain(root.Path, failure.ToString(), StringComparison.Ordinal);
        Assert.Null(failure.InnerException);
        using var lease = await store.GetAsync(available, ct);
        Assert.True(lease.AsSpan().SequenceEqual(sample));
    }

    [Fact]
    public async Task SecretNeverAppearsInConfigOrDiagnostics()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsSecretStore(root.Path);
        var ct = TestContext.Current.CancellationToken;
        var sample = "synthetic secret used solely in this test"u8.ToArray();
        var reference = await store.SetAsync(SecretId.Parse("targets/unit-test/token"), sample, ct);
        var blobPath = Assert.Single(Directory.GetFiles(root.Path));
        var blob = await File.ReadAllBytesAsync(blobPath, ct);
        Assert.Equal(".dpapi", Path.GetExtension(blobPath));
        Assert.Equal(-1, blob.AsSpan().IndexOf(sample));

        var config = JsonSerializer.SerializeToUtf8Bytes(new { secretRef = reference.Value });
        Assert.Equal(-1, config.AsSpan().IndexOf(sample));
        Assert.DoesNotContain(reference.Value, reference.ToString(), StringComparison.Ordinal);

        using var reopened = new WindowsSecretStore(root.Path);
        using var lease = await reopened.GetAsync(SecretRef.Parse(reference.Value), ct);
        Assert.True(lease.AsSpan().SequenceEqual(sample));
        Assert.Equal("{}", JsonSerializer.Serialize(lease));

        var binding = SHA256.HashData(Encoding.ASCII.GetBytes(reference.Value));
        var direct = ProtectedData.Unprotect(blob.AsSpan(), DataProtectionScope.CurrentUser, binding);
        try
        {
            Assert.True(direct.AsSpan().SequenceEqual(sample));
        }
        finally
        {
            CryptographicOperations.ZeroMemory(direct);
        }
    }

    [Fact]
    public async Task ANewSecretVersionDoesNotInvalidateAnExistingReference()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsSecretStore(root.Path);
        var ct = TestContext.Current.CancellationToken;
        var logicalId = SecretId.Parse("targets/unit-test/token");
        var firstValue = "synthetic first value"u8.ToArray();
        var secondValue = "synthetic second value"u8.ToArray();
        var first = await store.SetAsync(logicalId, firstValue, ct);
        var second = await store.SetAsync(logicalId, secondValue, ct);

        Assert.NotEqual(first.Value, second.Value);
        using var firstLease = await store.GetAsync(first, ct);
        Assert.True(firstLease.AsSpan().SequenceEqual(firstValue));
        await store.DeleteAsync(first, ct);
        await store.DeleteAsync(first, ct);
        await Assert.ThrowsAsync<SecretStoreException>(() => store.GetAsync(first, ct));
        using var secondLease = await store.GetAsync(second, ct);
        Assert.True(secondLease.AsSpan().SequenceEqual(secondValue));
    }

    [Fact]
    public async Task ABlobCopiedToAnotherReferenceIsUnavailable()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsSecretStore(root.Path);
        var ct = TestContext.Current.CancellationToken;
        var sample = "synthetic bytes"u8.ToArray();
        var first = await store.SetAsync(SecretId.Parse("targets/first/token"), sample, ct);
        var firstPath = Assert.Single(Directory.GetFiles(root.Path));
        var second = await store.SetAsync(SecretId.Parse("targets/second/token"), sample, ct);
        var secondPath = Assert.Single(Directory.GetFiles(root.Path), path => path != firstPath);
        File.Copy(firstPath, secondPath, overwrite: true);

        var failure = await Assert.ThrowsAsync<SecretStoreException>(() => store.GetAsync(second, ct));

        Assert.Equal(new StorageFault("storage.secret_unavailable", StorageFailure.SecretUnavailable), failure.Fault);
        Assert.DoesNotContain(second.Value, failure.ToString(), StringComparison.Ordinal);
        using var firstLease = await store.GetAsync(first, ct);
        Assert.True(firstLease.AsSpan().SequenceEqual(sample));
    }

    [Fact]
    public void DisposingLeaseErasesOwnedPlaintext()
    {
        var plaintext = "synthetic bytes"u8.ToArray();
        var lease = new SecretLease(plaintext);
        lease.Dispose();
        lease.Dispose();

        Assert.Equal(-1, plaintext.AsSpan().IndexOfAnyExcept((byte)0));
        Assert.Throws<ObjectDisposedException>(() => { _ = lease.AsSpan(); });
    }

    [Theory]
    [InlineData("secret://a")]
    [InlineData("secret://a/..")]
    [InlineData("secret://a//c")]
    [InlineData("secret://a/b?c")]
    [InlineData("secret://a/b\n")]
    [InlineData("secret://a/b\\c")]
    [InlineData("secret://a/b/")]
    [InlineData("Secret://a/b")]
    public void InvalidReferencesCannotAddressFiles(string invalid)
    {
        var failure = Assert.Throws<ArgumentException>(() => SecretRef.Parse(invalid));
        Assert.DoesNotContain(invalid, failure.ToString(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task OversizeSecretIsRejectedBeforeWritingAnyBlob()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsSecretStore(root.Path);
        var ct = TestContext.Current.CancellationToken;
        var oversized = new byte[WindowsSecretStore.MaximumSecretBytes + 1];

        var failure = await Assert.ThrowsAsync<SecretStoreException>(() =>
            store.SetAsync(SecretId.Parse("targets/oversize/token"), oversized, ct));

        Assert.Equal(new StorageFault("storage.secret_unavailable", StorageFailure.TooLarge), failure.Fault);
        Assert.Empty(Directory.GetFiles(root.Path));
    }
}
