using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32.SafeHandles;

namespace FilterLight.Platform.Detectors.Oplock;

internal static partial class NativeMethods
{
    [LibraryImport("kernel32.dll", EntryPoint = "CreateFileW", StringMarshalling = StringMarshalling.Utf16, SetLastError = true)]
    internal static partial SafeFileHandle Open(string path, uint access, uint sharing, nint security, uint disposition, uint flags, nint template);
    [StructLayout(LayoutKind.Sequential)]
    internal struct Input
    {
        internal ushort Version, Length;
        internal uint Level, Flags;
    }
    [StructLayout(LayoutKind.Sequential)]
    internal struct Output
    {
        internal ushort Version, Length;
        internal uint Original, Current, Flags, Access;
        internal ushort Share;
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    internal static unsafe partial int DeviceIoControl(SafeFileHandle file, uint operation, Input* input, int inputSize, Output* output, int outputSize, out uint returned, NativeOverlapped* overlapped);
    [LibraryImport("kernel32.dll", SetLastError = true)]
    internal static unsafe partial int CancelIoEx(SafeFileHandle file, NativeOverlapped* overlapped);
    [LibraryImport("kernel32.dll", SetLastError = true)]
    internal static unsafe partial int GetOverlappedResult(SafeFileHandle file, NativeOverlapped* overlapped, out uint transferred, int wait);
}

internal interface IPendingOplock : IDisposable
{
    bool Signalled { get; }
    int Request();
    void Wait(CancellationToken cancellation);
    int Cancel();
    void TryAcknowledgeBreak();
    Completion Observe();
}

internal readonly record struct Completion(int Error, uint? Access = null, ushort? Share = null);

internal sealed class WindowsOplock : IPendingOplock
{
    private readonly SafeFileHandle file;
    private readonly ManualResetEvent signal;
    private readonly WaitHandle[] handles;
    private readonly nint memory;
    private readonly Lock completionGate = new();
    private Completion? completed;
    private bool pending;
    private bool disposed;

    [StructLayout(LayoutKind.Sequential)]
    private struct Storage
    {
        internal NativeOverlapped Overlapped;
        internal NativeMethods.Input Input;
        internal NativeMethods.Output Output;
    }

    // The generation adapter supplies only its own plain-file directory and exact file name.
    internal unsafe WindowsOplock(string root, string name, CancellationToken stop)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        if (!Path.IsPathFullyQualified(root) || Path.GetFileName(name) != name || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 ||
            !name.EndsWith(".wav", StringComparison.OrdinalIgnoreCase)) throw new ArgumentException("Expected an owned WAV file.", nameof(name));
        var path = Path.Combine(root, name);
        if ((File.GetAttributes(root) & FileAttributes.ReparsePoint) != 0 || (File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0)
            throw new IOException("Unexpected redirection of a plain sound file.");
        // File.OpenHandle with Asynchronous binds the handle to the CLR completion port.
        // Our manually owned OVERLAPPED must only signal its private event.
        file = NativeMethods.Open(path, 0x80000000, 7, 0, 3, 0x40000000, 0);
        if (file.IsInvalid)
        {
            var error = Marshal.GetLastPInvokeError();
            file.Dispose();
            throw new IOException("Unable to open the owned file.", error);
        }
        try
        {
            signal = new ManualResetEvent(false);
            handles = [signal, stop.WaitHandle];
            // One stable allocation lasts through the final result, even if shutdown has timed out.
            memory = (nint)NativeMemory.AllocZeroed((nuint)sizeof(Storage));
            var buffer = (Storage*)memory;
            buffer->Overlapped.EventHandle = signal.SafeWaitHandle.DangerousGetHandle();
            buffer->Input = new NativeMethods.Input { Version = 1, Length = (ushort)sizeof(NativeMethods.Input), Level = 7, Flags = 1 };
            buffer->Output = new NativeMethods.Output { Version = 1, Length = (ushort)sizeof(NativeMethods.Output) };
        }
        catch
        {
            signal?.Dispose();
            file.Dispose();
            throw;
        }
    }

    public bool Signalled => signal.WaitOne(0);
    public unsafe int Request()
    {
        ObjectDisposedException.ThrowIf(disposed, this);
        var buffer = (Storage*)memory;
        const uint requestOplock = 0x00090240;
        var ok = NativeMethods.DeviceIoControl(file, requestOplock, &buffer->Input, sizeof(NativeMethods.Input), &buffer->Output, sizeof(NativeMethods.Output), out _, &buffer->Overlapped);
        var error = ok == 0 ? Marshal.GetLastPInvokeError() : 0;
        pending = error is 997 or 0;
        return pending ? 0 : error;
    }
    public void Wait(CancellationToken cancellation)
    {
        if (!cancellation.IsCancellationRequested) WaitHandle.WaitAny(handles);
    }
    public unsafe int Cancel()
    {
        lock (completionGate)
        {
            if (completed.HasValue) return 1168; // ERROR_NOT_FOUND, already acknowledged.
            var buffer = (Storage*)memory;
            return NativeMethods.CancelIoEx(file, &buffer->Overlapped) == 0 ? Marshal.GetLastPInvokeError() : 0;
        }
    }

    public void TryAcknowledgeBreak()
    {
        // The supervisor retries busy or incomplete operations on the next tick.
        // The worker still owns the event and native storage until it returns.
        if (!completionGate.TryEnter()) return;
        try { _ = ReadCompletion(); }
        finally { completionGate.Exit(); }
    }

    public Completion Observe()
    {
        // No file reference or completion lock is held across a blocking wait.
        signal.WaitOne();
        lock (completionGate) return ReadCompletion();
    }

    // Both paths serialize the terminal read and close. A late worker must
    // never call a native API with a handle that Windows may have recycled.
    private unsafe Completion ReadCompletion()
    {
        if (completed is { } result) return result;
        var buffer = (Storage*)memory;
        var ok = NativeMethods.GetOverlappedResult(file, &buffer->Overlapped, out _, 0);
        var error = ok == 0 ? Marshal.GetLastPInvokeError() : 0;
        if (error == 996) return new(error);
        pending = false;
        // Closing the handle acknowledges the break before any downstream activity.
        file.Dispose();
        var output = buffer->Output;
        completed = error == 0 && (output.Flags & 2) != 0 ? new Completion(0, output.Access, output.Share) : new Completion(error);
        return completed.Value;
    }
    public unsafe void Dispose()
    {
        if (disposed) return;
        if (pending) throw new InvalidOperationException("The operating system still owns the request.");
        disposed = true;
        file.Dispose();
        signal.Dispose();
        NativeMemory.Free((void*)memory);
    }
}
