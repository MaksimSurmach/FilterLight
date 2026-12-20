using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Interop;

namespace FilterLight.Host.Lifecycle;

internal sealed class Watchdog(TimeProvider clock)
{
    internal static readonly TimeSpan Interval = TimeSpan.FromSeconds(2);
    private long progress = clock.GetTimestamp();

    internal async Task<bool> CheckAsync(bool answered, Func<Task> stopSources, Action offerRestart)
    {
        if (answered) progress = clock.GetTimestamp();
        if (clock.GetElapsedTime(progress) < TimeSpan.FromSeconds(6)) return true;
        await stopSources().ConfigureAwait(false);
        offerRestart();
        return false;
    }

    internal async Task MonitorAsync(Func<CancellationToken, Task> probe, Func<Task> stopSources,
        Action offerRestart, CancellationToken ct)
    {
        using var timer = new PeriodicTimer(Interval, clock);
        while (await timer.WaitForNextTickAsync(ct).ConfigureAwait(false))
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeout.CancelAfter(Interval);
            bool responded = false;
            try
            {
                await probe(timeout.Token).WaitAsync(timeout.Token).ConfigureAwait(false);
                responded = true;
            }
            catch (Exception ex) when (ex is BootstrapException or CoreException or IOException or TimeoutException or OperationCanceledException)
            {
                ct.ThrowIfCancellationRequested();
            }
            if (!await CheckAsync(responded, stopSources, offerRestart).ConfigureAwait(false)) return;
        }
    }
}

internal sealed class FocusGuard(TimeProvider clock)
{
    private long? leftFullscreen;
    private bool blocked;
    internal bool Waiting => blocked || leftFullscreen is long start && clock.GetElapsedTime(start) < TimeSpan.FromSeconds(5);
    internal bool Defer(bool fullscreen)
    {
        if (fullscreen) { blocked = true; return true; }
        if (blocked) { leftFullscreen = clock.GetTimestamp(); blocked = false; }
        return leftFullscreen is long start && clock.GetElapsedTime(start) < TimeSpan.FromSeconds(5);
    }
}
