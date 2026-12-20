using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Detectors.Oplock;

public readonly record struct OpenCandidate(string FileId, ulong Generation, uint? Access, ushort? Share);

public enum OplockIssue { RearmDelayed, WorkerStalled, CancelPending }

public sealed class OplockWatch : IAsyncDisposable
{
    private readonly CancellationTokenSource stop = new();
    private readonly Func<CancellationToken, IPendingOplock> create;
    private readonly Action<OpenCandidate> sink;
    private readonly Action<OplockIssue> report;
    private readonly string fileId;
    private readonly ulong generation;
    private readonly TimeProvider time;
    private readonly Func<CancellationToken, bool> retry;
    private readonly Task worker;
    private readonly ITimer watchdog;
    private readonly object gate = new();
    private IPendingOplock? active;
    private long? busySince;
    private int stalled;
    private int disposed;
    private int ready;
    private long gaps;
    private int reportingFailed;

    public bool ReportingFailed => Volatile.Read(ref reportingFailed) != 0;
    public static string ProblemCode(OplockIssue issue) => issue switch
    {
        OplockIssue.RearmDelayed => "source.oplock.rearm_delayed",
        OplockIssue.WorkerStalled => "source.oplock.worker_stalled",
        OplockIssue.CancelPending => "source.oplock.cancel_pending",
        _ => throw new ArgumentOutOfRangeException(nameof(issue))
    };

    private void Report(OplockIssue issue)
    {
        try { report(issue); }
        catch (Exception)
        {
            // Reporters run on a worker or timer thread. Expose a sticky supervisor fault.
            Volatile.Write(ref reportingFailed, 1);
        }
    }

    public bool Armed => Volatile.Read(ref ready) != 0;
    public long RearmFailures => Interlocked.Read(ref gaps);
    public Task Completion => worker;

    public OplockWatch(string ownedRoot, string soundName, string fileId, ulong generation, Action<OpenCandidate> sink, Action<OplockIssue> report)
        : this(token => new WindowsOplock(ownedRoot, soundName, token), fileId, generation, sink, report, TimeProvider.System) { }

    internal OplockWatch(Func<CancellationToken, IPendingOplock> create, string fileId, ulong generation, Action<OpenCandidate> sink, Action<OplockIssue> report, TimeProvider time, Func<CancellationToken, bool>? retry = null)
    {
        this.retry = retry ?? (token => token.WaitHandle.WaitOne(20));
        this.create = create;
        this.fileId = fileId;
        this.generation = generation;
        this.sink = sink;
        this.report = report;
        this.time = time;
        busySince = time.GetTimestamp();
        worker = Task.Factory.StartNew(Run, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
        watchdog = time.CreateTimer(_ => CheckWatchdog(), null, TimeSpan.FromSeconds(1), TimeSpan.FromSeconds(1));
    }

    private void Run()
    {
        var token = stop.Token;
        int failures = 0;
        while (!token.IsCancellationRequested)
        {
            Completion result;
            try { result = ProcessOne(token); }
            catch (IOException) { result = new Completion(-1); }
            catch (UnauthorizedAccessException) { result = new Completion(-1); }
            if (token.IsCancellationRequested) return;
            if (result.Error == 0)
            {
                failures = 0;
                sink(new OpenCandidate(fileId, generation, result.Access, result.Share));
                lock (gate) busySince = time.GetTimestamp();
                continue;
            }
            Interlocked.Increment(ref gaps);
            if (++failures >= 21) { Report(OplockIssue.RearmDelayed); return; }
            if (retry(token)) return;
        }
    }

    private Completion ProcessOne(CancellationToken token)
    {
        using var operation = create(token);
        var error = operation.Request();
        if (error != 0) return new Completion(error);
        lock (gate)
        {
            active = operation;
            busySince = null;
            Volatile.Write(ref ready, 1);
        }
        Completion result;
        int cancelError = 0;
        try { operation.Wait(token); }
        finally
        {
            // ERROR_NOT_FOUND can mean a racing break. A cancel return never proves completion.
            if (token.IsCancellationRequested) cancelError = operation.Cancel();
            do { result = operation.Observe(); } while (result.Error == 996);
            lock (gate)
            {
                Volatile.Write(ref ready, 0);
                active = null;
                busySince = time.GetTimestamp();
            }
        }
        if (cancelError is not (0 or 1168)) Report(OplockIssue.CancelPending);
        return result;
    }

    internal void CheckWatchdog()
    {
        lock (gate)
        {
            if (worker.IsCompleted || Volatile.Read(ref disposed) != 0) return;
            if (active is not null && !active.Signalled && !stop.IsCancellationRequested) return;
            busySince ??= time.GetTimestamp();
            if (time.GetElapsedTime(busySince.Value) < TimeSpan.FromSeconds(1)) return;
            if (Interlocked.Exchange(ref stalled, 1) != 0) return;
            stop.Cancel();
        }
        Report(OplockIssue.WorkerStalled);
    }

    public async Task<bool> StopAsync(TimeSpan timeout)
    {
        lock (gate)
        {
            if (disposed != 0) return true;
            stop.Cancel();
        }
        try { await worker.WaitAsync(timeout, time).ConfigureAwait(false); return true; }
        catch (TimeoutException) when (!worker.IsCompleted) { Report(OplockIssue.CancelPending); return false; }
    }

    public async ValueTask DisposeAsync()
    {
        lock (gate)
        {
            if (disposed != 0) return;
            stop.Cancel();
        }
        try { await worker.ConfigureAwait(false); }
        finally
        {
            if (Interlocked.Exchange(ref disposed, 1) == 0)
            {
                await watchdog.DisposeAsync().ConfigureAwait(false);
                stop.Dispose();
            }
        }
    }
}
