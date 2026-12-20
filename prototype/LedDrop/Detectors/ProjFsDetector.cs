using System.Collections.Concurrent;
using System.Runtime.InteropServices;
using LedDrop.Core;
using Vanara.PInvoke;
using static Vanara.PInvoke.ProjectedFSLib;

namespace LedDrop.Detectors;

/// <summary>
/// Windows Projected File System. LedDrop\projfs is a virtualization root: the beacon files do not
/// exist on disk until someone reads them — then Windows asks us (GetFileData) and we hand over the bytes.
/// Every open of any file under the root is reported to us with the triggering process.
/// Needs the optional Windows feature "Client-ProjFS" (enable once, as admin).
/// </summary>
public sealed class ProjFsDetector : IDetector
{
    public string Id => "projfs";
    public string Title => "ProjFS (projected FS)";
    public string Status { get; private set; } = "остановлен";
    public bool Running { get; private set; }

    public static bool Available => File.Exists(Path.Combine(Environment.SystemDirectory, "ProjectedFSLib.dll"));
    public const string EnableCommand = "Enable-WindowsOptionalFeature -Online -FeatureName Client-ProjFS -NoRestart";

    readonly List<(Game game, PRJ_NAMESPACE_VIRTUALIZATION_CONTEXT ctx)> _roots = new();
    readonly ConcurrentDictionary<Guid, bool> _enumDone = new();
    PRJ_CALLBACKS _callbacks;

    public ProjFsDetector()
    {
        _callbacks = new PRJ_CALLBACKS
        {
            StartDirectoryEnumerationCallback = StartEnum,
            EndDirectoryEnumerationCallback = EndEnum,
            GetDirectoryEnumerationCallback = GetEnum,
            GetPlaceholderInfoCallback = GetPlaceholderInfo,
            GetFileDataCallback = GetFileData,
            NotificationCallback = Notify,
        };
    }

    public void Start()
    {
        if (Running) return;
        if (!Available)
        {
            Status = "компонент Windows ProjFS не включён (кнопка «Включить ProjFS»)";
            Bus.Info(Id, Status);
            return;
        }
        var errs = new List<string>();
        foreach (var g in Game.All.Where(g => Directory.Exists(g.ProjDir)))
        {
            try
            {
                var idFile = Path.Combine(g.LedDir, "projfs.id");
                Guid inst;
                if (File.Exists(idFile)) inst = Guid.Parse(File.ReadAllText(idFile).Trim());
                else
                {
                    inst = Guid.NewGuid();
                    var hrMark = PrjMarkDirectoryAsPlaceholder(g.ProjDir, null!, IntPtr.Zero, ref inst);
                    hrMark.ThrowIfFailed();
                    File.WriteAllText(idFile, inst.ToString());
                }
                var hr = PrjStartVirtualizing(g.ProjDir, ref _callbacks, IntPtr.Zero, IntPtr.Zero, out var ctx);
                hr.ThrowIfFailed();
                _roots.Add((g, ctx));
            }
            catch (Exception ex) { errs.Add($"{g.Name}: {ex.Message}"); }
        }
        Running = _roots.Count > 0;
        Status = Running ? $"слушаю {_roots.Count} папк(и)" + (errs.Count > 0 ? " | " + string.Join("; ", errs) : "")
                         : (errs.Count > 0 ? "ошибка: " + string.Join("; ", errs) : "нет папок — нажми «Установить»");
        Bus.Info(Id, Status);
    }

    static string Name(in PRJ_CALLBACK_DATA d) => d.FilePathName ?? "";

    HRESULT StartEnum(in PRJ_CALLBACK_DATA d, in Guid id) { _enumDone[id] = false; return HRESULT.S_OK; }
    HRESULT EndEnum(in PRJ_CALLBACK_DATA d, in Guid id) { _enumDone.TryRemove(id, out _); return HRESULT.S_OK; }

