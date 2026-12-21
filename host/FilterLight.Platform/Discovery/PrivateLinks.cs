using System;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.Linq;
using System.Net;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Runtime.InteropServices;

namespace FilterLight.Platform.Discovery;

internal readonly record struct Link(int Index, Guid Adapter, Guid Network, IPAddress Local, int Prefix)
{
    internal bool Contains(IPAddress destination)
    {
        if (destination.AddressFamily != AddressFamily.InterNetwork || Prefix is < 1 or > 30) return false;
        uint remote = BinaryPrimitives.ReadUInt32BigEndian(destination.GetAddressBytes());
        uint local = BinaryPrimitives.ReadUInt32BigEndian(Local.GetAddressBytes());
        uint host = uint.MaxValue >> Prefix;
        return IsPrivate(remote) && IsPrivate(local) && ((remote ^ local) & ~host) == 0
            && remote != local && (remote & host) != 0 && (remote & host) != host;
    }

    internal bool Eligible => Index > 0 && Prefix is >= 1 and <= 30
        && Local.AddressFamily == AddressFamily.InterNetwork
        && IsPrivate(BinaryPrimitives.ReadUInt32BigEndian(Local.GetAddressBytes()));

    private static bool IsPrivate(uint address) =>
        address >> 24 == 10 || address >> 20 == 0xac1 || address >> 16 == 0xc0a8;
}

internal static partial class PrivateLinks
{
    internal static Link[] Read()
    {
        var privateNetworks = PrivateNetworks();
        var result = new List<Link>();
        foreach (var adapter in NetworkInterface.GetAllNetworkInterfaces())
        {
            if (adapter.NetworkInterfaceType is not (NetworkInterfaceType.Ethernet or NetworkInterfaceType.Wireless80211)
                || adapter.OperationalStatus != OperationalStatus.Up || !adapter.SupportsMulticast
                || !adapter.Supports(NetworkInterfaceComponent.IPv4)
                || !Guid.TryParse(adapter.Id, out var guid) || !privateNetworks.TryGetValue(guid, out var network)) continue;
            var properties = adapter.GetIPProperties();
            int index = properties.GetIPv4Properties().Index;
            var row = new InterfaceRow { Index = index };
            if (index <= 0 || GetIfEntry2(ref row) != 0 || row.Adapter != guid || (row.Flags & 3) != 1) continue;
            foreach (var ip in properties.UnicastAddresses)
            {
                if (ip.Address.AddressFamily == AddressFamily.InterNetwork
                    && ip.DuplicateAddressDetectionState == DuplicateAddressDetectionState.Preferred
                    && ip.PrefixLength is >= 1 and <= 30)
                    result.Add(new Link(index, guid, network, ip.Address, ip.PrefixLength));
            }
        }
        return result.ToArray();
    }

    internal static bool IsDirect(int index, IPAddress address) =>
        GetBestRoute(BitConverter.ToUInt32(address.GetAddressBytes()), 0, out var route) == 0
        && route.Index == index && route.Type == 3 && route.Mask != 0;

    // Windows SDK netioapi.h MIB_IF_ROW2 and ipmib.h MIB_IPFORWARDROW.
    // Allocate the full native rows, reading only the fields needed for eligibility.
    [StructLayout(LayoutKind.Explicit, Size = 1352)]
    private struct InterfaceRow
    {
        [FieldOffset(8)] public int Index;
        [FieldOffset(12)] public Guid Adapter;
        [FieldOffset(1152)] public byte Flags;
    }

    [StructLayout(LayoutKind.Explicit, Size = 56)]
    private struct Route
    {
        [FieldOffset(4)] public uint Mask;
        [FieldOffset(16)] public int Index;
        [FieldOffset(20)] public uint Type;
    }

    [LibraryImport("iphlpapi.dll")]
    private static partial uint GetBestRoute(uint address, uint source, out Route route);

    [LibraryImport("iphlpapi.dll")]
    private static partial uint GetIfEntry2(ref InterfaceRow row);

    internal readonly record struct Profile(Guid Adapter, Guid Network, int Category, int Domain);

    internal static Dictionary<Guid, Guid> SelectPrivate(IEnumerable<Profile> profiles) =>
        profiles.GroupBy(p => p.Adapter)
            .Where(group => group.All(p => p.Category == 1 && p.Domain == 0)
                && group.Select(p => p.Network).Distinct().Count() == 1)
            .ToDictionary(group => group.Key, group => group.First().Network);

    private static Dictionary<Guid, Guid> PrivateNetworks()
    {
        var profiles = new List<Profile>();
        var manager = (IManager)Activator.CreateInstance(Type.GetTypeFromCLSID(new Guid("DCB00C01-570F-4A9B-8D69-199FDBA5723B"), true)!)!;
        try
        {
            var connections = manager.GetNetworkConnections();
            try
            {
                while (true)
                {
                    var status = connections.Next(1, out var connection, out var fetched);
                    if (status == 1 && fetched == 0) break;
                    if (status != 0 || fetched != 1) return [];
                    try
                    {
                        if (profiles.Count >= 128) return [];
                        var network = connection.GetNetwork();
                        try
                        {
                            profiles.Add(new(connection.GetAdapterId(), network.GetNetworkId(),
                                network.GetCategory(), network.GetDomainType()));
                        }
                        finally { Marshal.ReleaseComObject(network); }
                    }
                    finally { Marshal.ReleaseComObject(connection); }
                }
            }
            finally { Marshal.ReleaseComObject(connections); }
        }
        finally { Marshal.ReleaseComObject(manager); }
        return SelectPrivate(profiles);
    }

    // NetListMgr.idl dual-interface vtable order. Only the declared slots are invoked.
    [ComImport, Guid("DCB00000-570F-4A9B-8D69-199FDBA5723B"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
    private interface IManager
    {
        void GetNetworks();
        void GetNetwork();
        IConnections GetNetworkConnections();
    }

    [ComImport, Guid("DCB00006-570F-4A9B-8D69-199FDBA5723B"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
    private interface IConnections
    {
        void NewEnum();
        [PreserveSig] int Next(uint count, out IConnection connection, out uint fetched);
    }

    [ComImport, Guid("DCB00005-570F-4A9B-8D69-199FDBA5723B"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
    private interface IConnection
    {
        INetwork GetNetwork();
        void IsConnectedToInternet();
        void IsConnected();
        void GetConnectivity();
        void GetConnectionId();
        Guid GetAdapterId();
    }

    [ComImport, Guid("DCB00002-570F-4A9B-8D69-199FDBA5723B"), InterfaceType(ComInterfaceType.InterfaceIsDual)]
    private interface INetwork
    {
        void GetName();
        void SetName();
        void GetDescription();
        void SetDescription();
        Guid GetNetworkId();
        int GetDomainType();
        void GetNetworkConnections();
        void GetTimeCreatedAndConnected();
        void IsConnectedToInternet();
        void IsConnected();
        void GetConnectivity();
        int GetCategory();
    }
}
