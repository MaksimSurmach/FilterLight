using System;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Discovery;

internal static partial class WindowsDnsSd
{
    internal const string WledService = "_wled._tcp.local";
    internal const string HueService = "_hue._tcp.local";
    internal const string Service = "_home-assistant._tcp.local";
    private const int Pending = 9506;
    // WinDNS can invoke the same callback repeatedly, including after cancellation.
    // The static unmanaged entry point needs a process-wide rendezvous. Only in-flight
    // interop references live here. Application state stays with the scan owner.
    private static readonly Callbacks Active = new();

    internal sealed class Callbacks
    {
        // Four concurrent links, each with a browse and up to three resolves.
        private const int Capacity = 16;
        private readonly Dictionary<nint, Query> pending = [];
        private readonly List<nint[]> quarantined = [];
        private nint next;

        internal nint Add(Query query, bool browse)
        {
            lock (pending)
            {
                if (pending.Count + quarantined.Count >= Capacity || next == nint.MaxValue) return 0;
                // Sign identifies the matching native destructor even after removal.
                next++;
                var token = browse ? next : -next;
                pending.Add(token, query);
                return token;
            }
        }

        internal Query? Lookup(nint token)
        {
            lock (pending) return pending.GetValueOrDefault(token);
        }

        internal void Retire(nint token, nint[]? failedCancel = null)
        {
            lock (pending)
            {
                // A failed cancel cannot prove WinDNS released DNS_SERVICE_CANCEL.
                // Keep only its pinned word and retire one slot until process exit.
                if (pending.Remove(token) && failedCancel != null) quarantined.Add(failedCancel);
            }
        }
    }

    internal static async Task<Announcement[]?> BrowseAsync(Link link, Func<bool> current, string service, CancellationToken ct)
    {
        var native = await FindAsync(link.Index, current, service, ct).ConfigureAwait(false);
        if (native.Length > 0) return native;
        return await MulticastAsync(link, current, service, ct).ConfigureAwait(false);
    }

    private static async Task<Announcement[]> FindAsync(int index, Func<bool> current, string service, CancellationToken ct)
    {
        var query = new Query(index, service);
        if (ct.IsCancellationRequested || !query.Start()) return [];
        try
        {
            await Task.Delay(TimeSpan.FromMilliseconds(1400), ct).ConfigureAwait(false);
            var results = new List<(string Name, Resolution Result)>();
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeout.CancelAfter(TimeSpan.FromMilliseconds(900));
            foreach (var group in query.Names().Chunk(3))
            {
                if (timeout.IsCancellationRequested) break;
                if (!current()) return [];
                var resolved = await Task.WhenAll(group.Select(name => ResolveAsync(index, name, timeout.Token))).ConfigureAwait(false);
                foreach (var (name, result) in resolved)
                {
                    if (result.HasValue) results.Add((name, result.Value));
                }
            }
            ct.ThrowIfCancellationRequested();
            return results.Select(x => new Announcement(index, x.Result.Address, x.Result.Port, query.Expires(x.Name),
                x.Name[..^(service.Length + 1)], x.Result.Hints.Uuid, x.Result.Hints.Https)).ToArray();
        }
        finally { query.Cancel(); }
    }

    internal readonly record struct Resolution(IPAddress Address, ushort Port, Hints Hints);

    private static async Task<(string Name, Resolution? Result)> ResolveAsync(int index, string name, CancellationToken ct)
    {
        var query = new Query(index, name);
        if (!ct.IsCancellationRequested && query.Start())
        {
            try
            {
                var response = await query.Response.Task.WaitAsync(ct).ConfigureAwait(false);
                return (name, response);
            }
            catch (OperationCanceledException) when (ct.IsCancellationRequested) { return (name, null); }
            finally { query.Cancel(); }
        }
        return (name, null);
    }

    internal sealed class Query(int index, string name)
    {
        private readonly Dictionary<string, long> expires = new(StringComparer.OrdinalIgnoreCase);
        private readonly nint[] cancel = GC.AllocateArray<nint>(1, pinned: true);
        internal TaskCompletionSource<Resolution?> Response { get; } =
            new(TaskCreationOptions.RunContinuationsAsynchronously);
        private nint token;
        private bool Browsing => name is Service or WledService or HueService;

        internal string[] Names() { lock (expires) return expires.Keys.ToArray(); }
        internal long Expires(string instance) { lock (expires) return expires.GetValueOrDefault(instance); }

        internal void Observe(string instance, uint ttl)
        {
            instance = instance.TrimEnd('.');
            if (!Browsing || !instance.EndsWith("." + name, StringComparison.OrdinalIgnoreCase)) return;
            var label = instance.AsSpan(0, instance.Length - name.Length - 1);
            if (label.Length is < 1 or > 63 || label.ContainsAny('.', '\\') || instance.Any(char.IsControl)) return;
            lock (expires)
            {
                if (ttl == 0) expires.Remove(instance);
                else if (expires.Count < 12 || expires.ContainsKey(instance))
                    expires[instance] = Environment.TickCount64 + ttl * 1000L;
            }
        }

