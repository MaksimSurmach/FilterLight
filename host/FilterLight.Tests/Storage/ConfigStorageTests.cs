using System;
using System.IO;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Storage;
using Xunit;

namespace FilterLight.Tests.Storage;

public sealed class ConfigStorageTests
{
    private static readonly ReadOnlyMemory<byte> Before = """{"commitId":"before"}"""u8.ToArray();
    private static readonly ReadOnlyMemory<byte> After = """{"commitId":"after"}"""u8.ToArray();
    private static readonly ReadOnlyMemory<byte> Next = """{"commitId":"next"}"""u8.ToArray();

    [Fact]
    public async Task AccessDeniedPreservesPriorConfig()
    {
        using var root = new StorageTestDirectory();
        var files = new FaultFiles();
        using var store = new WindowsConfigStore(root.Path, files);
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);

        files.AfterFlush = _ => throw new UnauthorizedAccessException("Synthetic failure with private file details");
        var result = await store.WriteAsync(new(After, Before, ConfigBackup.SaveLastGood), ct);

        Assert.Equal(WriteStatus.Rejected, result.Status);
        Assert.Equal(new StorageFault("storage.write_failed", StorageFailure.AccessDenied), result.Fault);
        await AssertBytesAsync(store, ConfigSlot.Primary, Before, ct);
        Assert.Single(Directory.EnumerateFiles(root.Path));
    }

    [Fact]
    public async Task DiskFullLeavesRecoverableCopy()
    {
        using var root = new StorageTestDirectory();
        var files = new FaultFiles();
        using var store = new WindowsConfigStore(root.Path, files);
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);

        files.DuringWrite = (stream, bytes) =>
        {
            if (bytes.SequenceEqual(After.Span))
            {
                stream.Write(bytes[..4]);
                throw new IOException("Synthetic disk full", unchecked((int)0x80070070));
            }
        };
        var result = await store.WriteAsync(new(After, Before, ConfigBackup.SaveLastGood), ct);
        Assert.Equal(WriteStatus.Rejected, result.Status);
        Assert.Equal(new StorageFault("storage.disk_full", StorageFailure.DiskFull), result.Fault);

        await AssertBytesAsync(store, ConfigSlot.Primary, Before, ct);
        await AssertBytesAsync(store, ConfigSlot.LastGood, Before, ct);
        Assert.Empty(Directory.EnumerateFiles(root.Path, "*.tmp"));
    }

    [Fact]
    public async Task IndeterminateCommitCanBeReadBack()
    {
        using var root = new StorageTestDirectory();
        var files = new FaultFiles();
        using var store = new WindowsConfigStore(root.Path, files);
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);
        files.AfterPublish = destination =>
        {
            if (Path.GetFileName(destination) == "config.json")
            {
                throw new IOException("Synthetic acknowledgement loss after rename");
            }
        };

        var result = await store.WriteAsync(new(After, Before, ConfigBackup.SaveLastGood), ct);
        Assert.Equal(WriteStatus.Indeterminate, result.Status);
        Assert.Equal(new StorageFault("storage.commit_unknown", StorageFailure.Indeterminate), result.Fault);
        await AssertBytesAsync(store, ConfigSlot.LastGood, Before, ct);
        Assert.Equal(WriteStatus.Indeterminate,
            (await store.WriteAsync(new(Next, After, ConfigBackup.SaveLastGood), ct)).Status);

        var readBack = await store.ReadAsync(ConfigSlot.Primary, ct);
        Assert.Equal(ReadStatus.Found, readBack.Status);
        using var document = JsonDocument.Parse(readBack.Document);
        Assert.Equal("after", document.RootElement.GetProperty("commitId"u8).GetString());
        files.AfterPublish = null;
        Assert.Equal(WriteStatus.Committed,
            (await store.WriteAsync(new(Next, readBack.Document, ConfigBackup.SaveLastGood), ct)).Status);
        await AssertBytesAsync(store, ConfigSlot.LastGood, After, ct);
    }

    [Fact]
    public async Task UnreadableConfigReturnsReadOnlyMode()
    {
        using var root = new StorageTestDirectory();
        var files = new FaultFiles();
        using var store = new WindowsConfigStore(root.Path, files);
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);

        files.BeforeRead = () => throw new UnauthorizedAccessException("Synthetic unreadable configuration");
        var result = await store.ReadAsync(ConfigSlot.Primary, ct);

        Assert.Equal(ReadStatus.ReadOnly, result.Status);
        Assert.Equal(new StorageFault("storage.read_failed", StorageFailure.AccessDenied), result.Fault);
        files.BeforeRead = null;
        Assert.Equal(new StorageFault("storage.write_failed", StorageFailure.ReadOnly),
            (await store.WriteAsync(new(After, Before, ConfigBackup.SaveLastGood), ct)).Fault);
        await AssertBytesAsync(store, ConfigSlot.Primary, Before, ct);
    }

    [Fact]
    public async Task MalformedPrimaryAndLastGoodAreReadableIndependently()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsConfigStore(root.Path, new StorageFiles());
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);
        Assert.Equal(WriteStatus.Committed,
            (await store.WriteAsync(new(After, Before, ConfigBackup.SaveLastGood), ct)).Status);

        var corrupted = "{broken"u8.ToArray();
        await File.WriteAllBytesAsync(Path.Combine(root.Path, "config.json"), corrupted, ct);
        await AssertBytesAsync(store, ConfigSlot.LastGood, Before, ct);
        await AssertBytesAsync(store, ConfigSlot.Primary, corrupted, ct);

        Assert.Equal(WriteStatus.Committed,
            (await store.WriteAsync(new(Next, corrupted, ConfigBackup.PreserveExisting), ct)).Status);
        await AssertBytesAsync(store, ConfigSlot.Primary, Next, ct);
        await AssertBytesAsync(store, ConfigSlot.LastGood, Before, ct);
    }

    [Fact]
    public async Task MigrationBackupSurvivesARegularUpdate()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsConfigStore(root.Path, new StorageFiles());
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);

        Assert.Equal(WriteStatus.Committed,
            (await store.WriteAsync(new(After, Before, ConfigBackup.SaveMigrationBackup), ct)).Status);
        Assert.Equal(WriteStatus.Committed,
            (await store.WriteAsync(new(Next, After, ConfigBackup.SaveLastGood), ct)).Status);

        await AssertBytesAsync(store, ConfigSlot.Primary, Next, ct);
        await AssertBytesAsync(store, ConfigSlot.LastGood, After, ct);
        await AssertBytesAsync(store, ConfigSlot.MigrationBackup, Before, ct);
    }

    [Fact]
    public async Task ConcurrentCommitsCannotBothReplaceTheSamePriorDocument()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsConfigStore(root.Path, new StorageFiles());
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);

        var first = store.WriteAsync(new(After, Before, ConfigBackup.SaveLastGood), ct);
        var second = store.WriteAsync(new(Next, Before, ConfigBackup.SaveLastGood), ct);
        var results = await Task.WhenAll(first, second);

        Assert.Single(results, result => result.Status == WriteStatus.Committed);
        var rejected = Assert.Single(results, result => result.Status == WriteStatus.Rejected);
        Assert.Equal(new StorageFault("storage.write_failed", StorageFailure.PriorDocumentChanged), rejected.Fault);
        await AssertBytesAsync(store, ConfigSlot.LastGood, Before, ct);
    }

    [Fact]
    public async Task CancelBeforePublishKeepsThePrimaryUnchanged()
    {
        using var root = new StorageTestDirectory();
        var files = new FaultFiles();
        using var store = new WindowsConfigStore(root.Path, files);
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);
        using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(ct);
        files.AfterFlush = _ => cancellation.Cancel();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            store.WriteAsync(new(After, Before, ConfigBackup.PreserveExisting), cancellation.Token));

        await AssertBytesAsync(store, ConfigSlot.Primary, Before, ct);
        Assert.Empty(Directory.EnumerateFiles(root.Path, "*.tmp"));
    }

    [Fact]
    public async Task CancelDuringPublishReturnsTheActualCommitOutcome()
    {
        using var root = new StorageTestDirectory();
        var files = new FaultFiles();
        using var store = new WindowsConfigStore(root.Path, files);
        var ct = TestContext.Current.CancellationToken;
        await SeedAsync(store, ct);
        using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(ct);
        files.AfterPublish = _ => cancellation.Cancel();

        var result = await store.WriteAsync(new(After, Before, ConfigBackup.PreserveExisting), cancellation.Token);

        Assert.Equal(WriteStatus.Committed, result.Status);
        await AssertBytesAsync(store, ConfigSlot.Primary, After, ct);
    }

    [Fact]
    public async Task MissingAndOversizeSlotsAreDistinguished()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsConfigStore(root.Path, new StorageFiles());
        var ct = TestContext.Current.CancellationToken;
        Assert.Equal(ReadStatus.Missing, (await store.ReadAsync(ConfigSlot.Primary, ct)).Status);
        var huge = new byte[WindowsConfigStore.MaximumDocumentBytes + 1];

        Assert.Equal(new StorageFault("storage.write_failed", StorageFailure.TooLarge),
            (await store.WriteAsync(new(huge, null, ConfigBackup.PreserveExisting), ct)).Fault);
        await File.WriteAllBytesAsync(Path.Combine(root.Path, "config.json"), huge, ct);
        var result = await store.ReadAsync(ConfigSlot.Primary, ct);

        Assert.Equal(ReadStatus.ReadOnly, result.Status);
        Assert.Equal(new StorageFault("storage.read_failed", StorageFailure.TooLarge), result.Fault);
        Assert.Empty(result.Document.ToArray());
    }

    [Fact]
    public async Task ConfigStorageRejectsOverflowWithoutQueuingMoreWork()
    {
        using var root = new StorageTestDirectory();
        var files = new FaultFiles();
        using var store = new WindowsConfigStore(root.Path, files);
        var ct = TestContext.Current.CancellationToken;
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var release = new ManualResetEventSlim();
        using var queuedCancellation = CancellationTokenSource.CreateLinkedTokenSource(ct);
        files.BeforeRead = () =>
        {
            entered.TrySetResult();
            release.Wait(ct);
        };
        var active = store.ReadAsync(ConfigSlot.Primary, ct);
        var queued = new Task<ReadResult>[15];
        try
        {
            await entered.Task.WaitAsync(ct);
            for (var index = 0; index < queued.Length; index++)
            {
                queued[index] = store.ReadAsync(ConfigSlot.Primary, queuedCancellation.Token);
            }

            var overflow = store.ReadAsync(ConfigSlot.Primary, ct);
            Assert.True(overflow.IsCompletedSuccessfully);
            Assert.Equal(new StorageFault("storage.read_failed", StorageFailure.Busy), (await overflow).Fault);
        }
        finally
        {
            await queuedCancellation.CancelAsync();
            release.Set();
            await active;
            foreach (var task in queued)
            {
                if (task is not null)
                {
                    await Assert.ThrowsAnyAsync<OperationCanceledException>(() => task);
                }
            }
        }
    }

    private static async Task SeedAsync(WindowsConfigStore store, CancellationToken ct) =>
        Assert.Equal(WriteStatus.Committed,
            (await store.WriteAsync(new(Before, null, ConfigBackup.PreserveExisting), ct)).Status);

    private static async Task AssertBytesAsync(WindowsConfigStore store, ConfigSlot slot,
        ReadOnlyMemory<byte> expected, CancellationToken ct)
    {
        var result = await store.ReadAsync(slot, ct);
        Assert.Equal(ReadStatus.Found, result.Status);
        Assert.True(result.Document.Span.SequenceEqual(expected.Span));
    }

    private sealed class FaultFiles : StorageFiles
    {
        internal Action? BeforeRead { get; set; }
        internal Action<FileStream, ReadOnlySpan<byte>>? DuringWrite { get; set; }
        internal Action<FileStream>? AfterFlush { get; set; }
        internal Action<string>? AfterPublish { get; set; }

        internal override byte[]? Read(string path, int maximumLength, CancellationToken ct)
        {
            BeforeRead?.Invoke();
            return base.Read(path, maximumLength, ct);
        }

        internal override void WriteAndFlush(FileStream stream, ReadOnlySpan<byte> bytes)
        {
            DuringWrite?.Invoke(stream, bytes);
            base.WriteAndFlush(stream, bytes);
            AfterFlush?.Invoke(stream);
        }

        internal override void Publish(string temporary, string destination, bool replace)
        {
            base.Publish(temporary, destination, replace);
            AfterPublish?.Invoke(destination);
        }
    }
}
