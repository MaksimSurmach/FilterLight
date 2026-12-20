using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using static FilterLight.Platform.Detectors.CloudFiles.NativeCloud;

namespace FilterLight.Platform.Detectors.CloudFiles;

internal sealed unsafe class RootConnection : IDisposable
{
    private readonly Open callback;
    private readonly uint hostPid;
    private readonly Action<CloudNotification> receive;
    private readonly Action failure;
    private readonly Entry[] entries;
    private readonly (string Drive, string Device)[] imagePaths;
    private readonly long connection;
    private GCHandle lifetime;
    private readonly object gate = new();
    private int inFlight;

    internal RootConnection(CloudRoot root, uint hostPid, Action<CloudNotification> receive, Action failure)
    {
        this.hostPid = hostPid;
        this.receive = receive;
        this.failure = failure;
        imagePaths = CloudImagePaths.ReadMappings();
        callback = OnOpen;
        entries = GC.AllocateArray<Entry>(2, pinned: true);
        entries[0] = new Entry { Kind = 5, Callback = Marshal.GetFunctionPointerForDelegate(callback) };
        entries[1] = new Entry { Kind = -1 };
        lifetime = GCHandle.Alloc(this);
        try
        {
            fixed (Entry* table = entries)
            {
                // REQUIRE_PROCESS_INFO | REQUIRE_FULL_FILE_PATH
                WindowsCloudApi.Check(CfConnectSyncRoot(root.DirectoryPath, table, 0, 6, out connection));
            }
        }
        catch { lifetime.Free(); throw; }
    }

    private void OnOpen(CallbackInfo* info, nint parameters)
    {
        lock (gate) inFlight++;
        try
        {
            if (info == null || info->Size < sizeof(CallbackInfo) || info->Path == null) throw new IOException("Incomplete Cloud Files callback.");
            var process = info->Process;
            uint? pid = null;
            string? image = null;
            if (process != null && process->Size >= sizeof(ProcessInfo))
            {
                pid = process->Pid;
                if (pid == Environment.ProcessId || pid == hostPid) return;
                if (process->Image != null) image = CloudImagePaths.Project(new string(process->Image), imagePaths);
            }
            receive(new(info->FileId, pid, image, new string(info->Path), DateTimeOffset.UtcNow));
        }
        catch (Exception) { failure(); }
        finally
        {
            lock (gate) { inFlight--; Monitor.PulseAll(gate); }
        }
    }

    public void Dispose()
    {
        if (!lifetime.IsAllocated) return;
        // A failed disconnect preserves the callback roots for a retry. The native call
        // can deliver final callbacks, so the drain gate must not be held across it.
        WindowsCloudApi.Check(CfDisconnectSyncRoot(connection));
        lock (gate)
        {
            while (inFlight > 0) Monitor.Wait(gate);
            lifetime.Free();
        }
    }
}
