using System.Runtime.InteropServices;
using LedDrop.Core;
using Microsoft.Win32.SafeHandles;

namespace LedDrop.Detectors;

/// <summary>
/// Fallback without Cloud Files: hold an RWH oplock on each plain beacon (filters A/B).
/// When anybody else opens the file, Windows breaks the oplock and tells us the opener's
/// access and share mode. No admin, no driver, works since Windows 7 (FSCTL_REQUEST_OPLOCK).
/// Downsides: no PID; while the game keeps the file open (~0.4 s) the oplock cannot be
/// re-acquired, so a second open of the same tier in that window is not seen; the opener
/// waits until we acknowledge the break (we close the handle first thing).
/// </summary>
public sealed unsafe class OplockDetector : IDetector
{
    public string Id => "oplock";
    public string Title => "Oplock на обычных файлах (A/B), запасной";
    public string Status { get; private set; } = "остановлен";
    public bool Running { get; private set; }

    const uint GENERIC_READ = 0x80000000;
    const uint FILE_SHARE_ALL = 0x7;
    const uint OPEN_EXISTING = 3;
    const uint FILE_FLAG_OVERLAPPED = 0x40000000;
    const uint FSCTL_REQUEST_OPLOCK = 0x00090240;
    const int ERROR_IO_PENDING = 997;
    const uint OPLOCK_RWH = 0x1 | 0x2 | 0x4;
    const uint REQUEST_OPLOCK_INPUT_FLAG_REQUEST = 0x1;
    const uint REQUEST_OPLOCK_OUTPUT_FLAG_MODES_PROVIDED = 0x2;

    [StructLayout(LayoutKind.Sequential)]
    struct InBuf { public ushort Version, Length; public uint Level, Flags; }

    [StructLayout(LayoutKind.Sequential)]
    struct OutBuf { public ushort Version, Length; public uint Original, New, Flags, AccessMode; public ushort ShareMode; }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr sa, uint disp, uint flags, IntPtr tmpl);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DeviceIoControl(SafeFileHandle h, uint code, void* inBuf, int inLen, void* outBuf, int outLen, out int ret, NativeOverlapped* ov);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CancelIoEx(SafeFileHandle h, NativeOverlapped* ov);

    CancellationTokenSource? _cts;
    readonly List<Thread> _threads = new();

    public void Start()
    {
        if (Running) return;
        _cts = new CancellationTokenSource();
        int n = 0;
        foreach (var g in Game.All)
            foreach (var t in Beacons.Tiers)
            {
                var path = Path.Combine(g.PlainDir, t.Id + ".wav");
                if (!File.Exists(path)) continue;
                var ct = _cts.Token;
                var th = new Thread(() => Watch(g, t, path, ct)) { IsBackground = true, Priority = ThreadPriority.AboveNormal, Name = "oplock " + path };
                th.Start(); _threads.Add(th); n++;
            }
        Running = true;
        Status = n == 0 ? "нет файлов plain (нажми «Установить»)" : $"держу oplock на {n} файлах plain";
        Bus.Info(Id, Status);
    }

    void Watch(Game g, Beacons.Tier t, string path, CancellationToken ct)
    {
        var inb = (InBuf*)NativeMemory.AllocZeroed((nuint)sizeof(InBuf));
        var outb = (OutBuf*)NativeMemory.AllocZeroed((nuint)sizeof(OutBuf));
        var ov = (NativeOverlapped*)NativeMemory.AllocZeroed((nuint)sizeof(NativeOverlapped));
        using var evt = new ManualResetEvent(false);
        bool waitingLogged = false;
        try
        {
            while (!ct.IsCancellationRequested)
            {
                using var h = CreateFileW(path, GENERIC_READ, FILE_SHARE_ALL, IntPtr.Zero, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, IntPtr.Zero);
                if (h.IsInvalid) { ct.WaitHandle.WaitOne(1000); continue; }

                *inb = new InBuf { Version = 1, Length = (ushort)sizeof(InBuf), Level = OPLOCK_RWH, Flags = REQUEST_OPLOCK_INPUT_FLAG_REQUEST };
                *outb = new OutBuf { Version = 1, Length = (ushort)sizeof(OutBuf) };
                *ov = default;
                evt.Reset();
                ov->EventHandle = evt.SafeWaitHandle.DangerousGetHandle();

                bool ok = DeviceIoControl(h, FSCTL_REQUEST_OPLOCK, inb, sizeof(InBuf), outb, sizeof(OutBuf), out _, ov);
                int err = Marshal.GetLastWin32Error();
                if (ok || err != ERROR_IO_PENDING)
                {
                    // Not granted: someone (the game) still has the file open. Retry shortly.
                    if (!waitingLogged && err != 300) { Bus.Info(Id, $"{g.Name} {t.Id}: oplock не дали, ошибка {err}"); waitingLogged = true; }
                    h.Dispose();
                    ct.WaitHandle.WaitOne(20);
                    continue;
                }
                waitingLogged = false;

                int which = WaitHandle.WaitAny(new WaitHandle[] { evt, ct.WaitHandle });
                if (which == 1) { CancelIoEx(h, ov); evt.WaitOne(1000); break; }

                var when = DateTime.Now;
                var o = *outb;
                h.Dispose(); // acknowledges the break: let the opener go first, log afterwards

                bool modes = (o.Flags & REQUEST_OPLOCK_OUTPUT_FLAG_MODES_PROVIDED) != 0;
                string share = modes ? ShareText(o.ShareMode) : "?";
                // The game plays a sound with share=Read; the load-time probe uses ReadWrite,Delete.
                string kind = !modes ? "открытие" : o.ShareMode == 1 ? "открытие на проигрывание" : "проба (не звук)";
                var poe = Game.RunningPoe().FirstOrDefault(p => p.game == g);
                Bus.Publish(new DropEvent(when, Id, g.Name, t.Id, path, poe.pid,
                    poe.pid > 0 ? poe.name + " (по имени, не точно)" : "?",
                    modes ? $"{kind}: access=0x{o.AccessMode:X} share={share} oplock {LevelText(o.Original)}→{LevelText(o.New)}" : $"открытие файла (oplock {LevelText(o.Original)}→{LevelText(o.New)})",
                    IsContext: modes && o.ShareMode != 1));
            }
        }
        catch (Exception ex) { Bus.Info(Id, $"{g.Name} {t.Id}: {ex.Message}"); }
        finally
        {
            NativeMemory.Free(inb); NativeMemory.Free(outb); NativeMemory.Free(ov);
        }
    }

    static string ShareText(ushort s) => s == 0 ? "None" : string.Join(",",
        new[] { (1, "Read"), (2, "Write"), (4, "Delete") }.Where(x => (s & x.Item1) != 0).Select(x => x.Item2));

    static string LevelText(uint l) => l == 0 ? "-" :
        ((l & 1) != 0 ? "R" : "") + ((l & 4) != 0 ? "W" : "") + ((l & 2) != 0 ? "H" : "");

    public void Stop()
    {
        _cts?.Cancel();
        foreach (var t in _threads) t.Join(2000);
        _threads.Clear();
        _cts = null;
        Running = false;
        Status = "остановлен";
    }

    public void Dispose() => Stop();
}
