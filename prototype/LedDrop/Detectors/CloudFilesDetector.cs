using System.Runtime.InteropServices;
using System.Text;
using LedDrop.Core;
using Vanara.PInvoke;
using static Vanara.PInvoke.CldApi;

namespace LedDrop.Detectors;

/// <summary>
/// Windows Cloud Files API (the OneDrive placeholder engine). No admin, no extra install.
/// Beacon files in LedDrop\cloudfiles become placeholders of our sync root; Windows calls us
/// on every open/close (with the opening process), and on FETCH_DATA when a dehydrated file is read.
/// "Dehydrate" mode empties the file after each close so the next read asks us for the bytes.
/// </summary>
public sealed class CloudFilesDetector : IDetector
{
    static readonly Guid ProviderId = new("5c1b6a5e-8f43-4d1e-9d3e-1edd0b0a7e01");

    public string Id => "cloudfiles";
    public string Title => "Cloud Files (cfapi)";
    public string Status { get; private set; } = "остановлен";
    public bool Running { get; private set; }
    public bool DehydrateAfterUse { get; set; }

    readonly List<(Game game, string root, CF_CONNECTION_KEY key)> _conns = new();
    readonly CF_CALLBACK_REGISTRATION[] _table;
    readonly CF_CALLBACK _onOpen, _onClose, _onFetch, _onCancel;

    public CloudFilesDetector()
    {
        _onOpen = OnOpen; _onClose = OnClose; _onFetch = OnFetch; _onCancel = (in CF_CALLBACK_INFO i, in CF_CALLBACK_PARAMETERS p) => { };
        _table = new[]
        {
            new CF_CALLBACK_REGISTRATION { Type = CF_CALLBACK_TYPE.CF_CALLBACK_TYPE_FETCH_DATA, Callback = _onFetch },
            new CF_CALLBACK_REGISTRATION { Type = CF_CALLBACK_TYPE.CF_CALLBACK_TYPE_CANCEL_FETCH_DATA, Callback = _onCancel },
            new CF_CALLBACK_REGISTRATION { Type = CF_CALLBACK_TYPE.CF_CALLBACK_TYPE_NOTIFY_FILE_OPEN_COMPLETION, Callback = _onOpen },
            new CF_CALLBACK_REGISTRATION { Type = CF_CALLBACK_TYPE.CF_CALLBACK_TYPE_NOTIFY_FILE_CLOSE_COMPLETION, Callback = _onClose },
            CF_CALLBACK_REGISTRATION.CF_CALLBACK_REGISTRATION_END,
        };
    }

    public void Start()
    {
        if (Running) return;
        var errors = new StringBuilder();
        foreach (var g in Game.All.Where(g => Directory.Exists(g.CloudDir)))
        {
            try
            {
                Register(g.CloudDir);
                var hr = CfConnectSyncRoot(g.CloudDir, _table, IntPtr.Zero,
                    CF_CONNECT_FLAGS.CF_CONNECT_FLAG_REQUIRE_PROCESS_INFO | CF_CONNECT_FLAGS.CF_CONNECT_FLAG_REQUIRE_FULL_FILE_PATH,
                    out var key);
                hr.ThrowIfFailed();
                _conns.Add((g, g.CloudDir, key));
                foreach (var t in Beacons.Tiers) ConvertToPlaceholder(Path.Combine(g.CloudDir, t.Id + ".wav"), t);
            }
            catch (Exception ex) { errors.Append($"{g.Name}: {ex.Message}; "); }
        }
        Running = _conns.Count > 0;
        Status = Running ? $"слушаю {_conns.Count} папк(и)" + (errors.Length > 0 ? " | " + errors : "")
                         : (errors.Length > 0 ? "ошибка: " + errors : "нет папок — нажми «Установить»");
        Bus.Info(Id, Status);
    }

