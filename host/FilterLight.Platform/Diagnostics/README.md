# Windows notification delivery

The host reads the foreground window, its owning process creation time and its
visible frame. The core compares the PID and creation time with its verified
game session. Fullscreen means the visible frame covers the selected monitor's
entire bounds. The measurement uses DWM and window-manager metadata.
[Visible frame coordinates](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowrect),
[Monitor coordinates](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-monitorinfo)

The core keeps active problems in the application and tray and routes one
Windows Event Log entry for an Error or Critical episode. When fullscreen
deferral is enabled, the core waits five seconds after leaving a fullscreen
game before allowing a single modal for the Critical episodes that remain
active. The host can present that summary in the live UI or use its native
emergency dialog when the UI is unavailable.

## Deployment

Provision the local **FilterLight** source under the **Application** event log
during installation or managed deployment. Use the standard generic message
resource that renders the insertion string for event ID 0. For a manually
managed installation, an administrator can provision the source with
`New-EventLog -LogName Application -Source FilterLight` in Windows PowerShell
before starting FilterLight. Normal use runs as a standard user.

The runtime reads the provisioned source and uses the documented Windows
Event Log open/write APIs. A missing source, denied access or failed write
raises the `host.event_log_unavailable` warning in the application. This
warning stays in the internal notification list and tray. A successful write
clears the warning. No event log warning can trigger a recursive write.
[Event source registration](https://learn.microsoft.com/en-us/windows/win32/eventlog/event-sources),
[Write API](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-reporteventw),
[Managed API automatic registration](https://learn.microsoft.com/en-us/dotnet/api/system.diagnostics.eventlog.writeentry?view=net-10.0)

The window and Event Log verification uses synthetic observations and an
in-memory event sink. A real fullscreen game and provisioned Event Log
source require a separate manual Windows verification.
