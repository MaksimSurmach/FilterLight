using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Discovery;

internal static partial class WindowsDnsSd
{
    // Legacy unicast replies avoid sharing port 5353 with other Windows responders.
    private static async Task<Announcement[]?> MulticastAsync(Link link, Func<bool> current,
        string service, CancellationToken ct)
    {
        var found = new Dictionary<(IPAddress, ushort), Announcement>();
        try
        {
            using var udp = new UdpClient(new IPEndPoint(link.Local, 0));
            udp.Client.SetSocketOption(SocketOptionLevel.IP, SocketOptionName.MulticastInterface, link.Local.GetAddressBytes());
            udp.Client.SetSocketOption(SocketOptionLevel.IP, SocketOptionName.MulticastTimeToLive, 255);
            var target = new IPEndPoint(IPAddress.Parse("224.0.0.251"u8), 5353);
            var id = (ushort)System.Security.Cryptography.RandomNumberGenerator.GetInt32(1, 65536);
            var question = Question(service, id);
            for (int attempt = 0; attempt < 2; attempt++)
            {
                if (!current()) return null;
                using var window = CancellationTokenSource.CreateLinkedTokenSource(ct);
                window.CancelAfter(TimeSpan.FromMilliseconds(650));
                try
                {
                    await udp.SendAsync(question, target, window.Token).ConfigureAwait(false);
                    for (int i = 0; i < 32; i++)
                    {
                        var reply = await udp.ReceiveAsync(window.Token).ConfigureAwait(false);
                        var sender = reply.RemoteEndPoint;
                        if (sender.Port != 5353 || !link.Contains(sender.Address)) continue;
                        foreach (var item in Extract(reply.Buffer, link, service, id))
                        {
                            var key = (item.Address, item.Port);
                            if (item.ExpiresAt <= Environment.TickCount64) found.Remove(key);
                            else if (found.Count < 12 || found.ContainsKey(key)) found[key] = item;
                        }
                    }
                }
                catch (OperationCanceledException) when (!ct.IsCancellationRequested) { /* End of this reply window. */ }
            }
        }
        catch (SocketException) { return null; }
        return found.Values.ToArray();
    }

    internal static byte[] Question(string service, ushort id)
    {
        var bytes = new List<byte> { (byte)(id >> 8), (byte)id, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0 };
        foreach (var label in service.Split('.'))
        {
            bytes.Add((byte)label.Length);
            bytes.AddRange(Encoding.ASCII.GetBytes(label));
        }
        bytes.AddRange([0, 0, 12, 0, 1]);
        return bytes.ToArray();
    }

    private static string Text(nint value) => Marshal.PtrToStringUTF8(value)?.TrimEnd('.') ?? "";

