using System;
using System.Collections.Generic;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Detectors.CloudFiles;

public enum CloudStatus { Stopped, Running, RootMissing, CallbackFailed, ForeignRoot, Unavailable }

public sealed class CloudSource : IAsyncDisposable
{
    private readonly CloudRoot root;
    private readonly ICloudApi api;
    private readonly Action<CloudOpen> sink;
    private readonly SemaphoreSlim transition = new(1, 1);
    private IDisposable? connection;
    private int state;
    private long failed;
    private int disposed;

    public CloudStatus Status => (CloudStatus)Volatile.Read(ref state);
    public long CallbackFailures => Interlocked.Read(ref failed);
    public string? ProblemCode => Status switch
    {
        CloudStatus.CallbackFailed => "source.cloudfiles.callback_failed",
        CloudStatus.RootMissing or CloudStatus.ForeignRoot or CloudStatus.Unavailable => "source.cloudfiles.root_missing",
        _ => null,
    };

    public CloudSource(CloudRoot root, Action<CloudOpen> sink) : this(root, sink, new WindowsCloudApi()) { }
    internal CloudSource(CloudRoot root, Action<CloudOpen> sink, ICloudApi api)
    {
        this.root = root;
        this.sink = sink;
        this.api = api;
    }

    private CloudStatus Set(CloudStatus status)
    {
        Volatile.Write(ref state, (int)status);
        return status;
    }
    private void Failed()
    {
        Interlocked.Increment(ref failed);
        Set(CloudStatus.CallbackFailed);
    }
    private static bool PlatformError(Exception error) => error is IOException or UnauthorizedAccessException or DllNotFoundException or EntryPointNotFoundException;

    public async Task<CloudStatus> StartAsync(IReadOnlyList<CloudSound> sounds, ulong generation, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(sounds);
        await transition.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            ObjectDisposedException.ThrowIf(disposed != 0, this);
            if (connection != null) throw new InvalidOperationException("Stop the previous source before starting another generation.");
            return await Task.Run(() =>
            {
                if (sounds.Count == 0) return Set(CloudStatus.Unavailable);
                var files = new Dictionary<long, string>();
                foreach (var sound in sounds)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    // A disappearing registration during a batch must stop preparation.
                    var ownership = files.Count == 0 ? root.EnsureRegistered(api) : api.Inspect(root);
                    if (ownership == RootState.Foreign) return Set(CloudStatus.ForeignRoot);
                    if (ownership != RootState.Owned) return Set(CloudStatus.RootMissing);
                    cancellationToken.ThrowIfCancellationRequested();
                    files.Add(api.PrepareVerified(root, sound), sound.Id);
                }
                cancellationToken.ThrowIfCancellationRequested();
                Set(CloudStatus.Running);
                connection = api.Connect(root, notification =>
                {
                    try
                    {
                        if (!CloudNotification.IsInternal(notification.ProcessId) && files.TryGetValue(notification.FileId, out var fileId))
                            sink(new CloudOpen(fileId, generation, notification.ProcessId, notification.ImagePath, notification.Path, notification.ObservedAt));
                    }
                    catch (Exception) { Failed(); }
                }, Failed);
                return Status;
            }, cancellationToken).ConfigureAwait(false);
        }
        catch (Exception ex) when (PlatformError(ex)) { return Set(CloudStatus.Unavailable); }
        finally { transition.Release(); }
    }

    public async Task<CloudStatus> RecheckAsync(CancellationToken cancellationToken)
    {
        await transition.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            if (connection == null) return Status;
            var ownership = await Task.Run(() => api.Inspect(root), cancellationToken).ConfigureAwait(false);
            if (ownership != RootState.Owned) return Set(CloudStatus.RootMissing);
            return Status;
        }
        catch (Exception ex) when (PlatformError(ex)) { return Set(CloudStatus.RootMissing); }
        finally { transition.Release(); }
    }

    public async Task StopAsync(CancellationToken cancellationToken)
    {
        await transition.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            if (connection != null)
            {
                await Task.Run(connection.Dispose, CancellationToken.None).ConfigureAwait(false);
                connection = null;
            }
            Set(CloudStatus.Stopped);
        }
        catch (Exception ex) when (PlatformError(ex))
        {
            Set(CloudStatus.Unavailable);
            throw;
        }
        finally { transition.Release(); }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        try
        {
            await StopAsync(CancellationToken.None).ConfigureAwait(false);
            transition.Dispose();
        }
        catch
        {
            Volatile.Write(ref disposed, 0);
            throw;
        }
    }
}