    HRESULT GetEnum(in PRJ_CALLBACK_DATA d, in Guid id, string search, PRJ_DIR_ENTRY_BUFFER_HANDLE buf)
    {
        if ((d.Flags & PRJ_CALLBACK_DATA_FLAGS.PRJ_CB_DATA_FLAG_ENUM_RESTART_SCAN) != 0) _enumDone[id] = false;
        if (_enumDone.TryGetValue(id, out var done) && done) return HRESULT.S_OK;
        if (Name(d).Length > 0) { _enumDone[id] = true; return HRESULT.S_OK; } // only the root has entries
        foreach (var t in Beacons.Tiers.OrderBy(t => t.Id, StringComparer.OrdinalIgnoreCase))
        {
            var name = t.Id + ".wav";
            if (!string.IsNullOrEmpty(search) && !PrjFileNameMatch(name, search)) continue;
            var info = BasicInfo(t);
            var hr = PrjFillDirEntryBuffer(name, ref info, buf);
            if (hr.Failed) return HRESULT.S_OK; // buffer full; single-shot listing is fine for 4 files
        }
        _enumDone[id] = true;
        return HRESULT.S_OK;
    }

    static PRJ_FILE_BASIC_INFO BasicInfo(Beacons.Tier t)
    {
        var now = DateTime.Now.ToFileTime();
        var ft = new System.Runtime.InteropServices.ComTypes.FILETIME { dwLowDateTime = (int)(now & 0xFFFFFFFF), dwHighDateTime = (int)(now >> 32) };
        return new PRJ_FILE_BASIC_INFO
        {
            IsDirectory = false,
            FileSize = Beacons.Wav(t).Length,
            CreationTime = ft, LastAccessTime = ft, LastWriteTime = ft, ChangeTime = ft,
            FileAttributes = FileFlagsAndAttributes.FILE_ATTRIBUTE_NORMAL,
        };
    }

    HRESULT GetPlaceholderInfo(in PRJ_CALLBACK_DATA d)
    {
        var t = Beacons.ByFile(Name(d));
        if (t == null) return HRESULT.HRESULT_FROM_WIN32(Win32Error.ERROR_FILE_NOT_FOUND);
        var info = new PRJ_PLACEHOLDER_INFO { FileBasicInfo = BasicInfo(t) };
        return PrjWritePlaceholderInfo(d.NamespaceVirtualizationContext, Name(d), ref info, (uint)Marshal.SizeOf<PRJ_PLACEHOLDER_INFO>());
    }

    HRESULT GetFileData(in PRJ_CALLBACK_DATA d, ulong offset, uint length)
    {
        var t = Beacons.ByFile(Name(d));
        Emit(d, $"GetFileData off={offset} len={length} → отдаю байты сами");
        if (t == null) return HRESULT.HRESULT_FROM_WIN32(Win32Error.ERROR_FILE_NOT_FOUND);
        var data = Beacons.Wav(t);
        var buf = PrjAllocateAlignedBuffer(d.NamespaceVirtualizationContext, length);
        if (buf == IntPtr.Zero) return HRESULT.E_OUTOFMEMORY;
        try
        {
            Marshal.Copy(data, (int)offset, buf, (int)length);
            var sid = d.DataStreamId;
            return PrjWriteFileData(d.NamespaceVirtualizationContext, ref sid, buf, offset, length);
        }
        finally { PrjFreeAlignedBuffer(buf); }
    }

    HRESULT Notify(in PRJ_CALLBACK_DATA d, bool isDirectory, PRJ_NOTIFICATION n, string dest, in PRJ_NOTIFICATION_PARAMETERS p)
    {
        if (!isDirectory) Emit(d, n.ToString().Replace("PRJ_NOTIFICATION_", "").ToLowerInvariant());
        return HRESULT.S_OK;
    }

    void Emit(in PRJ_CALLBACK_DATA d, string detail)
    {
        var pid = (int)d.TriggeringProcessId;
        if (Bus.ShouldDropSelf(pid)) return;
        var img = d.TriggeringProcessImageFileName ?? "";
        var ctxHandle = d.NamespaceVirtualizationContext.DangerousGetHandle();
        var root = _roots.FirstOrDefault(r => r.ctx.DangerousGetHandle() == ctxHandle);
        var file = root.game != null ? Path.Combine(root.game.ProjDir, Name(d)) : Name(d);
        var game = root.game?.Name ?? ProcInfo.GameOf(img, file);
        Bus.Publish(new DropEvent(DateTime.Now, Id, game, Beacons.ByFile(Name(d))?.Id ?? "", file, pid,
            Path.GetFileNameWithoutExtension(img), detail));
    }

    public void Stop()
    {
        foreach (var r in _roots) { try { PrjStopVirtualizing(r.ctx); } catch { } }
        _roots.Clear();
        Running = false;
        Status = "остановлен";
    }

    public void Dispose() => Stop();
}