        // Only the opaque token crosses the callback boundary. It is never a pointer.
        internal unsafe bool Start()
        {
            token = Active.Add(this, Browsing);
            if (token == 0) return false;
            bool pending = false;
            try
            {
                fixed (char* text = name)
                {
                    var request = new Request
                    {
                        Version = 1,
                        Index = index,
                        Name = (nint)text,
                        Callback = &OnResult,
                        Context = token
                    };
                    pending = (Browsing ? DnsServiceBrowse(ref request, ref cancel[0])
                        : DnsServiceResolve(ref request, ref cancel[0])) == Pending;
                    return pending;
                }
            }
            finally { if (!pending) Active.Retire(token); }
        }

        internal void Cancel()
        {
            bool released = false;
            try
            {
                released = (Browsing ? DnsServiceBrowseCancel(ref cancel[0])
                    : DnsServiceResolveCancel(ref cancel[0])) == 0;
            }
            finally { Active.Retire(token, released ? null : cancel); }
        }

        // WinDNS owns the record layout. Follow only the documented bounded PTR chain
        // or a single resolved instance and release native memory before returning.
        [UnmanagedCallersOnly]
        private static unsafe void OnResult(int status, nint context, nint data)
        {
            Query? query = null;
            try
            {
                query = Active.Lookup(context);
                if (query == null) return;
                if (query.Browsing)
                {
                    var rr = (Record*)data;
                    for (int i = 0; status == 0 && rr != null && i < 64; i++, rr = rr->Next)
                    {
                        if (rr->Type == 12 && rr->Length >= IntPtr.Size && rr->Target != 0 &&
                            Marshal.PtrToStringUni(rr->Target) is { } instance)
                            query.Observe(instance, (rr->Flags & 4) == 0 ? rr->Ttl : 0);
                    }
                }
                else
                {
                    var result = (Instance*)data;
                    if (status == 0 && result != null && result->Index == query.Index && result->IPv4 != null &&
                        string.Equals(query.Name, Marshal.PtrToStringUni(result->Name)?.TrimEnd('.'), StringComparison.OrdinalIgnoreCase))
                    {
                        // DNS_SERVICE_INSTANCE owns parallel key/value arrays until DnsServiceFreeInstance.
                        var hints = new Hints();
                        if (query.Name.EndsWith("." + Service, StringComparison.OrdinalIgnoreCase) &&
                            result->Keys != 0 && result->Values != 0)
                        {
                            for (int i = 0; i < Math.Min(result->Properties, 24u); i++)
                            {
                                var key = Marshal.PtrToStringUni(((nint*)result->Keys)[i]);
                                var value = Marshal.PtrToStringUni(((nint*)result->Values)[i]);
                                if (key != null && value != null) hints.Observe(key, value);
                            }
                        }
                        query.Response.TrySetResult(new(new IPAddress(*result->IPv4), result->Port, hints));
                    }
                    else query.Response.TrySetResult(default);
                }
            }
            catch (Exception)
            {
                // A malformed advertisement is discarded. Managed exceptions must not escape WinDNS.
                query?.Response.TrySetResult(default);
            }
            finally
            {
                if (data != 0)
                {
                    if (context > 0) DnsFree(data, 1);
                    else DnsServiceFreeInstance(data);
                }
            }
        }

        private string Name => name;
        private int Index => index;
    }

    // winDNS.h DNS_SERVICE_BROWSE_REQUEST and DNS_SERVICE_RESOLVE_REQUEST share the same ABI.
    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct Request
    {
        public int Version, Index;
        public nint Name;
        public delegate* unmanaged<int, nint, nint, void> Callback;
        public nint Context;
    }

    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct Record
    {
        public Record* Next;
        public nint Name;
        public ushort Type, Length;
        public uint Flags, Ttl, Reserved;
        public nint Target;
    }

    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct Instance
    {
        public nint Name, Host;
        public uint* IPv4;
        public nint IPv6;
        public ushort Port, Priority, Weight;
        public uint Properties;
        public nint Keys, Values;
        public int Index;
    }

    [LibraryImport("dnsapi.dll")]
    private static partial int DnsServiceBrowse(ref Request request, ref nint cancel);
    [LibraryImport("dnsapi.dll")]
    private static partial int DnsServiceBrowseCancel(ref nint cancel);
    [LibraryImport("dnsapi.dll")]
    private static partial int DnsServiceResolve(ref Request request, ref nint cancel);
    [LibraryImport("dnsapi.dll")]
    private static partial int DnsServiceResolveCancel(ref nint cancel);
    [LibraryImport("dnsapi.dll")]
    private static partial void DnsServiceFreeInstance(nint instance);
    [LibraryImport("dnsapi.dll")]
    private static partial void DnsFree(nint data, int type);
}
