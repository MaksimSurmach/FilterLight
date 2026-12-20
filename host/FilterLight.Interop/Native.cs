using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace FilterLight.Interop;

public enum CoreStatus
{
    Ok, Invalid, TooLarge, Busy, Stopping, Faulted, TimedOut, Evicted, ProtocolErrors, CallbackFailed, CallbackStalled
}

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct HostVTable(nint Receive);

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct Created(nint Handle, CoreStatus Status);

[UnmanagedFunctionPointer(CallingConvention.Cdecl)]
internal delegate int ReceivePacket(nint context, nint address, nuint length);

internal static partial class Native
{
    private const string Library = "filterlight_core";
    [LibraryImport(Library, EntryPoint = "fl_abi_version")]
    internal static partial uint Version();
    [LibraryImport(Library, EntryPoint = "fl_core_create")]
    internal static partial Created Create(HostVTable table, nint context);
    [LibraryImport(Library, EntryPoint = "fl_core_try_push")]
    internal static partial CoreStatus Push(CoreHandle handle, ReadOnlySpan<byte> bytes, nuint length);
    [LibraryImport(Library, EntryPoint = "fl_core_call")]
    internal static partial CoreStatus Call(CoreHandle handle, ReadOnlySpan<byte> bytes, nuint length);
    [LibraryImport(Library, EntryPoint = "fl_core_shutdown")]
    internal static partial CoreStatus Shutdown(CoreHandle handle, uint milliseconds);
    [LibraryImport(Library, EntryPoint = "fl_core_status")]
    internal static partial CoreStatus Status(CoreHandle handle);
    [LibraryImport(Library, EntryPoint = "fl_core_destroy")]
    internal static partial CoreStatus Destroy(nint handle);
    [LibraryImport(Library, EntryPoint = "fl_free")]
    internal static partial void Free(nint address);
}

internal sealed class CoreHandle : SafeHandleZeroOrMinusOneIsInvalid
{
    private GCHandle context;
    internal CoreHandle(CallbackState state) : base(true)
    {
        context = GCHandle.Alloc(state);
        try
        {
            var created = Native.Create(new HostVTable(Marshal.GetFunctionPointerForDelegate(state.Receive)), GCHandle.ToIntPtr(context));
            if (created.Status != CoreStatus.Ok) throw new CoreException(created.Status);
            SetHandle(created.Handle);
        }
        catch
        {
            context.Free();
            throw;
        }
    }

    protected override bool ReleaseHandle()
    {
        // Release only after successful shutdown. Never unroot a live callback on timeout.
        if (Native.Destroy(handle) != CoreStatus.Ok) return false;
        context.Free();
        return true;
    }
}
