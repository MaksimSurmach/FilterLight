using FilterLight.Host.Messages;
using FilterLight.Host.Notifications;
using FilterLight.Platform.Diagnostics;
using FilterLight.Platform.Foreground;

namespace FilterLight.Host.Bootstrap;

internal sealed partial class HostApplication
{
    internal NotificationRouter CreateNotificationRouter(
        IForegroundWindow foreground, IEventSink events, IMessageCatalog catalog) =>
        new(rpc, foreground, events, catalog);
}