    static void Register(string root)
    {
        var identity = Encoding.UTF8.GetBytes("LedDrop");
        var idPtr = Marshal.AllocHGlobal(identity.Length);
        try
        {
            Marshal.Copy(identity, 0, idPtr, identity.Length);
            var reg = new CF_SYNC_REGISTRATION
            {
                StructSize = (uint)Marshal.SizeOf<CF_SYNC_REGISTRATION>(),
                ProviderName = "LedDrop",
                ProviderVersion = "0.1",
                SyncRootIdentity = idPtr,
                SyncRootIdentityLength = (uint)identity.Length,
                ProviderId = ProviderId,
            };
            var pol = new CF_SYNC_POLICIES
            {
                StructSize = (uint)Marshal.SizeOf<CF_SYNC_POLICIES>(),
                Hydration = new CF_HYDRATION_POLICY { Primary = CF_HYDRATION_POLICY_PRIMARY.CF_HYDRATION_POLICY_FULL },
                Population = new CF_POPULATION_POLICY { Primary = CF_POPULATION_POLICY_PRIMARY.CF_POPULATION_POLICY_ALWAYS_FULL },
                InSync = CF_INSYNC_POLICY.CF_INSYNC_POLICY_NONE,
                HardLink = CF_HARDLINK_POLICY.CF_HARDLINK_POLICY_NONE,
            };
            CfRegisterSyncRoot(root, ref reg, ref pol, CF_REGISTER_FLAGS.CF_REGISTER_FLAG_UPDATE).ThrowIfFailed();
        }
        finally { Marshal.FreeHGlobal(idPtr); }
    }

