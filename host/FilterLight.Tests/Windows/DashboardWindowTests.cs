using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Windows;
using Xunit;

namespace FilterLight.Tests.Windows;

public sealed class DashboardWindowTests
{
    private static readonly Uri Origin = new("http://127.0.0.1:55369/");
    private static CancellationToken TestCancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task MissingWebViewOpensBrowserWithOneFreshLaunch()
    {
        var warnings = new List<string>();
        var launches = new List<string>();
        int issued = 0;
        using var host = new DashboardWindowHost(Origin,
            _ => Task.FromResult(Ticket(++issued)), warnings.Add,
            _ => Task.FromException<IEmbeddedDashboard>(new EmbeddedDashboardUnavailableException()),
            uri => launches.Add(uri.Fragment));

        await host.OpenAsync(TestCancellation);
        Assert.Equal("host.webview_unavailable", Assert.Single(warnings));
        Assert.Equal("#launch=fixture-1", Assert.Single(launches));
        Assert.Equal(1, issued);
        Assert.False(host.TryShowModal("Title", "A test message."));
    }

    [Fact]
    public async Task FailedEmbeddedNavigationDisposesTheWindowAndOpensBrowserWithADifferentTicket()
    {
        using var embedded = new FixtureWindow { RejectNavigation = true };
        int issued = 0;
        var launches = new List<string>();
        using var host = new DashboardWindowHost(Origin,
            _ => Task.FromResult(Ticket(++issued)), _ => { },
            _ => Task.FromResult<IEmbeddedDashboard>(embedded), uri => launches.Add(uri.Fragment));

        await host.OpenAsync(TestCancellation);
        Assert.True(embedded.IsClosed);
        Assert.Equal("#launch=fixture-1", embedded.LastFragment);
        Assert.Equal("#launch=fixture-2", Assert.Single(launches));
        Assert.Equal(2, issued);
    }

    [Fact]
    public async Task OpenReusesTheEmbeddedWindowAndEachBrowserOpenHasItsOwnTicket()
    {
        using var embedded = new FixtureWindow();
        var launches = new List<string>();
        var warnings = new List<string>();
        int issued = 0;
        using var host = new DashboardWindowHost(Origin,
            _ => Task.FromResult(Ticket(++issued)), warnings.Add, _ => Task.FromResult<IEmbeddedDashboard>(embedded),
            uri => launches.Add(uri.Fragment));

        await host.OpenAsync(TestCancellation);
        await host.OpenAsync(TestCancellation);
        Assert.Equal(2, embedded.Activations);
        Assert.Equal(1, issued);
        Assert.True(host.TryShowModal("Title", "A test message."));

        await host.OpenInBrowserAsync(TestCancellation);
        await host.OpenInBrowserAsync(TestCancellation);
        Assert.Equal(["#launch=fixture-2", "#launch=fixture-3"], launches);
        Assert.Empty(warnings);
    }

    [Theory]
    [InlineData("https://127.0.0.1:55369/#launch=fixture")]
    [InlineData("http://example.invalid:55369/#launch=fixture")]
    [InlineData("http://127.0.0.1:55370/#launch=fixture")]
    [InlineData("http://name@127.0.0.1:55369/#launch=fixture")]
    [InlineData("http://127.0.0.1:55369/api/session#launch=fixture")]
    [InlineData("http://127.0.0.1:55369/?ticket=fixture")]
    [InlineData("http://127.0.0.1:55369/#launch=broken%20fixture")]
    public async Task InvalidLaunchIsRefusedBeforeNavigation(string value)
    {
        using var embedded = new FixtureWindow();
        var launches = new List<Uri>();
        var warnings = new List<string>();
        using var host = new DashboardWindowHost(Origin, _ => Task.FromResult(new Uri(value)), warnings.Add,
            _ => Task.FromResult<IEmbeddedDashboard>(embedded), launches.Add);
        var error = await Assert.ThrowsAsync<BootstrapException>(() => host.OpenAsync(TestCancellation));
        Assert.Equal("rpc.invalid_response", error.Code);
        Assert.True(embedded.IsClosed);
        Assert.Null(embedded.LastFragment);
        Assert.Empty(launches);
        Assert.Empty(warnings);
    }

    [Fact]
    public async Task IssuerFailureDoesNotRetryThroughAnotherBrowser()
    {
        using var embedded = new FixtureWindow();
        var launches = new List<Uri>();
        var warnings = new List<string>();
        int issued = 0;
        using var host = new DashboardWindowHost(Origin, _ =>
        {
            issued++;
            return Task.FromException<Uri>(new BootstrapException("rpc.busy"));
        }, warnings.Add, _ => Task.FromResult<IEmbeddedDashboard>(embedded), launches.Add);

        var error = await Assert.ThrowsAsync<BootstrapException>(() => host.OpenAsync(TestCancellation));
        Assert.Equal("rpc.busy", error.Code);
        Assert.Equal(1, issued);
        Assert.Empty(launches);
        Assert.Empty(warnings);
    }

    [Fact]
    public async Task CallerCancellationDoesNotLaunchFallback()
    {
        using var cancel = CancellationTokenSource.CreateLinkedTokenSource(TestCancellation);
        using var embedded = new FixtureWindow { WaitForCancellation = true };
        var launches = new List<Uri>();
        var warnings = new List<string>();
        using var host = new DashboardWindowHost(Origin, _ => Task.FromResult(Ticket(1)),
            warnings.Add, _ => Task.FromResult<IEmbeddedDashboard>(embedded), launches.Add);

        var opening = host.OpenAsync(cancel.Token);
        Assert.NotNull(embedded.LastFragment);
        Assert.Same(opening, host.OpenAsync(cancel.Token));
        await cancel.CancelAsync();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => opening);

        Assert.True(embedded.IsClosed);
        Assert.Empty(launches);
        Assert.Empty(warnings);
    }

    [Theory]
    [InlineData("https://127.0.0.1:55369/")]
    [InlineData("http://localhost:55369/")]
    [InlineData("http://127.0.0.1:55370/")]
    [InlineData("file:///C:/test/index.html")]
    [InlineData("http://name@127.0.0.1:55369/")]
    public void EmbeddedAddressRejectsOtherOrigins(string uri) =>
        Assert.False(new DashboardAddress(Origin).IsLocal(uri));

    private static Uri Ticket(int id) => new(Origin, $"#launch=fixture-{id}");

    private sealed class FixtureWindow : IEmbeddedDashboard
    {
        internal int Activations { get; private set; }
        internal string? LastFragment { get; private set; }
        internal bool RejectNavigation { get; init; }
        internal bool WaitForCancellation { get; init; }
        public bool IsClosed { get; private set; }

        public Task NavigateAsync(Uri ticket, CancellationToken ct)
        {
            LastFragment = ticket.Fragment;
            if (RejectNavigation) return Task.FromException(new EmbeddedDashboardUnavailableException());
            return WaitForCancellation ? Task.Delay(Timeout.InfiniteTimeSpan, ct) : Task.CompletedTask;
        }

        public void Activate() => Activations++;
        public bool TryShowModal(string title, string text) => true;
        public void Dispose() => IsClosed = true;
    }
}
