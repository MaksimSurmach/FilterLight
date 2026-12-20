using System;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Lifecycle;
using Xunit;

namespace FilterLight.Tests.Lifecycle;

public sealed class SingleInstanceLifecycleTests
{
    [Fact]
    public void SameApplicationInDifferentWindowsAccountsGetsSeparateNames()
    {
        var first = SingleInstance.UserName("FilterLight", new("S-1-5-21-1-2-3-1000"));
        var other = SingleInstance.UserName("FilterLight", new("S-1-5-21-1-2-3-1001"));
        Assert.NotEqual(first, other);
    }

    [Fact]
    public async Task SecondInstanceActivatesTheFirstEvenBeforeItsWindowIsReady()
    {
        string identifier = "FilterLight.Tests." + Guid.NewGuid().ToString("N");
        using var primary = SingleInstance.Acquire(identifier);
        using var secondary = SingleInstance.Acquire(identifier);
        Assert.True(primary.IsPrimary);
        Assert.False(secondary.IsPrimary);
        Assert.True(secondary.ActivatePrimary());

        var ui = new RecordedContext();
        int calls = 0;
        primary.Listen(ui, () => calls++);
        var posted = await ui.Posted.Task.WaitAsync(TimeSpan.FromSeconds(5), TestContext.Current.CancellationToken);
        Assert.Equal(0, calls);
        posted();
        Assert.Equal(1, calls);

        primary.Dispose();
        // A secondary activation handle does not stop a new primary from
        // acquiring the presence mutex after the old host exits.
        using var next = SingleInstance.Acquire(identifier);
        Assert.True(next.IsPrimary);
    }

    [Fact]
    public async Task DisposedInstanceDropsUnprocessedActivation()
    {
        string identifier = "FilterLight.Tests." + Guid.NewGuid().ToString("N");
        using var primary = SingleInstance.Acquire(identifier);
        using var secondary = SingleInstance.Acquire(identifier);
        var ui = new RecordedContext();
        int calls = 0;
        primary.Listen(ui, () => calls++);
        Assert.True(secondary.ActivatePrimary());
        var posted = await ui.Posted.Task.WaitAsync(TimeSpan.FromSeconds(5), TestContext.Current.CancellationToken);
        primary.Dispose();
        posted();
        Assert.Equal(0, calls);
    }

    private sealed class RecordedContext : SynchronizationContext
    {
        internal TaskCompletionSource<Action> Posted { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public override void Post(SendOrPostCallback d, object? state) => Posted.TrySetResult(() => d(state));
    }
}
