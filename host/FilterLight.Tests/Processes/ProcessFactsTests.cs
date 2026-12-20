using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Processes;
using Xunit;

namespace FilterLight.Tests.Processes;

public sealed class ProcessFactsTests
{
    [Fact]
    public async Task LookupReadsExactStartAndImageWithoutOpeningExecutableContents()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var helperPath = Path.Combine(Environment.SystemDirectory, "cmd.exe");
        var helperInfo = new ProcessStartInfo(helperPath)
        {
            CreateNoWindow = true,
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        helperInfo.ArgumentList.Add("/d");
        helperInfo.ArgumentList.Add("/q");
        helperInfo.ArgumentList.Add("/k");

        using var helper = Process.Start(helperInfo) ?? throw new InvalidOperationException("Helper could not start.");
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(TimeSpan.FromSeconds(15));
        try
        {
            var adapter = new WindowsProcessFacts([helperPath]);
            var pid = (uint)helper.Id;
            var expectedStart = helper.StartTime.ToUniversalTime();
            var fact = await adapter.LookupAsync(pid, deadline.Token);

            Assert.NotNull(fact);
            Assert.Equal(pid, fact.Pid);
            Assert.Equal(expectedStart, fact.ProcessStartTime.UtcDateTime);
            Assert.Equal(TimeSpan.Zero, fact.ProcessStartTime.Offset);
            Assert.Equal(helperPath, fact.ExecutablePath, ignoreCase: true);

            await helper.StandardInput.WriteLineAsync("exit 0".AsMemory(), deadline.Token);
            await helper.WaitForExitAsync(deadline.Token);

            // The test still owns the original Process handle. If the identifier
            // has been reused, a lookup may return only the new lifetime.
            var afterExit = await adapter.LookupAsync(pid, deadline.Token);
            Assert.True(afterExit is null || afterExit.ProcessStartTime > fact.ProcessStartTime);
        }
        finally
        {
            if (!helper.HasExited)
            {
                helper.Kill();
                await helper.WaitForExitAsync(cancellationToken).WaitAsync(TimeSpan.FromSeconds(5), cancellationToken);
            }
        }
    }

    [Fact]
    public async Task LookupHonorsCancelledRequestWithoutOpeningAProcess()
    {
        using var cancelled = new CancellationTokenSource();
        await cancelled.CancelAsync();
        var adapter = new WindowsProcessFacts([]);

        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => adapter.LookupAsync((uint)Environment.ProcessId, cancelled.Token));
    }

    [Fact]
    public async Task PollPublishesTypedFailureAndNextHealthySnapshot()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var snapshot = new ProcessSnapshot(
            DateTimeOffset.UnixEpoch,
            [new ProcessFact(2, DateTimeOffset.UnixEpoch, @"C:\Helpers\Mock.exe")],
            [3]);
        var facts = new FakeProcessFacts([
            _ => throw new ProcessFactsException(ProcessFactsFault.AccessDenied),
            _ => Task.FromResult(snapshot),
        ]);
        var watcher = new ProcessWatcher(facts);

        Assert.Equal(TimeSpan.FromSeconds(1), ProcessWatcher.PollInterval);
        Assert.Equal(
            new ProcessWatchUpdate.Failed(ProcessFactsFault.AccessDenied),
            await watcher.PollAsync(cancellationToken));
        Assert.Equal(new ProcessWatchUpdate.Observed(snapshot), await watcher.PollAsync(cancellationToken));
    }

    [Fact]
    public async Task WatcherPollsImmediatelyAndStopsWhenCancelled()
    {
        var snapshot = new ProcessSnapshot(DateTimeOffset.UnixEpoch, [], []);
        var watcher = new ProcessWatcher(new FakeProcessFacts([_ => Task.FromResult(snapshot)]));
        using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);

        var publicationCount = 0;
        var run = watcher.RunAsync(async (notification, token) =>
        {
            Assert.Equal(new ProcessWatchUpdate.Observed(snapshot), notification);
            Assert.Equal(cancellation.Token, token);
            publicationCount++;
            await cancellation.CancelAsync();
        }, cancellation.Token);

        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => run);
        Assert.Equal(1, publicationCount);
    }

    private sealed class FakeProcessFacts(IEnumerable<Func<CancellationToken, Task<ProcessSnapshot>>> polls)
        : IProcessFacts
    {
        private readonly Queue<Func<CancellationToken, Task<ProcessSnapshot>>> responses = new(polls);

        public Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken) =>
            responses.Dequeue()(cancellationToken);

        public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken) =>
            throw new InvalidOperationException("The watcher must not perform an individual lookup.");
    }
}
