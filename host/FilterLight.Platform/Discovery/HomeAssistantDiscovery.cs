using System;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Discovery;

internal readonly record struct Announcement(int Index, IPAddress Address, ushort Port, long ExpiresAt,
    string Name = "", string? Uuid = null, bool Https = false);

public sealed record DiscoveredServer(
    [property: JsonPropertyName("url")] string Url,
    [property: JsonPropertyName("name")] string Name,
    [property: JsonPropertyName("uuid"), JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Uuid);

public sealed record DiscoveryScan(
    [property: JsonPropertyName("urls")] string[] Urls,
    [property: JsonPropertyName("status")] string Status,
    [property: JsonPropertyName("servers")] DiscoveredServer[] Servers);

public sealed class HomeAssistantDiscovery
{
    private readonly Func<Link[]> links;
    internal delegate Task<Announcement[]> Browse(int index, Func<bool> current, CancellationToken ct);
    private readonly Browse? browse;
    private string Service { get; init; } = WindowsDnsSd.Service;
    private readonly Func<int, IPAddress, bool> direct;
    private readonly Action<NetworkAddressChangedEventHandler, bool> watch;
    private int active;
    private bool RequirePort80 { get; init; }

    public HomeAssistantDiscovery() : this(PrivateLinks.Read, null, PrivateLinks.IsDirect) { }

    public static HomeAssistantDiscovery ForLighting(bool hueBridge) =>
        new(PrivateLinks.Read, null, PrivateLinks.IsDirect)
        { RequirePort80 = !hueBridge, Service = hueBridge ? WindowsDnsSd.HueService : WindowsDnsSd.WledService };

    internal HomeAssistantDiscovery(Func<Link[]> links, Browse? browse,
        Func<int, IPAddress, bool> direct, Action<NetworkAddressChangedEventHandler, bool>? watch = null)
    {
        this.links = links;
        this.browse = browse;
        this.direct = direct;
        this.watch = watch ?? Watch;
    }

    private static void Watch(NetworkAddressChangedEventHandler handler, bool subscribe)
    {
        if (subscribe) NetworkChange.NetworkAddressChanged += handler;
        else NetworkChange.NetworkAddressChanged -= handler;
    }

    public async Task<string[]> FindAsync(CancellationToken ct) =>
        (await ScanAsync(ct).ConfigureAwait(false)).Urls;

    private static DiscoveryScan Unavailable => new([], "unavailable", []);

    public async Task<DiscoveryScan> ScanAsync(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (Interlocked.Exchange(ref active, 1) != 0) return Unavailable;
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(ct);
        limit.CancelAfter(TimeSpan.FromSeconds(4));
        var token = limit.Token;
        try
        {
            // Profile COM and IP Helper calls can block. Hold the scan slot until the worker actually exits.
            return await Task.Run(async () =>
            {
                try { return await CollectAsync(token).ConfigureAwait(false); }
                finally { Volatile.Write(ref active, 0); }
            }, CancellationToken.None).WaitAsync(limit.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested) { return Unavailable; }
        catch (Exception e) when (e is COMException or InvalidCastException or UnauthorizedAccessException
            or NetworkInformationException or EntryPointNotFoundException or DllNotFoundException)
        { return Unavailable; }
    }

    private async Task<DiscoveryScan> CollectAsync(CancellationToken caller)
    {
        using var network = CancellationTokenSource.CreateLinkedTokenSource(caller);
        var ct = network.Token;
        void Invalidate(object? sender, EventArgs args)
        {
            try { network.Cancel(); }
            catch (ObjectDisposedException) { /* Notification raced with unsubscribe after the scan ended. */ }
        }
        watch(Invalidate, true);
        try
        {
            var before = links();
            ct.ThrowIfCancellationRequested();
            bool Current() => !ct.IsCancellationRequested && before.SequenceEqual(links());
            var eligible = before.Where(link => link.Eligible).DistinctBy(link => link.Index).Take(4).ToArray();
            if (eligible.Length == 0) return new([], "noNetwork", []);
            async Task<Announcement[]?> SearchAsync(Link link) => browse != null
                ? await browse(link.Index, Current, ct).ConfigureAwait(false)
                : await WindowsDnsSd.BrowseAsync(link, Current, Service, ct).ConfigureAwait(false);
            var scans = eligible.Select(SearchAsync);
            var results = await Task.WhenAll(scans).ConfigureAwait(false);
            ct.ThrowIfCancellationRequested();
            var after = links();
            if (!before.SequenceEqual(after)) return Unavailable;
            if (results.All(batch => batch == null)) return Unavailable;
            var servers = new Dictionary<string, DiscoveredServer>(StringComparer.Ordinal);
            foreach (var record in results.SelectMany(batch => batch ?? []))
            {
                ct.ThrowIfCancellationRequested();
                if (record.Port == 0 || (RequirePort80 && record.Port != 80) || record.ExpiresAt <= Environment.TickCount64 ||
                    !after.Any(link => link.Eligible && link.Index == record.Index && link.Contains(record.Address)) ||
                    after.Any(link => link.Local.Equals(record.Address)) || !direct(record.Index, record.Address)) continue;
                var scheme = record.Https ? "https" : "http";
                var url = FormattableString.Invariant($"{scheme}://{record.Address}:{record.Port}");
                servers.TryAdd(url, new(url, record.Name.Length == 0 ? record.Address.ToString() : record.Name, record.Uuid));
                if (servers.Count == 12) break;
            }
            ct.ThrowIfCancellationRequested();
            return new(servers.Keys.ToArray(), servers.Count == 0 ? "empty" : "ok", servers.Values.ToArray());
        }
        finally { watch(Invalidate, false); }
    }
}