    void ConvertToPlaceholder(string path, Beacons.Tier t)
    {
        if (!File.Exists(path)) File.WriteAllBytes(path, Beacons.Wav(t));
        try
        {
            using var fs = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.ReadWrite);
            var hr = CfConvertToPlaceholder(fs.SafeFileHandle, IntPtr.Zero, 0, CF_CONVERT_FLAGS.CF_CONVERT_FLAG_MARK_IN_SYNC, out _, IntPtr.Zero);
            // 0x8007017C = ERROR_CLOUD_FILE_INVALID_REQUEST (already a placeholder) — fine
            if (hr.Failed && (uint)(int)hr != 0x8007017C) Bus.Info(Id, $"convert {Path.GetFileName(path)}: {hr}");
        }
        catch (Exception ex) { Bus.Info(Id, $"convert {Path.GetFileName(path)}: {ex.Message}"); }
    }

    static (int pid, string proc, string procPath) Who(in CF_CALLBACK_INFO info)
    {
        var pi = info.ProcessInfo.IsNull ? null : info.ProcessInfo.Value;
        if (pi is null) return (0, "?", "");
        var path = pi.Value.ImagePath ?? "";
        return ((int)pi.Value.ProcessId, Path.GetFileNameWithoutExtension(path), path);
    }

    void Emit(in CF_CALLBACK_INFO info, string detail)
    {
        var (pid, proc, procPath) = Who(info);
        if (Bus.ShouldDropSelf(pid)) return;
        var file = info.NormalizedPath ?? "";
        var tier = Beacons.ByFile(file)?.Id ?? "";
        Bus.Publish(new DropEvent(DateTime.Now, Id, ProcInfo.GameOf(procPath, file), tier, file, pid, proc, detail));
    }

    void OnOpen(in CF_CALLBACK_INFO info, in CF_CALLBACK_PARAMETERS p) =>
        Emit(info, "open " + p.OpenCompletion.Flags);

    void OnClose(in CF_CALLBACK_INFO info, in CF_CALLBACK_PARAMETERS p)
    {
        var (pid, _, _) = Who(info);
        Emit(info, "close " + p.CloseCompletion.Flags);
        if (DehydrateAfterUse && pid != Bus.SelfPid)
        {
            var full = ToDosPath(info);
            Task.Delay(300).ContinueWith(_ => Dehydrate(full));
        }
    }

    void OnFetch(in CF_CALLBACK_INFO info, in CF_CALLBACK_PARAMETERS p)
    {
        var file = info.NormalizedPath ?? "";
        var tier = Beacons.ByFile(file);
        Emit(info, $"FETCH_DATA off={p.FetchData.RequiredFileOffset} len={p.FetchData.RequiredLength} → отдаю байты сами");
        var data = tier != null ? Beacons.Wav(tier) : Array.Empty<byte>();
        var h = GCHandle.Alloc(data, GCHandleType.Pinned);
        try
        {
            var op = new CF_OPERATION_INFO
            {
                StructSize = (uint)Marshal.SizeOf<CF_OPERATION_INFO>(),
                Type = CF_OPERATION_TYPE.CF_OPERATION_TYPE_TRANSFER_DATA,
                ConnectionKey = info.ConnectionKey,
                TransferKey = info.TransferKey,
                RequestKey = info.RequestKey,
            };
            var td = new CF_OPERATION_PARAMETERS.TRANSFERDATA
            {
                Buffer = h.AddrOfPinnedObject(),
                Offset = 0,
                Length = data.Length,
            };
            var prm = CF_OPERATION_PARAMETERS.Create(td);
            var hr = CfExecute(ref op, ref prm);
            if (hr.Failed) Bus.Info(Id, "TRANSFER_DATA: " + hr);
        }
        catch (Exception ex) { Bus.Info(Id, "TRANSFER_DATA: " + ex.Message); }
        finally { h.Free(); }
    }

    static string ToDosPath(in CF_CALLBACK_INFO info) =>
        (info.VolumeDosName ?? "") + (info.NormalizedPath ?? "");

    void Dehydrate(string path)
    {
        try
        {
            using var fs = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.None); // exclusive, as cfapi requires
            // Provider-side dehydration: CfUpdatePlaceholder(DEHYDRATE). CfDehydratePlaceholder is the user-side path and is refused.
            // 1) clear the "always full" state the file got when we converted it hydrated
            var hr0 = CfUpdatePlaceholder(fs.SafeFileHandle, IntPtr.Zero, IntPtr.Zero, 0, Array.Empty<CF_FILE_RANGE>(), 0,
                CF_UPDATE_FLAGS.CF_UPDATE_FLAG_ALLOW_PARTIAL | CF_UPDATE_FLAGS.CF_UPDATE_FLAG_MARK_IN_SYNC, IntPtr.Zero, IntPtr.Zero);
            // 2) dehydrate
            var range = new[] { new CF_FILE_RANGE { StartingOffset = 0, Length = fs.Length } };
            var hr = CfUpdatePlaceholder(fs.SafeFileHandle, IntPtr.Zero, IntPtr.Zero, 0, range, 1,
                CF_UPDATE_FLAGS.CF_UPDATE_FLAG_DEHYDRATE | CF_UPDATE_FLAGS.CF_UPDATE_FLAG_MARK_IN_SYNC, IntPtr.Zero, IntPtr.Zero);
            if (hr.Failed)
                hr = CfUpdatePlaceholder(fs.SafeFileHandle, IntPtr.Zero, IntPtr.Zero, 0, Array.Empty<CF_FILE_RANGE>(), 0,
                    CF_UPDATE_FLAGS.CF_UPDATE_FLAG_DEHYDRATE, IntPtr.Zero, IntPtr.Zero);
            if (hr.Failed)
            {
                Bus.Info(Id, $"update(allow_partial)={hr0.ToString().Trim()}, update(dehydrate)={hr.ToString().Trim()}");
                CfSetPinState(fs.SafeFileHandle, CF_PIN_STATE.CF_PIN_STATE_UNPINNED, CF_SET_PIN_FLAGS.CF_SET_PIN_FLAG_NONE, IntPtr.Zero);
                hr = CfDehydratePlaceholder(fs.SafeFileHandle, 0, -1, CF_DEHYDRATE_FLAGS.CF_DEHYDRATE_FLAG_NONE, IntPtr.Zero);
            }
            Bus.Info(Id, $"dehydrate {Path.GetFileName(path)}: {(hr.Succeeded ? "ok, файл пустой до следующего чтения" : hr.ToString().Trim())}");
        }
        catch (Exception ex) { Bus.Info(Id, $"dehydrate {Path.GetFileName(path)}: {ex.Message}"); }
    }

    /// <summary>Make all beacons hydrated (full) again, e.g. when leaving dehydrate mode.</summary>
    public void Rehydrate()
    {
        foreach (var (g, root, _) in _conns)
            foreach (var t in Beacons.Tiers)
            {
                var path = Path.Combine(root, t.Id + ".wav");
                try
                {
                    using var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite);
                    CfHydratePlaceholder(fs.SafeFileHandle, 0, -1, CF_HYDRATE_FLAGS.CF_HYDRATE_FLAG_NONE, IntPtr.Zero);
                }
                catch { }
            }
    }

    public void Stop()
    {
        foreach (var c in _conns) { try { CfDisconnectSyncRoot(c.key); } catch { } }
        _conns.Clear();
        Running = false;
        Status = "остановлен";
    }

    /// <summary>Remove the sync-root registration entirely (files stay as normal files).</summary>
    public string Unregister()
    {
        Stop();
        var sb = new StringBuilder();
        foreach (var g in Game.All.Where(g => Directory.Exists(g.CloudDir)))
            sb.Append($"{g.Name}: {CfUnregisterSyncRoot(g.CloudDir)}; ");
        Status = "регистрация снята";
        return sb.ToString();
    }

    public void Dispose() => Stop();
}
