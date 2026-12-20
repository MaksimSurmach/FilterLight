using System;
using System.Collections.Concurrent;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Detectors.Oplock;
using Xunit;

namespace FilterLight.Tests.Oplock;

public sealed class OplockTests
{
    private sealed class Clock : TimeProvider
    {
        internal long Now;
        public override long TimestampFrequency => 1000;
        public override long GetTimestamp() => Volatile.Read(ref Now);
    }

    private sealed class Fake : IPendingOplock
    {
        internal readonly TaskCompletionSource Waiting = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal readonly TaskCompletionSource Observing = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal readonly ManualResetEventSlim Finish = new();
        internal int Disposals;
        internal int Cancels;
        internal int Requests;
        internal int Error;
        internal int CancelResult;
        internal bool Break;
        public bool Signalled => Break;
        public int Request() { Interlocked.Increment(ref Requests); return Error; }
        public void Wait(CancellationToken cancellation)
        {
            Waiting.TrySetResult();
            if (!Break) cancellation.WaitHandle.WaitOne();
        }
        public int Cancel() { Interlocked.Increment(ref Cancels); return CancelResult; }
        public Completion Observe()
        {
            Observing.TrySetResult();
            if (!Finish.Wait(TimeSpan.FromSeconds(10))) throw new TimeoutException();
            return new Completion(CancelResult == 1168 || Break ? 0 : 995, 1, 7);
        }
        public void Dispose() { Interlocked.Increment(ref Disposals); Finish.Dispose(); }
    }

    [Fact]
    public async Task BreakIsAcknowledgedBeforeSink()
    {
        using var release = new ManualResetEventSlim();
        var entered = new TaskCompletionSource<OpenCandidate>(TaskCreationOptions.RunContinuationsAsynchronously);
        var op = new Fake { Break = true };
        op.Finish.Set();
        var issues = new ConcurrentQueue<OplockIssue>();
        await using var watch = new OplockWatch(_ => op, "owned", 4, fact =>
        {
            entered.TrySetResult(fact);
            if (!release.Wait(TimeSpan.FromSeconds(10))) throw new TimeoutException();
        }, issues.Enqueue, TimeProvider.System);
        try
        {
            var fact = await entered.Task.WaitAsync(TestContext.Current.CancellationToken);
            Assert.Equal(new OpenCandidate("owned", 4, 1, 7), fact);
            Assert.Equal(1, op.Disposals);
            Assert.False(await watch.StopAsync(TimeSpan.Zero));
        }
        finally { release.Set(); }
    }

    [Theory]
    [InlineData(0)]
    [InlineData(1168)]
    public async Task DelayedCancelKeepsNativeBuffersAliveWhenCompletionRaces(int cancelResult)
    {
        var time = new Clock();
        var issues = new ConcurrentQueue<OplockIssue>();
        var op = new Fake { CancelResult = cancelResult };
        int events = 0;
        await using var watch = new OplockWatch(_ => op, "owned", 1, _ => Interlocked.Increment(ref events), issues.Enqueue, time);
        try
        {
            await op.Waiting.Task.WaitAsync(TestContext.Current.CancellationToken);
            Assert.False(await watch.StopAsync(TimeSpan.Zero));
            await op.Observing.Task.WaitAsync(TestContext.Current.CancellationToken);
            watch.CheckWatchdog();
            Interlocked.Add(ref time.Now, 1500);
            watch.CheckWatchdog();
            Assert.Contains(OplockIssue.CancelPending, issues);
            Assert.Contains(OplockIssue.WorkerStalled, issues);
            Assert.Equal(0, op.Disposals);
        }
        finally { op.Finish.Set(); }
        await watch.Completion.WaitAsync(TestContext.Current.CancellationToken);
        Assert.Equal(1, op.Disposals);
        Assert.Equal(1, op.Cancels);
        Assert.Equal(0, events);
    }

    [Fact]
    public async Task ReportingFailureIsVisibleWithoutThrowingOnTimerThread()
    {
        await using var watch = new OplockWatch(_ => new Fake { Error = 300 }, "owned", 1, _ => Assert.Fail(), _ => throw new InvalidOperationException(), new Clock(), _ => false);
        await watch.Completion.WaitAsync(TestContext.Current.CancellationToken);
        Assert.True(watch.ReportingFailed);
        Assert.Equal("source.oplock.rearm_delayed", OplockWatch.ProblemCode(OplockIssue.RearmDelayed));
    }

    [Fact]
    public async Task FailedRearmIsBoundedAndReported()
    {
        var time = new Clock();
        var issues = new ConcurrentQueue<OplockIssue>();
        await using var watch = new OplockWatch(_ => new Fake { Error = 300 }, "owned", 1, _ => Assert.Fail(), issues.Enqueue, time,
            _ => { Interlocked.Add(ref time.Now, 20); return false; });
        await watch.Completion.WaitAsync(TestContext.Current.CancellationToken);
        Assert.Equal(21, watch.RearmFailures);
        Assert.Equal(400, time.Now);
        Assert.Equal(OplockIssue.RearmDelayed, Assert.Single(issues));
    }

    [Fact]
    public async Task WatchdogDetectsStalledWorkerAndInitiatesShutdown()
    {
        var time = new Clock();
        var issues = new ConcurrentQueue<OplockIssue>();
        var op = new Fake { Break = true };
        await using var watch = new OplockWatch(_ => op, "owned", 1, _ => Assert.Fail(), issues.Enqueue, time);
        try
        {
            await op.Observing.Task.WaitAsync(TestContext.Current.CancellationToken);
            watch.CheckWatchdog();
            Interlocked.Add(ref time.Now, 1001);
            watch.CheckWatchdog();
            Assert.Equal(OplockIssue.WorkerStalled, Assert.Single(issues));
            Assert.Equal(0, op.Disposals);
        }
        finally { op.Finish.Set(); }
        await watch.Completion.WaitAsync(TestContext.Current.CancellationToken);
        Assert.Equal(1, op.Disposals);
    }
}
