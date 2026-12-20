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
    private readonly Func<CancellationToken, int, bool> retry;
    private readonly Action<CancellationToken> yieldToOpener;
    private bool backingOff;
    private int delayed;
    private long recoveries;
    private readonly Task worker;
    private readonly ITimer watchdog;
    private readonly object gate = new();
    // StopAsync must reach its deadline even if a filesystem stalls during close.
    private readonly object stopGate = new();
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
    public bool RearmDelayed => Volatile.Read(ref delayed) != 0;
    public long RearmRecoveries => Interlocked.Read(ref recoveries);
    public Task Completion => worker;

    public OplockWatch(string ownedRoot, string soundName, string fileId, ulong generation, Action<OpenCandidate> sink, Action<OplockIssue> report)
        : this(token => new WindowsOplock(ownedRoot, soundName, token), fileId, generation, sink, report, TimeProvider.System) { }

    internal OplockWatch(Func<CancellationToken, IPendingOplock> create, string fileId, ulong generation, Action<OpenCandidate> sink, Action<OplockIssue> report, TimeProvider time, Func<CancellationToken, int, bool>? retry = null, Action<CancellationToken>? yieldToOpener = null)
    {
        this.yieldToOpener = yieldToOpener ?? (token => token.WaitHandle.WaitOne(1));
        this.retry = retry ?? ((token, count) => token.WaitHandle.WaitOne(RetryDelay(count, Random.Shared)));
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
        try { Watch(); }
        catch (Exception) { Report(OplockIssue.WorkerStalled); }
    }

    internal static int RetryDelay(int failures, Random random)
    {
        if (failures <= 20) return 20;
        var delay = Math.Min(1000, 100 << Math.Min(failures - 21, 4));
        return delay + random.Next(-delay / 5, delay / 5 + 1);
    }

    private void Watch()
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
                // Immediate rearm can break again on the same still-pending open.
                if (!token.IsCancellationRequested) yieldToOpener(token);
                lock (gate) busySince = time.GetTimestamp();
                continue;
            }
            Interlocked.Increment(ref gaps);
            failures = Math.Min(25, failures + 1);
            if (failures >= 21 && Interlocked.Exchange(ref delayed, 1) == 0) Report(OplockIssue.RearmDelayed);
            lock (gate) backingOff = true;
            if (retry(token, failures)) return;
            lock (gate) { backingOff = false; busySince = time.GetTimestamp(); }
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
            // Publish recovery without calling the sink while a break may need acknowledgement.
            if (Interlocked.Exchange(ref delayed, 0) != 0) Interlocked.Increment(ref recoveries);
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
        // Skip overlapping ticks if a prior close is still in the filesystem.
        if (!Monitor.TryEnter(gate)) return;
        try
        {
            if (worker.IsCompleted || backingOff || Volatile.Read(ref disposed) != 0) return;
            if (active is not null && !active.Signalled && !stop.IsCancellationRequested) return;
            busySince ??= time.GetTimestamp();
            if (time.GetElapsedTime(busySince.Value) < TimeSpan.FromSeconds(1)) return;
            stop.Cancel();
            // A stalled worker can leave the opener waiting even after Windows
            // completed the request. This gate keeps the worker from disposing
            // the active operation during the nonblocking acknowledgement.
            if (active is { Signalled: true }) active.TryAcknowledgeBreak();
            if (Interlocked.Exchange(ref stalled, 1) != 0) return;
        }
        finally { Monitor.Exit(gate); }
        Report(OplockIssue.WorkerStalled);
    }

    public async Task<bool> StopAsync(TimeSpan timeout)
    {
        lock (stopGate)
        {
            if (disposed != 0) return true;
            stop.Cancel();
        }
        try { await worker.WaitAsync(timeout, time).ConfigureAwait(false); return true; }
        catch (TimeoutException) when (!worker.IsCompleted) { Report(OplockIssue.CancelPending); return false; }
    }

    public async ValueTask DisposeAsync()
    {
        lock (stopGate)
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
                lock (stopGate) stop.Dispose();
            }
        }
    }
}