    // WinDNS owns the extracted DNS_RECORD list, including decompressed names.
    // Read only records from this datagram, never joining data across responders.
    internal static unsafe Announcement[] Extract(byte[] packet, Link link, string service, ushort id)
    {
        if (packet.Length is < 12 or > 9000 || BinaryPrimitives.ReadUInt16BigEndian(packet) != id ||
            (packet[2] & 0xfb) != 0x80 || (packet[3] & 15) != 0) return [];
        // DNS_BYTE_FLIP_HEADER_COUNTS, required by DnsExtractRecordsFromMessage.
        int total = 0;
        for (int i = 4; i < 12; i += 2)
        {
            total += BinaryPrimitives.ReadUInt16BigEndian(packet.AsSpan(i));
            (packet[i], packet[i + 1]) = (packet[i + 1], packet[i]);
        }
        if (total is 0 or > 64) return [];
        fixed (byte* data = packet)
        {
            if (DnsExtractRecordsFromMessage_UTF8(data, (ushort)packet.Length, out var head) != 0) return [];
            try
            {
                var instances = new Dictionary<string, uint>(StringComparer.OrdinalIgnoreCase);
                var hosts = new Dictionary<string, (string Host, ushort Port, uint Ttl)>(StringComparer.OrdinalIgnoreCase);
                var addresses = new List<(string Host, IPAddress Ip, uint Ttl)>();
                var hints = new Dictionary<string, Hints>(StringComparer.OrdinalIgnoreCase);
                for (var rr = (Record*)head; rr != null && total-- > 0; rr = rr->Next)
                {
                    if ((rr->Flags & 3) is not (1 or 3)) continue;
                    var name = Text(rr->Name);
                    switch (rr->Type)
                    {
                        case 12 when rr->Length >= IntPtr.Size && name.Equals(service, StringComparison.OrdinalIgnoreCase):
                            var instance = Text(rr->Target);
                            if (!instance.EndsWith("." + service, StringComparison.OrdinalIgnoreCase)) break;
                            var label = instance[..^(service.Length + 1)];
                            if (label.Length is > 0 and <= 63 && !label.AsSpan().ContainsAny('.', '\\') && !label.Any(char.IsControl))
                                instances[instance] = rr->Ttl;
                            break;
                        case 33 when rr->Length >= IntPtr.Size + 6:
                            // DNS_SRV_DATA stores the host pointer then priority, weight and port.
                            hosts[name] = (Text(rr->Target), ((ushort*)(&rr->Target + 1))[2], rr->Ttl);
                            break;
                        case 1 when rr->Length >= 4:
                            var ip = new IPAddress(*(uint*)&rr->Target);
                            if (link.Contains(ip)) addresses.Add((name, ip, rr->Ttl));
                            break;
                        case 16 when service == Service && rr->Ttl > 0 && rr->Length >= 2 * IntPtr.Size:
                            hints[name] = ReadHints(rr);
                            break;
                    }
                }
                var found = new List<Announcement>();
                foreach (var (name, ttl) in instances)
                {
                    if (!hosts.TryGetValue(name, out var srv) || srv.Port == 0 || srv.Host.Length == 0) continue;
                    var hint = hints.GetValueOrDefault(name);
                    foreach (var address in addresses)
                    {
                        if (!address.Host.Equals(srv.Host, StringComparison.OrdinalIgnoreCase)) continue;
                        long expiry = Environment.TickCount64 + Math.Min(ttl, Math.Min(srv.Ttl, address.Ttl)) * 1000L;
                        found.Add(new(link.Index, address.Ip, srv.Port, expiry, name[..^(service.Length + 1)], hint.Uuid, hint.Https));
                        if (found.Count == 12) return found.ToArray();
                    }
                }
                return found.ToArray();
            }
            finally { if (head != 0) DnsFree(head, 1); }
        }
    }

    // DNS_TXT_DATA begins with a DWORD count and an aligned array of string pointers.
    // Bound the array by both its declared count and the native payload size.
    private static unsafe Hints ReadHints(Record* rr)
    {
        var count = Math.Min(*(uint*)&rr->Target, (uint)Math.Min(24, rr->Length / IntPtr.Size - 1));
        var hints = new Hints();
        for (int i = 1; i <= count; i++)
        {
            var text = Marshal.PtrToStringUTF8((&rr->Target)[i]);
            if (text == null) continue;
            int separator = text.IndexOf('=');
            if (separator > 0) hints.Observe(text[..separator], text[(separator + 1)..]);
        }
        return hints;
    }

    internal struct Hints
    {
        internal string? Uuid { get; private set; }
        internal bool Https { get; private set; }

        internal void Observe(string key, string value)
        {
            if (key.Equals("uuid", StringComparison.OrdinalIgnoreCase) &&
                Guid.TryParseExact(value, "N", out var uuid)) Uuid = uuid.ToString("N");
            if (key.Equals("internal_url", StringComparison.OrdinalIgnoreCase) &&
                value.StartsWith("https://", StringComparison.OrdinalIgnoreCase)) Https = true;
        }
    }

    [LibraryImport("dnsapi.dll")]
    private static unsafe partial int DnsExtractRecordsFromMessage_UTF8(byte* message, ushort length, out nint records);
}
