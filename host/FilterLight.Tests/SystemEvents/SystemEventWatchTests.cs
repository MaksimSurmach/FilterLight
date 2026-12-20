using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.SystemEvents;
using FilterLight.Platform.SystemEvents;
using Xunit;

namespace FilterLight.Tests.SystemEvents;

public sealed class SystemEventWatchTests
{
    [Fact]
    public async Task WatchPublishesSuspendThenResumeBeforeRefreshingRoutes()
    {
        using var lifetime = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        lifetime.CancelAfter(TimeSpan.FromSeconds(10));
        var networks = new NetworkReachability(Reachability.Reachable, Reachability.Unknown);
        var source = new FakeSignals(networks);
        var watch = new SystemEventWatch(source, TimeProvider.System);
        var updates = new List<SystemObservation>();

        var watching = watch.RunAsync(async (observation, token) =>
        {
            Assert.Equal(lifetime.Token, token);
            updates.Add(observation);
            switch (observation)
            {
                case SystemObservation.NetworkChanged when updates.Count == 1:
                    source.SignalPower(PowerTransition.Suspend);
                    break;
                case SystemObservation.Suspended:
                    source.SignalPower(PowerTransition.Resume);
                    break;
                case SystemObservation.NetworkChanged:
                    await lifetime.CancelAsync();
                    break;
            }
        }, lifetime.Token);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => watching);

        Assert.Collection(updates,
            update => Assert.Equal(new SystemObservation.NetworkChanged(networks), update),
            update => Assert.IsType<SystemObservation.Suspended>(update),
            update => Assert.IsType<SystemObservation.Resumed>(update),
            update => Assert.Equal(new SystemObservation.NetworkChanged(networks), update));
        Assert.False(source.Subscribed);
    }

    [Fact]
    public async Task AddressChangeIsPublishedEvenWhenReachabilityIsUnchanged()
    {
        using var lifetime = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        lifetime.CancelAfter(TimeSpan.FromSeconds(10));
        var source = new FakeSignals(new(Reachability.Reachable, Reachability.Reachable));
        var watch = new SystemEventWatch(source, TimeProvider.System);
        var count = 0;
        var watching = watch.RunAsync(async (observation, _) =>
        {
            Assert.IsType<SystemObservation.NetworkChanged>(observation);
            if (++count == 1)
            {
                source.SignalNetwork();
            }
            else
            {
                await lifetime.CancelAsync();
            }
        }, lifetime.Token);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => watching);
        Assert.Equal(2, count);
    }

    [Fact]
    public void NetworkClassificationSeparatesLocalAndInternetEvidence()
    {
        Assert.Equal(
            new NetworkReachability(Reachability.Reachable, Reachability.Unknown),
            WindowsSystemSignals.Classify(WindowsSystemSignals.Connectivity.Ipv6LocalNetwork));
        Assert.Equal(
            new NetworkReachability(Reachability.Unknown, Reachability.Reachable),
            WindowsSystemSignals.Classify(WindowsSystemSignals.Connectivity.Ipv4Internet));
        Assert.Equal(
            new NetworkReachability(Reachability.Offline, Reachability.Offline),
            WindowsSystemSignals.Classify(WindowsSystemSignals.Connectivity.Disconnected));
    }

    [Fact]
    public void PowerAdapterRecognizesUnattendedResumeOnce()
    {
        Assert.Equal(PowerTransition.Suspend, WindowsSystemEvents.DecodePowerMessage(0x218, 0x4));
        Assert.Equal(PowerTransition.Resume, WindowsSystemEvents.DecodePowerMessage(0x218, 0x12));
        Assert.Null(WindowsSystemEvents.DecodePowerMessage(0x218, 0x7));
        Assert.Null(WindowsSystemEvents.DecodePowerMessage(0x21A, 0x12));
    }

    private sealed class FakeSignals(NetworkReachability network) : ISystemSignals, IDisposable
    {
        private Action? networkChanged;
        private Action<PowerTransition>? powerChanged;

        internal bool Subscribed => networkChanged is not null;
        internal void SignalNetwork() => networkChanged?.Invoke();
        internal void SignalPower(PowerTransition change) => powerChanged?.Invoke(change);

        public IDisposable Subscribe(Action networkChanged, Action<PowerTransition> powerChanged)
        {
            this.networkChanged = networkChanged;
            this.powerChanged = powerChanged;
            return this;
        }

        public NetworkReachability ReadNetwork() => network;

        public void Dispose()
        {
            networkChanged = null;
            powerChanged = null;
        }
    }
}
