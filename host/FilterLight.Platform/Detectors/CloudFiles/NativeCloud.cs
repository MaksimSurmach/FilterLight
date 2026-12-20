using System;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace FilterLight.Platform.Detectors.CloudFiles;

// Windows SDK 10.0.26100 cfapi.h, x64. Keep private native layouts out of observations.
internal static unsafe partial class NativeCloud
{
    [StructLayout(LayoutKind.Sequential)]
    internal struct Registration
    {
        internal uint Size;
        internal char* Name;
        internal char* Version;
        internal byte* Identity;
        internal uint Length;
        internal byte* FileIdentity;
        internal uint FileLength;
        internal Guid Provider;
    }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Policies
    {
        internal uint Size, Hydration, Population, InSync, HardLinks, Management;
    }
    [StructLayout(LayoutKind.Sequential)]
    internal struct RootInfo
    {
        internal long Id;
        internal uint Hydration, Population, InSync, HardLinks, Status;
        internal fixed char Name[256];
        internal fixed char Version[256];
        internal uint Length;
        internal fixed byte Identity[65536];
    }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Placeholder
    {
        internal long OnDisk, Validated, Modified, Properties;
        internal uint Pin, InSync;
        internal long FileId, RootId;
        internal uint Length;
        internal fixed byte Identity[4096];
    }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Entry
    {
        internal int Kind;
        internal nint Callback;
    }
    [StructLayout(LayoutKind.Sequential)]
    internal struct ProcessInfo
    {
        internal uint Size, Pid;
        internal char* Image;
    }
    [StructLayout(LayoutKind.Sequential)]
    internal struct CallbackInfo
    {
        internal uint Size;
        internal long Connection;
        internal nint Context, VolumeGuid, VolumeDos;
        internal uint Serial;
        internal long RootId;
        internal byte* RootIdentity;
        internal uint RootLength;
        internal long FileId, FileSize;
        internal byte* FileIdentity;
        internal uint FileLength;
        internal char* Path;
        internal long TransferKey;
        internal byte Priority;
        internal nint Correlation;
        internal ProcessInfo* Process;
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    internal delegate void Open(CallbackInfo* info, nint parameters);

    [LibraryImport("cldapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial int CfRegisterSyncRoot(string path, Registration* registration, Policies* policies, uint flags);
    [LibraryImport("cldapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial int CfUnregisterSyncRoot(string path);
    [LibraryImport("cldapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial int CfGetSyncRootInfoByPath(string path, uint infoClass, RootInfo* result, uint length, out uint returned);
    [LibraryImport("cldapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    internal static partial int CfConnectSyncRoot(string path, Entry* table, nint context, uint flags, out long connection);
    [LibraryImport("cldapi.dll")]
    internal static partial int CfDisconnectSyncRoot(long connection);
    [LibraryImport("cldapi.dll")]
    internal static partial int CfGetPlaceholderInfo(SafeFileHandle file, uint infoClass, Placeholder* result, uint length, out uint returned);
    [LibraryImport("cldapi.dll")]
    internal static partial int CfConvertToPlaceholder(SafeFileHandle file, byte* identity, uint length, uint flags, nint usn, nint overlapped);
}
