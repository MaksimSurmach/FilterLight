using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Security;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;

namespace FilterLight.Platform.Diagnostics;

public enum EventSeverity
{
    Warning,
    Error,
    Critical,
}

public enum EventWriteResult
{
    Written,
    Skipped,
    Unavailable,
}

public sealed record ProblemEpisode(string Id, string Code, EventSeverity Severity, string Text);

public interface IEventSink
{
    Task<EventWriteResult> WriteAsync(ProblemEpisode episode, CancellationToken ct);
}

/// <summary>Writes to the FilterLight source provisioned in the local Application log.</summary>
public sealed partial class WindowsEventSink : IEventSink
{
    private const string SourceName = "FilterLight";
    private const string SourceKey = @"SYSTEM\CurrentControlSet\Services\EventLog\Application\FilterLight";
    private const ushort ErrorType = 1;

    public Task<EventWriteResult> WriteAsync(ProblemEpisode episode, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(episode);
        ct.ThrowIfCancellationRequested();
        return episode.Severity is EventSeverity.Error or EventSeverity.Critical
            ? Task.Run(() => Write(episode, ct), ct)
            : Task.FromResult(EventWriteResult.Skipped);
    }

    private static EventWriteResult Write(ProblemEpisode episode, CancellationToken ct)
    {
        try
        {
            // The managed WriteEntry API may try to create missing sources. These
            // native calls open and write only, even if provisioning changes
            // between the read-only check and the write.
            using RegistryKey? registration = Registry.LocalMachine.OpenSubKey(SourceKey, writable: false);
            if (registration is null) return EventWriteResult.Unavailable;

            using EventSourceHandle source = RegisterEventSource(null, SourceName);
            if (source.IsInvalid) return EventWriteResult.Unavailable;
            ct.ThrowIfCancellationRequested();

            string message = $"[{episode.Severity}] {episode.Code} ({episode.Id})\r\n{episode.Text}";
            // ReportEvent consumes one pointer to a pinned, null-terminated
            // string during the call. The pointer never outlives that call.
            unsafe
            {
                fixed (char* text = message)
                {
                    nint address = (nint)text;
                    return ReportEvent(source, ErrorType, 0, 0, 0, 1, 0, in address, 0)
                        ? EventWriteResult.Written
                        : EventWriteResult.Unavailable;
                }
            }
        }
        catch (Exception failure) when (failure is SecurityException or IOException or UnauthorizedAccessException)
        {
            return EventWriteResult.Unavailable;
        }
    }

    private sealed class EventSourceHandle() : SafeHandleZeroOrMinusOneIsInvalid(ownsHandle: true)
    {
        protected override bool ReleaseHandle() => DeregisterEventSource(handle);
    }

    [LibraryImport("advapi32.dll", EntryPoint = "RegisterEventSourceW", StringMarshalling = StringMarshalling.Utf16)]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    private static partial EventSourceHandle RegisterEventSource(string? server, string source);

    [LibraryImport("advapi32.dll", EntryPoint = "ReportEventW")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool ReportEvent(EventSourceHandle source, ushort type, ushort category, uint eventId,
        nint userSid, ushort stringCount, uint dataBytes, in nint strings, nint rawData);

    [LibraryImport("advapi32.dll")]
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DeregisterEventSource(nint source);
}
