using LedDrop.Core;
using Microsoft.Diagnostics.Tracing.Parsers;
using Microsoft.Diagnostics.Tracing.Session;

namespace LedDrop.Detectors;

/// <summary>
/// Passive kernel ETW trace of file opens (FileIO Create). Sees any process opening anything under
/// a "\LedDrop\" folder — plain files, Cloud Files and ProjFS alike. Requires running as administrator.
/// </summary>
public sealed class EtwDetector : IDetector
{
    public string Id => "etw";
    public string Title => "ETW file open (админ)";
    public string Status { get; private set; } = "остановлен";
    public bool Running { get; private set; }

    TraceEventSession? _session;
    Thread? _thread;

    public static bool IsElevated => TraceEventSession.IsElevated() == true;

    public void Start()
    {
        if (Running) return;
        if (!IsElevated) { Status = "нужны права администратора (кнопка «Перезапуск от админа»)"; Bus.Info(Id, Status); return; }
        try
        {
            _session = new TraceEventSession(KernelTraceEventParser.KernelSessionName) { StopOnDispose = true };
            _session.EnableKernelProvider(KernelTraceEventParser.Keywords.FileIOInit | KernelTraceEventParser.Keywords.Process);
            _session.Source.Kernel.FileIOCreate += d =>
            {
                var file = d.FileName ?? "";
                if (file.IndexOf(@"\LedDrop\", StringComparison.OrdinalIgnoreCase) < 0 &&
                    file.IndexOf(@"\pipe\LedDrop", StringComparison.OrdinalIgnoreCase) < 0) return;
                if (Bus.ShouldDropSelf(d.ProcessID)) return;
                var (name, path) = ProcInfo.Get(d.ProcessID);
                Bus.Publish(new DropEvent(DateTime.Now, Id, ProcInfo.GameOf(path, file), Beacons.ByFile(file)?.Id ?? "",
                    file, d.ProcessID, name, $"create opts=0x{d.CreateOptions:X} share={d.ShareAccess}"));
            };
            _thread = new Thread(() =>
            {
                try { _session.Source.Process(); }
                catch (Exception ex) { Bus.Info(Id, "ETW: " + ex.Message); }
            }) { IsBackground = true, Name = "etw" };
            _thread.Start();
            Running = true;
            Status = "слушаю открытия файлов в \\LedDrop\\";
        }
        catch (Exception ex) { Status = "ошибка: " + ex.Message; }
        Bus.Info(Id, Status);
    }

    public void Stop()
    {
        try { _session?.Dispose(); } catch { }
        _session = null;
        Running = false;
        Status = "остановлен";
    }

    public void Dispose() => Stop();
}
