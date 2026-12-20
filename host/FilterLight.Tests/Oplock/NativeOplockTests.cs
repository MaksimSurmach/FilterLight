using System;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Detectors.Oplock;
using Xunit;

namespace FilterLight.Tests.Oplock;

public sealed class NativeOplockTests(ITestOutputHelper log)
{
    private const string Helper = """
        const fs = require('node:fs');
        const lines = require('node:readline').createInterface({ input: process.stdin });
        lines.on('line', () => {
          const start = process.hrtime.bigint();
          const fd = fs.openSync(process.argv[1], 'r');
          const duration = process.hrtime.bigint() - start;
          fs.closeSync(fd);
          console.log(String(duration));
        });
        console.log('ready');
        """;

    [Fact]
    public async Task SeparateProcessCanOpenDuringBreakAndCancellation()
    {
        var token = TestContext.Current.CancellationToken;
        var folder = Directory.CreateTempSubdirectory("FilterLight-oplock-");
        var path = Path.Combine(folder.FullName, "probe.wav");
        using var helper = CreateHelper(path);
        await File.WriteAllBytesAsync(path, new byte[4096], token);
        try
        {
            Assert.True(helper.Start());
            Assert.Equal("ready", await ReadAsync(helper, token));
            using var self = Process.GetCurrentProcess();
            var issues = new ConcurrentQueue<OplockIssue>();
            long maximum = 0;
            int baseline = 0;
            for (int i = 0; i < 136; i++)
            {
                var opened = new TaskCompletionSource<OpenCandidate>(TaskCreationOptions.RunContinuationsAsynchronously);
                await using (var watch = new OplockWatch(folder.FullName, "probe.wav", "probe", 1, fact => opened.TrySetResult(fact), issues.Enqueue))
                {
                    Assert.True(SpinWait.SpinUntil(() => watch.Armed || watch.Completion.IsCompleted, TimeSpan.FromSeconds(4)));
                    Assert.True(watch.Armed);
                    await helper.StandardInput.WriteLineAsync("open");
                    if (i % 2 == 1) Assert.True(await watch.StopAsync(TimeSpan.FromSeconds(3)));
                    long elapsed = long.Parse(await ReadAsync(helper, token) ?? throw new EndOfStreamException(), CultureInfo.InvariantCulture);
                    maximum = Math.Max(maximum, elapsed);
                    if (i % 2 == 0)
                    {
                        var fact = await opened.Task.WaitAsync(TimeSpan.FromSeconds(3), token);
                        Assert.Equal("probe", fact.FileId);
                        Assert.True(await watch.StopAsync(TimeSpan.FromSeconds(3)));
                    }
                }
                if (i % 32 == 7)
                {
                    GC.Collect();
                    GC.WaitForPendingFinalizers();
                    self.Refresh();
                    if (i == 7) baseline = self.HandleCount;
                    log.WriteLine($"After {i + 1} cycles and finalization: {self.HandleCount} handles.");
                }
            }
            self.Refresh();
            log.WriteLine($"136 opens, 68 cancellation races, maximum open delay {maximum / 1000000.0:F3} ms. Handles after warmup {baseline}, final {self.HandleCount}.");
            Assert.Empty(issues);
        }
        finally
        {
            helper.StandardInput.Close();
            if (!helper.HasExited && !helper.WaitForExit(3000)) helper.Kill();
            File.Delete(path);
            folder.Delete();
        }
    }

