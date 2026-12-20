using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;

namespace FilterLight.Host.Windows;

internal interface IEmbeddedDashboard : IDisposable
{
    bool IsClosed { get; }
    Task NavigateAsync(Uri ticket, CancellationToken ct);
    void Activate();
    bool TryShowModal(string title, string text);
}

internal sealed class EmbeddedDashboardUnavailableException() : Exception("host.webview_unavailable");

/// <summary>Creates and uses the dashboard surface on the WinForms thread.</summary>
internal sealed class DashboardWindowHost : IWindowHost, IDisposable
{
    private static readonly TimeSpan EmbeddedTimeout = TimeSpan.FromSeconds(10);
    private static readonly TimeSpan TicketTimeout = TimeSpan.FromSeconds(5);
    private readonly CancellationTokenSource lifetime = new();
    private readonly DashboardAddress address;
    private readonly Func<CancellationToken, Task<Uri>> issueLaunch;
    private readonly Action<string> reportWarning;
    private readonly Func<CancellationToken, Task<IEmbeddedDashboard>> createEmbedded;
    private readonly Action<Uri> openBrowser;
    private IEmbeddedDashboard? current;
    private Task? opening;
    private Task? openingBrowser;
    private bool disposed;

    internal DashboardWindowHost(Uri origin, string userDataDirectory, Func<CancellationToken, Task<Uri>> issueLaunch,
        Action<string> reportWarning)
        : this(origin, issueLaunch, reportWarning, ct => WebViewDashboard.CreateAsync(new DashboardAddress(origin), userDataDirectory, ct),
            LaunchBrowser)
    {
    }

    internal DashboardWindowHost(Uri origin, Func<CancellationToken, Task<Uri>> issueLaunch, Action<string> reportWarning,
        Func<CancellationToken, Task<IEmbeddedDashboard>> createEmbedded, Action<Uri> openBrowser)
    {
        address = new DashboardAddress(origin);
        this.issueLaunch = issueLaunch;
        this.reportWarning = reportWarning;
        this.createEmbedded = createEmbedded;
        this.openBrowser = openBrowser;
    }

    public Task OpenAsync(CancellationToken ct)
    {
        ObjectDisposedException.ThrowIf(disposed, this);
        ct.ThrowIfCancellationRequested();
        if (current is { IsClosed: false })
        {
            current.Activate();
            return Task.CompletedTask;
        }
        if (opening is { IsCompleted: false }) return opening;
        current?.Dispose();
        current = null;
        return opening = OpenEmbeddedAsync(ct);
    }

    private async Task OpenEmbeddedAsync(CancellationToken ct)
    {
        using var active = CancellationTokenSource.CreateLinkedTokenSource(ct, lifetime.Token);
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(active.Token);
        timeout.CancelAfter(EmbeddedTimeout);
        IEmbeddedDashboard? surface = null;
        try
        {
            surface = await createEmbedded(timeout.Token).ConfigureAwait(true);
            timeout.Token.ThrowIfCancellationRequested();
            timeout.CancelAfter(Timeout.InfiniteTimeSpan);
            var ticket = await RequestTicketAsync(active.Token).ConfigureAwait(true);
            timeout.CancelAfter(EmbeddedTimeout);
            await surface.NavigateAsync(ticket, timeout.Token).ConfigureAwait(true);
            timeout.Token.ThrowIfCancellationRequested();
            if (surface.IsClosed) throw new EmbeddedDashboardUnavailableException();
            surface.Activate();
            current = surface;
            surface = null;
            return;
        }
        catch (EmbeddedDashboardUnavailableException) { }
        catch (OperationCanceledException) when (!active.IsCancellationRequested && timeout.IsCancellationRequested) { }
        finally { surface?.Dispose(); }

        active.Token.ThrowIfCancellationRequested();
        reportWarning("host.webview_unavailable");
        // Navigation may have consumed the original ticket before the embedded
        // renderer failed. Always request a separate ticket for the browser.
        await OpenInBrowserAsync(active.Token).ConfigureAwait(true);
    }

    public Task OpenInBrowserAsync(CancellationToken ct)
    {
        ObjectDisposedException.ThrowIf(disposed, this);
        ct.ThrowIfCancellationRequested();
        if (openingBrowser is { IsCompleted: false }) return openingBrowser;
        return openingBrowser = OpenBrowserCoreAsync(ct);
    }

    private async Task OpenBrowserCoreAsync(CancellationToken ct)
    {
        using var active = CancellationTokenSource.CreateLinkedTokenSource(ct, lifetime.Token);
        openBrowser(await RequestTicketAsync(active.Token).ConfigureAwait(true));
    }

    private async Task<Uri> RequestTicketAsync(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(ct);
        limit.CancelAfter(TicketTimeout);
        Uri ticket;
        try
        {
            ticket = await issueLaunch(limit.Token).ConfigureAwait(true);
            limit.Token.ThrowIfCancellationRequested();
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested && limit.IsCancellationRequested)
        {
            throw new BootstrapException("rpc.timeout");
        }
        if (!address.IsLaunch(ticket))
            throw new BootstrapException("rpc.invalid_response");
        return ticket;
    }

    private static void LaunchBrowser(Uri ticket)
    {
        try
        {
            using var process = Process.Start(new ProcessStartInfo(ticket.AbsoluteUri) { UseShellExecute = true });
        }
        catch (Exception ex) when (ex is Win32Exception or InvalidOperationException or NotSupportedException)
        {
            // Shell exceptions can quote the launch URL. Forward only a safe code.
            throw new BootstrapException("host.capability_missing");
        }
    }

    public bool TryShowModal(string title, string text) => current is { IsClosed: false } && current.TryShowModal(title, text);

    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        lifetime.Cancel();
        current?.Dispose();
        current = null;
        lifetime.Dispose();
    }
}

internal sealed class DashboardAddress
{
    private const string LaunchPrefix = "#launch=";
    private readonly int port;

    internal DashboardAddress(Uri origin)
    {
        ArgumentNullException.ThrowIfNull(origin);
        if (!IsLoopback(origin) || origin.AbsolutePath != "/" || origin.Query.Length != 0 || origin.Fragment.Length != 0)
            throw new ArgumentException("Expected the FilterLight loopback origin.", nameof(origin));
        port = origin.Port;
    }

    internal bool IsLocal(string uri) => Uri.TryCreate(uri, UriKind.Absolute, out var address) && IsSameOrigin(address);

    internal bool IsLaunch(Uri ticket)
    {
        if (!IsSameOrigin(ticket) || ticket.AbsolutePath != "/" || ticket.Query.Length != 0 ||
            !ticket.Fragment.StartsWith(LaunchPrefix, StringComparison.Ordinal))
            return false;

        ReadOnlySpan<char> code = ticket.Fragment.AsSpan(LaunchPrefix.Length);
        if (code.IsEmpty) return false;
        foreach (char character in code)
            if (!char.IsAsciiLetterOrDigit(character) && character is not ('_' or '-')) return false;
        return true;
    }

    private bool IsSameOrigin(Uri address) => IsLoopback(address) && address.Port == port;

    private static bool IsLoopback(Uri address) => address.IsAbsoluteUri && address.Scheme == Uri.UriSchemeHttp &&
        address.Host == "127.0.0.1" && address.Port is > 0 and <= 65535 && address.UserInfo.Length == 0;
}
