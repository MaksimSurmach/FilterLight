using System;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Discovery;

internal readonly record struct Announcement(int Index, IPAddress Address, ushort Port, long ExpiresAt);

public sealed class HomeAssistantDiscovery
{
    private readonly Func<Link[]> links;
    internal delegate Task<Announcement[]> Browse(int index, Func<bool> current, CancellationToken ct);
    private readonly Browse browse;
    private readonly Func<int, IPAddress, bool> direct;
    private readonly Action<NetworkAddressChangedEventHandler, bool> watch;
    private int active;
    private bool RequirePort80 { get; init; }

    public HomeAssistantDiscovery() : this(PrivateLinks.Read, WindowsDnsSd.FindAsync, PrivateLinks.IsDirect) { }

    public static HomeAssistantDiscovery ForLighting(bool hueBridge) =>
        new(PrivateLinks.Read, (index, current, ct) => WindowsDnsSd.FindAsync(index, current,
            hueBridge ? WindowsDnsSd.HueService : WindowsDnsSd.WledService, ct), PrivateLinks.IsDirect)
        { RequirePort80 = !hueBridge };

    internal HomeAssistantDiscovery(Func<Link[]> links, Browse browse,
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

    public async Task<string[]> FindAsync(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        if (Interlocked.Exchange(ref active, 1) != 0) return [];
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(ct);
        limit.CancelAfter(TimeSpan.FromSeconds(4));
        var token = limit.Token;
        try
        {
            // Profile COM and IP Helper calls can block. Hold the scan slot until the worker actually exits.
            return await Task.Run(async () =>
            {
                try { return await ScanAsync(token).ConfigureAwait(false); }
                finally { Volatile.Write(ref active, 0); }
            }, CancellationToken.None).WaitAsync(limit.Token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested) { return []; }
        catch (Exception e) when (e is COMException or InvalidCastException or UnauthorizedAccessException
            or NetworkInformationException or EntryPointNotFoundException or DllNotFoundException)
        { return []; }
    }

    private async Task<string[]> ScanAsync(CancellationToken caller)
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
            var scans = before.Where(link => link.Eligible).Select(link => link.Index)
                .Distinct().Take(4).Select(index => browse(index, Current, ct));
            var results = await Task.WhenAll(scans).ConfigureAwait(false);
            ct.ThrowIfCancellationRequested();
            var after = links();
            if (!before.SequenceEqual(after)) return [];
            var urls = new HashSet<string>(StringComparer.Ordinal);
            foreach (var record in results.SelectMany(batch => batch))
            {
                ct.ThrowIfCancellationRequested();
                if (record.Port == 0 || (RequirePort80 && record.Port != 80) || record.ExpiresAt <= Environment.TickCount64 ||
                    !after.Any(link => link.Eligible && link.Index == record.Index && link.Contains(record.Address)) ||
                    after.Any(link => link.Local.Equals(record.Address)) || !direct(record.Index, record.Address)) continue;
                urls.Add(FormattableString.Invariant($"http://{record.Address}:{record.Port}"));
                if (urls.Count == 12) break;
            }
            ct.ThrowIfCancellationRequested();
            return urls.ToArray();
        }
        finally { watch(Invalidate, false); }
    }
}
