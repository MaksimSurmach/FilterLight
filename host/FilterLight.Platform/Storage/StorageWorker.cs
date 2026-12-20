using System;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Storage;

internal sealed class StorageWorker : IDisposable
{
    private static readonly TimeSpan QueueTimeout = TimeSpan.FromSeconds(10);
    private readonly SemaphoreSlim capacity = new(16, 16);
    private readonly SemaphoreSlim active = new(1, 1);

    internal async Task<T> RunAsync<T>(Func<T> operation, Func<T> busy, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (!capacity.Wait(0, ct))
        {
            return busy();
        }

        try
        {
            if (!await active.WaitAsync(QueueTimeout, ct).ConfigureAwait(false))
            {
                return busy();
            }

            try
            {
                return await Task.Run(operation, ct).ConfigureAwait(false);
            }
            finally
            {
                active.Release();
            }
        }
        finally
        {
            capacity.Release();
        }
    }

    public void Dispose()
    {
        active.Dispose();
        capacity.Dispose();
    }
}
