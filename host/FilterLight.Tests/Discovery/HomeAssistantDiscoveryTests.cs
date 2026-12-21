using System;
using System.Linq;
using System.Net;
using System.Net.NetworkInformation;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Discovery;
using Xunit;

namespace FilterLight.Tests.Discovery;

public sealed class HomeAssistantDiscoveryTests
{
    private static Link Local => new(4, Guid.Empty, Guid.Empty, IPAddress.Parse("192.168.3.8"u8), 24);
    private static Announcement Host(string address) => new(4, IPAddress.Parse(address), 8123, long.MaxValue);

    [Fact]
    public async Task OnlyCurrentDirectUnicastCandidatesAreOfferedOnce()
    {
        var host = Host("192.168.3.100");
        var discovery = new HomeAssistantDiscovery(() => [Local], (index, _, _) =>
        {
            Assert.Equal(4, index);
            return Task.FromResult<Announcement[]>([
                host, host, host with { Port = 0 }, host with { Port = 8080, ExpiresAt = 0 },
                host with { Port = 80, Index = 42 }, Host("192.168.3.0"), Host("192.168.3.255"),
                Host("192.168.3.8"), Host("192.168.3.90"), Host("192.168.4.10"), Host("224.0.0.251"),
                Host("127.0.0.1"), Host("::1"), Host("8.8.8.8")
            ]);
        }, (index, ip) => index == 4 && !ip.Equals(IPAddress.Parse("192.168.3.90"u8)));
        Assert.Equal(["http://192.168.3.100:8123"], await discovery.FindAsync(TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task UnavailableOrIneligibleLinksMakeNoQueries()
    {
        var discovery = new HomeAssistantDiscovery(() => [
            Local with { Index = 0 }, Local with { Local = IPAddress.Loopback }, Local with { Prefix = 0 },
            Local with { Local = IPAddress.Parse("203.0.113.5"u8) }
        ], (_, _, _) => throw new InvalidOperationException(), (_, _) => throw new InvalidOperationException());
        Assert.Empty(await discovery.FindAsync(TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task ProfileChangeInvalidatesResultsOnSameAddress()
    {
        var discovery = new HomeAssistantDiscovery(() => [Local with { Network = Guid.NewGuid() }],
            (_, current, _) =>
            {
                Assert.False(current());
                return Task.FromResult<Announcement[]>([Host("192.168.3.9")]);
            }, (_, _) => true);
        Assert.Empty(await discovery.FindAsync(TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task CapsResultsAndHonorsCancellation()
    {
        var discovery = new HomeAssistantDiscovery(() => [Local],
            (_, _, _) => Task.FromResult(Enumerable.Range(10, 30).Select(n => Host($"192.168.3.{n}")).ToArray()),
            (_, _) => true);
        Assert.Equal(12, (await discovery.FindAsync(TestContext.Current.CancellationToken)).Length);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => discovery.FindAsync(new CancellationToken(true)));
    }

    [Theory]
    [InlineData(WindowsDnsSd.WledService, WindowsDnsSd.HueService)]
    [InlineData(WindowsDnsSd.HueService, WindowsDnsSd.WledService)]
    public void LightingBrowsersOnlyReturnTheRequestedService(string service, string other)
    {
        var query = new WindowsDnsSd.Query(4, service);
        query.Observe("Lamp." + other, 30);
        query.Observe("Lamp." + WindowsDnsSd.Service, 30);
        query.Observe("Lamp." + service, 30);
        Assert.Equal("Lamp." + service, Assert.Single(query.Names()));
    }

    [Fact]
    public void BrowseRejectsForeignNamesAndRetractsGoodbyes()
    {
        var query = new WindowsDnsSd.Query(4, WindowsDnsSd.Service);
        const string name = "Desk._home-assistant._tcp.local";
        query.Observe("Desk._http._tcp.local", 10);
        query.Observe("Desk._home-assistant._tcp.local.example", 10);
        query.Observe("._home-assistant._tcp.local", 10);
        query.Observe(new string('x', 64) + "." + WindowsDnsSd.Service, 10);
        query.Observe(name + ".", 10);
        Assert.Equal(name, Assert.Single(query.Names()));
        query.Observe(name, 0);
        Assert.Empty(query.Names());
        Assert.Equal(0, query.Expires(name));
    }

    [Fact]
    public void MixedNetworksOnOneAdapterFailClosedInEitherOrder()
    {
        var trusted = new PrivateLinks.Profile(Guid.NewGuid(), Guid.NewGuid(), 1, 0);
        Assert.Single(PrivateLinks.SelectPrivate([trusted]));
        Assert.Empty(PrivateLinks.SelectPrivate([trusted, trusted with { Category = 0 }]));
        Assert.Empty(PrivateLinks.SelectPrivate([trusted with { Domain = 2 }, trusted]));
        Assert.Empty(PrivateLinks.SelectPrivate([trusted, trusted with { Network = Guid.NewGuid() }]));
    }

    [Fact]
    public void CallbackTokensAreNeverReusedAndLateResultsCannotReachSuccessors()
    {
        var callbacks = new WindowsDnsSd.Callbacks();
        var query = new WindowsDnsSd.Query(4, "Controller." + WindowsDnsSd.Service);
        var token = callbacks.Add(query, false);
        Assert.True(token < 0);
        Assert.Same(query, callbacks.Lookup(token));
        Assert.Same(query, callbacks.Lookup(token));
        callbacks.Retire(token);
        var next = callbacks.Add(query, false);
        Assert.NotEqual(token, next);
        Assert.Null(callbacks.Lookup(token));
        callbacks.Retire(token);
        Assert.Same(query, callbacks.Lookup(next));
    }

    [Fact]
    public void FailedNativeCancelsConsumeOnlyBoundedSlotsAndNeverKeepQueriesLive()
    {
        var callbacks = new WindowsDnsSd.Callbacks();
        var query = new WindowsDnsSd.Query(4, WindowsDnsSd.Service);
        for (int i = 0; i < 16; i++)
        {
            var token = callbacks.Add(query, true);
            Assert.True(token > 0);
            callbacks.Retire(token, new nint[1]);
            Assert.Null(callbacks.Lookup(token));
        }
        Assert.Equal(0, callbacks.Add(query, true));
    }

    [Fact]
    public async Task AddressChangeCancelsOutstandingQueriesAndDetachesSubscription()
    {
        NetworkAddressChangedEventHandler? invalidate = null;
        bool cancelled = false;
        var discovery = new HomeAssistantDiscovery(() => [Local], (_, _, token) =>
        {
            Assert.NotNull(invalidate);
            invalidate(null, EventArgs.Empty);
            cancelled = token.IsCancellationRequested;
            return Task.FromResult<Announcement[]>([Host("192.168.3.9")]);
        }, (_, _) => true, (handler, subscribe) => invalidate = subscribe ? handler : null);
        Assert.Empty(await discovery.FindAsync(TestContext.Current.CancellationToken));
        Assert.True(cancelled);
        Assert.Null(invalidate);
    }
}
