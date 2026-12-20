using System;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using FilterLight.Platform.SystemEvents;

namespace FilterLight.Host.SystemEvents;

internal static class WindowsSystemEventThread
{
    internal static Task RunAsync(Func<SystemObservation, CancellationToken, ValueTask> publish, CancellationToken ct)
    {
        var completion = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try
            {
                Run(publish, ct);
                completion.SetResult();
            }
            catch (OperationCanceledException) when (ct.IsCancellationRequested) { completion.SetCanceled(ct); }
            catch (Exception error) { completion.SetException(error); }
        })
        {
            IsBackground = true,
            Name = "FilterLight Windows system events",
        };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return completion.Task;
    }

    private static void Run(Func<SystemObservation, CancellationToken, ValueTask> publish, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        using var holder = new Control();
        _ = holder.Handle;
        using var context = new ApplicationContext();
        using var windows = new WindowsSystemEvents();
        var watching = windows.Watch.RunAsync(publish, ct);
        var close = watching.ContinueWith(_ => holder.BeginInvoke((Action)context.ExitThread),
            CancellationToken.None, TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
        Application.Run(context);
        close.GetAwaiter().GetResult();
        watching.GetAwaiter().GetResult();
    }
}
