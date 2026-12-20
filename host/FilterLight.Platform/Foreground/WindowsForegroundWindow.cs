using System;
using System.Drawing;
using System.Runtime.InteropServices;
using System.Threading;
using FilterLight.Platform.Processes;

namespace FilterLight.Platform.Foreground;

public sealed record ForegroundFact(uint Pid, DateTimeOffset ProcessStartTime, bool Fullscreen);

public interface IForegroundWindow
{
    ForegroundFact? Read(CancellationToken cancellationToken);
}

public sealed partial class WindowsForegroundWindow : IForegroundWindow
{
    private const uint ExtendedFrameBounds = 9;
    private static readonly nint PerMonitorAwareV2 = new(-4);

    public ForegroundFact? Read(CancellationToken cancellationToken)
    {
        cancellationToken.ThrowIfCancellationRequested();
        nint window = GetForegroundWindow();
        if (window == 0 || !IsWindowVisible(window) || IsIconic(window) ||
            GetWindowThreadProcessId(window, out uint pid) == 0 || pid == 0)
        {
            return null;
        }

        ProcessFact? process;
        try
        {
            process = WindowsProcessQuery.Lookup(pid, cancellationToken);
        }
        catch (ProcessFactsException)
        {
            // Access or process exit left no identity that the core can verify.
            return null;
        }

        if (process is null) return null;
        // A geometry failure leaves a verified foreground game's fullscreen state
        // uncertain. Conservatively allow the core to defer disruptive UI.
        bool fullscreen = CoversMonitor(window) ?? true;
        if (GetForegroundWindow() != window || GetWindowThreadProcessId(window, out uint currentPid) == 0 || currentPid != pid)
        {
            return null;
        }

        return new ForegroundFact(pid, process.ProcessStartTime, fullscreen);
    }

    private static bool? CoversMonitor(nint window)
    {
        // DWM visible frame coordinates are physical. Query the monitor in
        // the same DPI context even when this runs off the WinForms thread.
        nint previous = SetThreadDpiAwarenessContext(PerMonitorAwareV2);
        if (previous == 0) return null;

        try
        {
            nint monitor = MonitorFromWindow(window, 0);
            var info = new MonitorInfo { Size = Marshal.SizeOf<MonitorInfo>() };
            if (monitor == 0 || !GetMonitorInfo(monitor, ref info) ||
                DwmGetWindowAttribute(window, ExtendedFrameBounds, out NativeRect bounds, Marshal.SizeOf<NativeRect>()) != 0)
            {
                return null;
            }

            return CoversMonitor(bounds.ToRectangle(), info.Monitor.ToRectangle());
        }
        finally
        {
            SetThreadDpiAwarenessContext(previous);
        }
    }

    internal static bool CoversMonitor(Rectangle frame, Rectangle monitor) =>
        frame.Width > 0 && frame.Height > 0 && monitor.Width > 0 && monitor.Height > 0 &&
        frame.Left <= monitor.Left && frame.Top <= monitor.Top &&
        frame.Right >= monitor.Right && frame.Bottom >= monitor.Bottom;

    [StructLayout(LayoutKind.Sequential)]
    private struct NativeRect
    {
        internal int Left;
        internal int Top;
        internal int Right;
        internal int Bottom;

        internal readonly Rectangle ToRectangle() => Rectangle.FromLTRB(Left, Top, Right, Bottom);
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct MonitorInfo
    {
        internal int Size;
        internal NativeRect Monitor;
        internal NativeRect Work;
        internal uint Flags;
    }

    [LibraryImport("user32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial nint GetForegroundWindow();

    [LibraryImport("user32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial uint GetWindowThreadProcessId(nint window, out uint pid);

    [LibraryImport("user32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool IsWindowVisible(nint window);

    [LibraryImport("user32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool IsIconic(nint window);

    [LibraryImport("user32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial nint MonitorFromWindow(nint window, uint flags);

    [LibraryImport("user32.dll", EntryPoint = "GetMonitorInfoW")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetMonitorInfo(nint monitor, ref MonitorInfo info);

    [LibraryImport("user32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial nint SetThreadDpiAwarenessContext(nint context);

    [LibraryImport("dwmapi.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial int DwmGetWindowAttribute(nint window, uint attribute, out NativeRect bounds, int size);
}