    [Fact]
    public async Task WatchdogReleasesIndependentOpenerWhileCompletionWorkerIsStalled()
    {
        var token = TestContext.Current.CancellationToken;
        var folder = Directory.CreateTempSubdirectory("FilterLight-oplock-watchdog-");
        var path = Path.Combine(folder.FullName, "probe.wav");
        using var releaseWorker = new ManualResetEventSlim();
        using var helper = CreateHelper(path);
        bool helperStarted = false;
        try
        {
            await File.WriteAllBytesAsync(path, new byte[4096], token);
            helperStarted = helper.Start();
            Assert.True(helperStarted);
            Assert.Equal("ready", await ReadAsync(helper, token));

            var issues = new ConcurrentQueue<OplockIssue>();
            var watchdogReported = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            StalledCompletion? operation = null;
            int sinkCalls = 0;
            var watch = new OplockWatch(
                ct => operation = new StalledCompletion(new WindowsOplock(folder.FullName, "probe.wav", ct), releaseWorker),
                "probe",
                1,
                _ => Interlocked.Increment(ref sinkCalls),
                issue =>
                {
                    issues.Enqueue(issue);
                    watchdogReported.TrySetResult();
                },
                TimeProvider.System);

            try
            {
                Assert.True(SpinWait.SpinUntil(() => watch.Armed || watch.Completion.IsCompleted, TimeSpan.FromSeconds(4)));
                Assert.True(watch.Armed);
                var stalled = Assert.IsType<StalledCompletion>(operation);

                await helper.StandardInput.WriteLineAsync("open");
                await stalled.Observing.Task.WaitAsync(TimeSpan.FromSeconds(3), token);
                Assert.True(stalled.Signalled);
                var opened = ReadAsync(helper, token);
                await watchdogReported.Task.WaitAsync(TimeSpan.FromSeconds(5), token);
                var elapsed = long.Parse(await opened ?? throw new EndOfStreamException(), CultureInfo.InvariantCulture);

                watch.CheckWatchdog();
                watch.CheckWatchdog();
                Assert.Equal(OplockIssue.WorkerStalled, Assert.Single(issues));
                Assert.False(releaseWorker.IsSet);
                Assert.False(watch.Completion.IsCompleted);
                Assert.True(stalled.Signalled);
                Assert.Equal(0, stalled.Disposals);
                Assert.Equal(0, Volatile.Read(ref sinkCalls));
                log.WriteLine($"Independent opener completed in {elapsed / 1000000.0:F3} ms with the worker held.");
            }
            finally
            {
                releaseWorker.Set();
                await watch.DisposeAsync().AsTask().WaitAsync(TimeSpan.FromSeconds(4), CancellationToken.None);
            }

            Assert.True(watch.Completion.IsCompletedSuccessfully);
            Assert.Equal(1, Assert.IsType<StalledCompletion>(operation).Disposals);
            Assert.Equal(0, Volatile.Read(ref sinkCalls));
            Assert.Equal(OplockIssue.WorkerStalled, Assert.Single(issues));
        }
        finally
        {
            try
            {
                if (helperStarted)
                {
                    try { helper.StandardInput.Close(); }
                    finally
                    {
                        if (!helper.WaitForExit(3000))
                        {
                            helper.Kill();
                            Assert.True(helper.WaitForExit(3000), "Independent opener did not stop.");
                        }
                    }
                }
            }
            finally
            {
                File.Delete(path);
                folder.Delete();
            }
        }
    }

    private sealed class StalledCompletion(WindowsOplock inner, ManualResetEventSlim release) : IPendingOplock
    {
        private int disposals;

        internal TaskCompletionSource Observing { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal int Disposals => Volatile.Read(ref disposals);
        public bool Signalled => inner.Signalled;

        public int Request() => inner.Request();
        public void Wait(CancellationToken cancellation) => inner.Wait(cancellation);
        public int Cancel() => inner.Cancel();
        public void TryAcknowledgeBreak() => inner.TryAcknowledgeBreak();

        public Completion Observe()
        {
            // Real overlapped completion is signalled before the worker waits here.
            // Keeping the stall outside WindowsOplock lets the watchdog use its acknowledgement path.
            Observing.TrySetResult();
            if (!release.Wait(TimeSpan.FromSeconds(12)))
                throw new TimeoutException("Oplock fixture did not release its worker.");
            return inner.Observe();
        }

        public void Dispose()
        {
            inner.Dispose();
            Interlocked.Increment(ref disposals);
        }
    }

    private static Process CreateHelper(string path)
    {
        var start = new ProcessStartInfo("node")
        {
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            UseShellExecute = false,
            CreateNoWindow = true,
        };
        start.ArgumentList.Add("-e");
        start.ArgumentList.Add(Helper);
        start.ArgumentList.Add(path);
        return new Process { StartInfo = start };
    }

    private static Task<string?> ReadAsync(Process process, CancellationToken token) =>
        process.StandardOutput.ReadLineAsync(token).AsTask().WaitAsync(TimeSpan.FromSeconds(5), token);
}
