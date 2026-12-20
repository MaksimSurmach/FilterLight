using System;
using System.IO;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Interop;

namespace FilterLight.Host.Bootstrap;

// Hold only the public endpoint. A launch code is issued just before navigation.
internal sealed class Dashboard(HostRpc rpc, Uri origin)
{
    internal Uri Origin { get; } = origin;

    internal async Task<Uri> IssueLaunchAsync(CancellationToken ct)
    {
        var result = await rpc.CallAsync("ui.launch", [], ct).ConfigureAwait(false);
        var url = GameSettings.Text(result, "launchUrl");
        const string prefix = "#launch=";
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) ||
            !uri.GetLeftPart(UriPartial.Authority).Equals(Origin.GetLeftPart(UriPartial.Authority), StringComparison.Ordinal) ||
            uri.UserInfo.Length != 0 || uri.AbsolutePath != "/" || uri.Query.Length != 0 ||
            !uri.Fragment.StartsWith(prefix, StringComparison.Ordinal) || uri.Fragment.Length == prefix.Length)
            throw new BootstrapException("rpc.invalid_response");
        return uri;
    }
}

internal sealed partial class HostApplication
{
    internal Dashboard? Interface { get; private set; }
    internal bool NeedsSetup { get; private set; }

    internal async Task<string?> StartDashboardAsync(CancellationToken ct, string? fixtureDirectory = null)
    {
        if (Interface is not null) return null;
        string failure = NeedsSetup ? "ui.setup_unavailable" : "ui.bind_failed";
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(10));
        try
        {
            var endpoint = await rpc.CallAsync("ui.start", new()
            {
                ["assetsDir"] = fixtureDirectory ?? Path.Combine(AppContext.BaseDirectory, "ui"),
                ["impact"] = NeedsSetup ? "setupUnavailable" : "automationContinues",
            }, timeout.Token).ConfigureAwait(false);
            var port = GameSettings.Property(endpoint, "port");
            if (port.ValueKind != JsonValueKind.Number || !port.TryGetInt32(out int number) || number is < 1 or > 65535)
                return failure;
            var address = new Uri($"http://127.0.0.1:{number}/");
            if (GameSettings.Text(endpoint, "origin") != address.GetLeftPart(UriPartial.Authority)) return failure;
            Interface = new Dashboard(rpc, address);
            return null;
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested) { return failure; }
        catch (Exception ex) when (ex is BootstrapException or CoreException or TimeoutException or InvalidDataException or JsonException)
        {
            return failure;
        }
    }
}
