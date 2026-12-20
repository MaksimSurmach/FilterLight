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

        // Unit tests drive watchdog ticks explicitly. Native tests exercise the real timer.
        public override ITimer CreateTimer(TimerCallback callback, object? state, TimeSpan dueTime, TimeSpan period) =>
            base.CreateTimer(callback, state, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);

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
        internal int RescueAttempts;
        internal Action? OnRescue;
        public void TryAcknowledgeBreak()
        {
            Interlocked.Increment(ref RescueAttempts);
            OnRescue?.Invoke();
        }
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
            Assert.Equal(0, op.RescueAttempts);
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
        await using var watch = new OplockWatch(_ => new Fake { Error = 300 }, "owned", 1, _ => Assert.Fail(), _ => throw new InvalidOperationException(), new Clock(), (_, count) => count >= 21);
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
            (_, count) => { if (count == 21) return true; Interlocked.Add(ref time.Now, 20); return false; });
        await watch.Completion.WaitAsync(TestContext.Current.CancellationToken);
        Assert.Equal(21, watch.RearmFailures);
        Assert.Equal(400, time.Now);
        Assert.True(watch.RearmDelayed);
        Assert.Equal(OplockIssue.RearmDelayed, Assert.Single(issues));
    }

    [Fact]
    public async Task RearmAfterContentionClearsDelayWithPositiveEvidence()
    {
        var time = new Clock();
        var issues = new ConcurrentQueue<OplockIssue>();
        var op = new Fake();
        op.Finish.Set();
        int attempts = 0;
        var random = new Random(42);
        await using var watch = new OplockWatch(_ => ++attempts <= 30 ? new Fake { Error = 300 } : op, "owned", 1, _ => Assert.Fail(), issues.Enqueue, time,
            (_, count) => { var delay = OplockWatch.RetryDelay(count, random); Interlocked.Add(ref time.Now, delay); return false; });
        await op.Waiting.Task.WaitAsync(TimeSpan.FromSeconds(5), TestContext.Current.CancellationToken);
        Assert.True(watch.Armed);
        Assert.Equal(30, watch.RearmFailures);
        Assert.Equal(1, watch.RearmRecoveries);
        Assert.False(watch.RearmDelayed);
        Assert.Equal(OplockIssue.RearmDelayed, Assert.Single(issues));
        Assert.InRange(time.Now, 6400, 9400);
    }

    [Fact]
    public async Task SinkExceptionStopsWorkerWithExplicitFault()
    {
        var op = new Fake { Break = true };
        op.Finish.Set();
        var issues = new ConcurrentQueue<OplockIssue>();
        await using var watch = new OplockWatch(_ => op, "owned", 1, _ => throw new InvalidOperationException(), issues.Enqueue, TimeProvider.System);
        await watch.Completion.WaitAsync(TestContext.Current.CancellationToken);
        Assert.Equal(1, op.Disposals);
        Assert.Equal(OplockIssue.WorkerStalled, Assert.Single(issues));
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
            Assert.Equal(1, op.RescueAttempts);
            watch.CheckWatchdog();
            Assert.Equal(2, op.RescueAttempts);
            Assert.Equal(OplockIssue.WorkerStalled, Assert.Single(issues));
            Assert.Equal(0, op.Disposals);
        }
        finally { op.Finish.Set(); }
        await watch.Completion.WaitAsync(TestContext.Current.CancellationToken);
        Assert.Equal(1, op.Disposals);
    }
    [Fact]
    public async Task StopDeadlineDoesNotWaitForBlockedWatchdogRescue()
    {
        var token = TestContext.Current.CancellationToken;
        var guard = TimeSpan.FromSeconds(5);
        var time = new Clock();
        var issues = new ConcurrentQueue<OplockIssue>();
        using var releaseRescue = new ManualResetEventSlim();
        var rescueEntered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var op = new Fake
        {
            Break = true,
            OnRescue = () =>
            {
                rescueEntered.TrySetResult();
                if (!releaseRescue.Wait(TimeSpan.FromSeconds(10))) throw new TimeoutException();
            },
        };
        await using var watch = new OplockWatch(_ => op, "owned", 1, _ => Assert.Fail(), issues.Enqueue, time);
        Task? rescuing = null;
        Task<bool>? stopping = null;
        try
        {
            await op.Observing.Task.WaitAsync(guard, token);
            watch.CheckWatchdog();
            Interlocked.Add(ref time.Now, 1001);
            rescuing = Task.Factory.StartNew(watch.CheckWatchdog, token, TaskCreationOptions.LongRunning, TaskScheduler.Default);
            await rescueEntered.Task.WaitAsync(guard, token);

            // Run StopAsync on a separate thread so the outer guard also
            // catches blocking before StopAsync can return its task.
            stopping = Task.Run(() => watch.StopAsync(TimeSpan.Zero), token);
            Assert.False(await stopping.WaitAsync(guard, token));
            Assert.Contains(OplockIssue.CancelPending, issues);
            Assert.False(rescuing.IsCompleted);
            Assert.False(watch.Completion.IsCompleted);
            Assert.Equal(0, Volatile.Read(ref op.Disposals));
        }
        finally
        {
            releaseRescue.Set();
            op.Finish.Set();
            if (rescuing is not null) await rescuing.WaitAsync(guard, CancellationToken.None);
            if (stopping is not null) await stopping.WaitAsync(guard, CancellationToken.None);
        }

        await watch.Completion.WaitAsync(guard, token);
        Assert.Equal(1, op.Disposals);
    }
    [Fact]
    public async Task SuccessfulBreakYieldsAfterTheSinkAndFailedRequestUsesRetryOnly()
    {
        var trace = new ConcurrentQueue<string>();
        var issues = new ConcurrentQueue<OplockIssue>();
        var successful = new Fake { Break = true };
        var failed = new Fake { Error = 300 };
        successful.Finish.Set();
        int starts = 0;
        await using var watch = new OplockWatch(
            _ =>
            {
                trace.Enqueue("arm");
                return Interlocked.Increment(ref starts) == 1 ? successful : failed;
            },
            "owned", 1,
            _ => trace.Enqueue("sink"),
            issues.Enqueue,
            new Clock(),
            retry: (_, _) => { trace.Enqueue("retry"); return true; },
            yieldToOpener: _ => trace.Enqueue("yield"));

        await watch.Completion.WaitAsync(TimeSpan.FromSeconds(5), TestContext.Current.CancellationToken);

        Assert.Equal(["arm", "sink", "yield", "arm", "retry"], trace.ToArray());
        Assert.Equal(1, successful.Requests);
        Assert.Equal(1, failed.Requests);
        Assert.Empty(issues);
    }

    [Fact]
    public async Task CancellationDuringYieldPreventsTheNextArm()
    {
        var token = TestContext.Current.CancellationToken;
        var guard = TimeSpan.FromSeconds(5);
        var issues = new ConcurrentQueue<OplockIssue>();
        var op = new Fake { Break = true };
        op.Finish.Set();
        int starts = 0;
        var yieldEntered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        await using var watch = new OplockWatch(
            _ => Interlocked.Increment(ref starts) == 1 ? op : new Fake { Error = 300 },
            "owned", 1,
            _ => { },
            issues.Enqueue,
            new Clock(),
            retry: (_, _) => true,
            yieldToOpener: cancellation =>
            {
                yieldEntered.TrySetResult();
                if (!cancellation.WaitHandle.WaitOne(guard))
                    throw new TimeoutException("Rearm yield did not observe cancellation.");
            });

        await yieldEntered.Task.WaitAsync(guard, token);
        Assert.True(await watch.StopAsync(Timeout.InfiniteTimeSpan).WaitAsync(guard, token));
        await watch.Completion.WaitAsync(guard, token);

        Assert.Equal(1, starts);
        Assert.Equal(1, op.Disposals);
        Assert.Empty(issues);
    }

    [Fact]
    public async Task CancellationWhileDeliveringTheSinkSkipsYieldAndRearm()
    {
        var token = TestContext.Current.CancellationToken;
        var guard = TimeSpan.FromSeconds(5);
        var issues = new ConcurrentQueue<OplockIssue>();
        var op = new Fake { Break = true };
        op.Finish.Set();
        int starts = 0;
        int yields = 0;
        var sinkEntered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var releaseSink = new ManualResetEventSlim();
        await using var watch = new OplockWatch(
            _ => Interlocked.Increment(ref starts) == 1 ? op : new Fake { Error = 300 },
            "owned", 1,
            _ =>
            {
                sinkEntered.TrySetResult();
                if (!releaseSink.Wait(guard)) throw new TimeoutException("Test did not release its sink.");
            },
            issues.Enqueue,
            new Clock(),
            retry: (_, _) => true,
            yieldToOpener: _ => Interlocked.Increment(ref yields));

        try
        {
            await sinkEntered.Task.WaitAsync(guard, token);
            Assert.False(await watch.StopAsync(TimeSpan.Zero));
        }
        finally { releaseSink.Set(); }
        await watch.Completion.WaitAsync(guard, token);

        Assert.Equal(0, yields);
        Assert.Equal(1, starts);
        Assert.Equal(OplockIssue.CancelPending, Assert.Single(issues));
    }
}
