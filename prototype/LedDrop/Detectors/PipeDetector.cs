using System.IO.Pipes;
using System.Runtime.InteropServices;
using LedDrop.Core;

namespace LedDrop.Detectors;

/// <summary>
/// The filter points CustomAlertSound at \\.\pipe\LedDrop-poeX-tN.wav. If the game opens it,
/// we learn who connected and stream the WAV bytes back. Expected to fail (FMOD wants file size/seek),
/// but it is cheap to check.
/// </summary>
public sealed class PipeDetector : IDetector
{
    public string Id => "pipe";
    public string Title => "Named pipe вместо файла";
    public string Status { get; private set; } = "остановлен";
    public bool Running { get; private set; }

    CancellationTokenSource? _cts;
    const int InstancesPerName = 3;

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetNamedPipeClientProcessId(IntPtr pipe, out uint clientProcessId);

    public void Start()
    {
        if (Running) return;
        _cts = new CancellationTokenSource();
        int n = 0;
        foreach (var g in Game.All)
            foreach (var t in Beacons.Tiers)
                for (int i = 0; i < InstancesPerName; i++) { _ = Serve(g, t, _cts.Token); n++; }
        Running = true;
        Status = $"жду подключений к {Game.All.Length * Beacons.Tiers.Length} пайпам";
        Bus.Info(Id, Status);
    }

    async Task Serve(Game g, Beacons.Tier t, CancellationToken ct)
    {
        var name = g.PipeName(t.Id);
        while (!ct.IsCancellationRequested)
        {
            try
            {
                using var server = new NamedPipeServerStream(name, PipeDirection.Out,
                    NamedPipeServerStream.MaxAllowedServerInstances, PipeTransmissionMode.Byte, PipeOptions.Asynchronous);
                await server.WaitForConnectionAsync(ct);
                GetNamedPipeClientProcessId(server.SafePipeHandle.DangerousGetHandle(), out var pid);
                var (proc, path) = ProcInfo.Get((int)pid);
                if (!Bus.ShouldDropSelf((int)pid))
                    Bus.Publish(new DropEvent(DateTime.Now, Id, g.Name, t.Id, @"\\.\pipe\" + name, (int)pid, proc, "connect → пишу WAV"));
                try { await server.WriteAsync(Beacons.Wav(t), ct); server.WaitForPipeDrain(); }
                catch (Exception ex) { Bus.Info(Id, $"{name}: запись оборвалась: {ex.Message}"); }
            }
            catch (OperationCanceledException) { return; }
            catch (Exception ex) { Bus.Info(Id, $"{name}: {ex.Message}"); await Task.Delay(1000, ct).ContinueWith(_ => { }); }
        }
    }

    public void Stop()
    {
        _cts?.Cancel();
        _cts = null;
        Running = false;
        Status = "остановлен";
    }

    public void Dispose() => Stop();
}
