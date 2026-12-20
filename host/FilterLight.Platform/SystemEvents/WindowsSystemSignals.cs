using System;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;

namespace FilterLight.Platform.SystemEvents;

internal sealed class WindowsSystemSignals(IPowerSignals power) : ISystemSignals
{
    public IDisposable Subscribe(Action networkChanged, Action<PowerTransition> powerChanged) =>
        new Subscription(power, networkChanged, powerChanged);

    public NetworkReachability ReadNetwork()
    {
        try
        {
            var type = Type.GetTypeFromCLSID(NetworkListManagerId, throwOnError: true);
            if (type is null || Activator.CreateInstance(type) is not INetworkListManager manager)
            {
                return default;
            }

            try
            {
                return Classify(manager.GetConnectivity());
            }
            finally
            {
                Marshal.ReleaseComObject(manager);
            }
        }
        catch (Exception error) when (error is COMException or InvalidCastException or UnauthorizedAccessException)
        {
            return default;
        }
    }

    internal static NetworkReachability Classify(Connectivity connectivity)
    {
        if (connectivity == Connectivity.Disconnected)
        {
            return new(Reachability.Offline, Reachability.Offline);
        }

        const Connectivity internet = Connectivity.Ipv4Internet | Connectivity.Ipv6Internet;
        const Connectivity local = Connectivity.Ipv4Subnet | Connectivity.Ipv4LocalNetwork
            | Connectivity.Ipv6Subnet | Connectivity.Ipv6LocalNetwork;
        // An Internet route does not establish that LAN services are reachable.
        var lan = (connectivity & local) != 0 ? Reachability.Reachable : Reachability.Unknown;
        var wan = (connectivity & internet) != 0 ? Reachability.Reachable : Reachability.Unknown;
        return new(lan, wan);
    }

    private static readonly Guid NetworkListManagerId = new("DCB00C01-570F-4A9B-8D69-199FDBA5723B");

    // Windows SDK NetListMgr.idl exposes GetConnectivity as dispatch member 7.
    // The adapter uses the OS's current assessment without making network requests.
    [ComImport]
    [Guid("DCB00000-570F-4A9B-8D69-199FDBA5723B")]
    [InterfaceType(ComInterfaceType.InterfaceIsIDispatch)]
    private interface INetworkListManager
    {
        [DispId(7)]
        Connectivity GetConnectivity();
    }

    [Flags]
    internal enum Connectivity
    {
        Disconnected = 0,
        Ipv4Subnet = 0x10,
        Ipv4LocalNetwork = 0x20,
        Ipv4Internet = 0x40,
        Ipv6Subnet = 0x100,
        Ipv6LocalNetwork = 0x200,
        Ipv6Internet = 0x400,
    }

    private sealed class Subscription : IDisposable
    {
        private readonly Action networkChanged;
        private readonly IDisposable powerSubscription;

        internal Subscription(IPowerSignals power, Action networkChanged, Action<PowerTransition> powerChanged)
        {
            this.networkChanged = networkChanged;
            NetworkChange.NetworkAddressChanged += OnAddressChanged;
            try
            {
                NetworkChange.NetworkAvailabilityChanged += OnAvailabilityChanged;
                powerSubscription = power.Subscribe(powerChanged);
            }
            catch
            {
                NetworkChange.NetworkAvailabilityChanged -= OnAvailabilityChanged;
                NetworkChange.NetworkAddressChanged -= OnAddressChanged;
                throw;
            }
        }

        public void Dispose()
        {
            powerSubscription.Dispose();
            NetworkChange.NetworkAvailabilityChanged -= OnAvailabilityChanged;
            NetworkChange.NetworkAddressChanged -= OnAddressChanged;
        }

        private void OnAddressChanged(object? sender, EventArgs args) => networkChanged();

        private void OnAvailabilityChanged(object? sender, NetworkAvailabilityEventArgs args) => networkChanged();

    }
}
