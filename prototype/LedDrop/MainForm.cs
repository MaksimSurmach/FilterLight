using System.Diagnostics;
using System.Text;
using LedDrop.Core;
using LedDrop.Detectors;

namespace LedDrop;

public sealed class MainForm : Form
{
    readonly CloudFilesDetector _cf = new();
    readonly ProjFsDetector _pfs = new();
    readonly EtwDetector _etw = new();
    readonly PipeDetector _pipe = new();
    readonly OplockDetector _oplock = new();
    readonly AudioDetector _audio = new();
    readonly ClientLogWatcher _log = new();
    readonly IDetector[] _dets;

    readonly ListView _detList = new() { View = View.Details, CheckBoxes = true, FullRowSelect = true, Dock = DockStyle.Top, Height = 170 };
    readonly ListView _events = new() { View = View.Details, FullRowSelect = true, Dock = DockStyle.Fill, GridLines = true };
    readonly Label _info = new() { Dock = DockStyle.Top, Height = 54, Padding = new Padding(6, 4, 6, 0), Font = new Font("Segoe UI", 9) };
    readonly System.Windows.Forms.Timer _drain = new() { Interval = 100 };
    readonly System.Windows.Forms.Timer _slow = new() { Interval = 1000 };

    readonly Dictionary<string, int[]> _counts = new();
    readonly Dictionary<string, DateTime> _lastByKey = new();
    readonly Dictionary<string, string> _lastText = new();
    readonly string _logFile;
    bool _suppressCheck;

    public MainForm()
    {
        _dets = new IDetector[] { _cf, _oplock, _pfs, _etw, _pipe, _audio, _log };
        Text = "LedDrop — какой способ видит дроп в PoE" + (EtwDetector.IsElevated ? "  [админ]" : "");
        Width = 1350; Height = 860;
        Font = new Font("Segoe UI", 9.5f);
        var logDir = Path.Combine(AppContext.BaseDirectory, "logs");
        Directory.CreateDirectory(logDir);
        _logFile = Path.Combine(logDir, $"LedDrop-{DateTime.Now:yyyyMMdd-HHmmss}.tsv");

        // --- toolbar
        var bar = new FlowLayoutPanel { Dock = DockStyle.Top, Height = 74, Padding = new Padding(4), WrapContents = true };
        Button B(string text, Action onClick, string tip = "")
        {
            var b = new Button { Text = text, AutoSize = true, Margin = new Padding(3) };
            b.Click += (_, _) => { try { onClick(); } catch (Exception ex) { Bus.Info("ui", ex.Message); } };
            if (tip != "") new ToolTip().SetToolTip(b, tip);
            bar.Controls.Add(b);
            return b;
        }
        B("1. Установить фильтры и маячки", Install, "Кладёт LedDrop-*.filter и папку LedDrop в Documents\\My Games\\<игра> для PoE1 и PoE2");
        B("Папка PoE1", () => OpenDir(Game.Poe1.MyGamesDir));
        B("Папка PoE2", () => OpenDir(Game.Poe2.MyGamesDir));
        var admin = B("Перезапуск от админа (ETW)", RelaunchAdmin, "ETW видит открытия файлов любым процессом, но нужен админ");
        admin.Enabled = !EtwDetector.IsElevated;
        var pfsBtn = B("Включить ProjFS (админ)", EnableProjFs, ProjFsDetector.EnableCommand);
        pfsBtn.Visible = !ProjFsDetector.Available;
        B("Самотест: открыть файлы", () => _ = SelfTest.OpenFilesAsync(), "LedDrop сам открывает маячки — проверка, что детекторы живые");
        B("Самотест: проиграть маячки", () => _ = SelfTest.PlayBeaconsAsync(_audio), "LedDrop проигрывает t1..t4 и слушает сам себя");
        var dehyd = new CheckBox { Text = "Cloud Files: опустошать файл после чтения (эксперимент, Windows пока не даёт)", AutoSize = true, Margin = new Padding(8, 8, 3, 3) };
        dehyd.CheckedChanged += (_, _) => { _cf.DehydrateAfterUse = dehyd.Checked; if (!dehyd.Checked) _cf.Rehydrate(); };
        bar.Controls.Add(dehyd);
        B("Снять Cloud Files", () => Bus.Info("cloudfiles", _cf.Unregister()), "Удалить регистрацию sync root (файлы останутся)");
        B("Отметка ▶", () => Bus.Info("mark", "———— отметка ————"), "Вставить разделитель в лог перед новым тестом");
        B("Очистить", ClearAll);
        B("Копировать лог", CopyLog);

        // --- detectors table
        foreach (var (h, w) in new[] { ("Способ", 210), ("Статус", 560), ("T1", 45), ("T2", 45), ("T3", 45), ("T4", 45), ("Всего", 55), ("Последнее", 300) })
            _detList.Columns.Add(h, w);
        foreach (var d in _dets)
        {
            var it = new ListViewItem(d.Title) { Tag = d, Checked = d is not EtwDetector || EtwDetector.IsElevated };
            for (int i = 0; i < 7; i++) it.SubItems.Add("");
            _detList.Items.Add(it);
            _counts[d.Id] = new int[5];
        }
        _detList.ItemChecked += (_, e) =>
        {
            if (_suppressCheck || e.Item.Tag is not IDetector d) return;
            if (e.Item.Checked) d.Start(); else d.Stop();
        };

        // --- events table
        foreach (var (h, w) in new[] { ("Время", 95), ("+мс", 70), ("Способ", 85), ("Игра", 50), ("Тир", 40), ("Файл", 380), ("Процесс", 190), ("Детали", 480) })
            _events.Columns.Add(h, w);

        Controls.Add(_events);
        Controls.Add(_info);
        Controls.Add(_detList);
        Controls.Add(bar);

        _drain.Tick += (_, _) => Drain();
        _slow.Tick += (_, _) => RefreshStatus();
        Load += (_, _) => OnLoaded();
        FormClosing += (_, _) => { foreach (var d in _dets) d.Dispose(); };
    }

    void OnLoaded()
    {
        Game.DiscoverInstalls();
        Bus.Info("ui", $"LedDrop запущен. Лог пишется в {_logFile}");
        if (!Game.All.Any(g => Directory.Exists(g.LedDir)))
            Bus.Info("ui", "Сначала нажми «1. Установить фильтры и маячки»");
        _suppressCheck = true;
        foreach (ListViewItem it in _detList.Items)
            if (it.Checked && it.Tag is IDetector d) d.Start();
        _suppressCheck = false;
        _drain.Start(); _slow.Start();
        RefreshStatus();
    }

    void Install()
    {
        var sb = new StringBuilder();
        foreach (var g in Game.All) sb.Append(Installer.Install(g));
        foreach (var line in sb.ToString().Split('\n', StringSplitOptions.RemoveEmptyEntries)) Bus.Info("install", line.Trim());
        // restart file-based detectors so they pick up new folders
        foreach (var d in new IDetector[] { _cf, _pfs })
            if (IsChecked(d)) { d.Stop(); d.Start(); }
    }

    bool IsChecked(IDetector d) => _detList.Items.Cast<ListViewItem>().Any(i => i.Tag == d && i.Checked);

    static void OpenDir(string dir)
    {
        if (Directory.Exists(dir)) Process.Start("explorer.exe", dir);
        else Bus.Info("ui", "нет папки " + dir);
    }

    void RelaunchAdmin()
    {
        try
        {
            Process.Start(new ProcessStartInfo(Environment.ProcessPath!) { UseShellExecute = true, Verb = "runas" });
            Close();
        }
        catch (Exception ex) { Bus.Info("ui", "не перезапустился: " + ex.Message); }
    }

    static void EnableProjFs()
    {
        try
        {
            Process.Start(new ProcessStartInfo("powershell.exe",
                $"-NoProfile -Command \"{ProjFsDetector.EnableCommand}; Write-Host 'Готово. Перезапусти LedDrop.'; Start-Sleep 5\"")
            { UseShellExecute = true, Verb = "runas" });
        }
        catch (Exception ex) { Bus.Info("projfs", "не запустилось: " + ex.Message); }
    }

    void Drain()
    {
        if (Bus.Queue.IsEmpty) return;
        _events.BeginUpdate();
        var lines = new StringBuilder();
        while (Bus.Queue.TryDequeue(out var e))
        {
            lines.AppendLine(Program.Format(e));
            var key = e.Method + "|" + e.Game + "|" + e.Tier + "|" + e.Detail.Split(' ')[0];
            string delta = "";
            if (!e.IsContext && _lastByKey.TryGetValue(key, out var prev)) delta = ((int)(e.Time - prev).TotalMilliseconds).ToString();
            if (!e.IsContext) _lastByKey[key] = e.Time;

            var proc = e.Pid > 0 ? $"{e.Process}#{e.Pid}" : e.Process;
            var it = new ListViewItem(new[] { e.Time.ToString("HH:mm:ss.fff"), delta, e.Method, e.Game, e.Tier, e.File, proc, e.Detail });
            var tier = Beacons.Tiers.FirstOrDefault(t => t.Id == e.Tier);
            if (e.IsContext) it.ForeColor = Color.DimGray;
            else if (tier != null) it.BackColor = Color.FromArgb(90, tier.Color);
            if (!e.IsContext && !ProcInfo.IsPoe(e.Process) && e.Method != "audio") it.ForeColor = Color.SlateGray;
            if (!e.IsContext && ProcInfo.IsPoe(e.Process)) it.Font = new Font(_events.Font, FontStyle.Bold);
            _events.Items.Add(it);

            if (!e.IsContext && _counts.TryGetValue(e.Method, out var c))
            {
                int idx = Array.FindIndex(Beacons.Tiers, t => t.Id == e.Tier);
                if (idx >= 0) c[idx]++;
                c[4]++;
                _lastText[e.Method] = $"{e.Time:HH:mm:ss} {e.Tier} {proc} {e.Detail}";
            }
        }
        while (_events.Items.Count > 5000) _events.Items.RemoveAt(0);
        _events.EndUpdate();
        if (_events.Items.Count > 0) _events.EnsureVisible(_events.Items.Count - 1);
        try { File.AppendAllText(_logFile, lines.ToString()); } catch { }
        RefreshStatus();
    }

    void RefreshStatus()
    {
        foreach (ListViewItem it in _detList.Items)
        {
            if (it.Tag is not IDetector d) continue;
            var c = _counts[d.Id];
            it.SubItems[1].Text = (d.Running ? "● " : "○ ") + d.Status;
            for (int i = 0; i < 5; i++) it.SubItems[2 + i].Text = c[i] == 0 ? "" : c[i].ToString();
            it.SubItems[7].Text = _lastText.GetValueOrDefault(d.Id, "");
            it.ForeColor = d.Running ? Color.Black : Color.Gray;
        }
        var running = Game.RunningPoe();
        var games = string.Join("   ", Game.All.Select(g => $"{g.Name}: {(g.Exists ? (Directory.Exists(g.LedDir) ? "фильтры ✔" : "фильтры не установлены") : "нет папки My Games")}"));
        var procs = running.Count == 0 ? "PoE не запущен" : string.Join(", ", running.Select(p => $"{p.name}#{p.pid} ({p.game?.Name ?? "?"})"));
        var levels = string.Join("  ", _audio.Captures.Values.Select(c => $"{c.Name}#{c.Pid}: {c.LevelDb:0} dBFS"));
        _info.Text = $"{games}\nПроцессы: {procs}\nЗвук: {(levels == "" ? "—" : levels)}";
    }

    void ClearAll()
    {
        _events.Items.Clear();
        foreach (var c in _counts.Values) Array.Clear(c);
        _lastByKey.Clear(); _lastText.Clear();
        RefreshStatus();
    }

    void CopyLog()
    {
        var sb = new StringBuilder();
        foreach (ListViewItem it in _events.Items)
            sb.AppendLine(string.Join('\t', it.SubItems.Cast<ListViewItem.ListViewSubItem>().Select(s => s.Text)));
        if (sb.Length > 0) Clipboard.SetText(sb.ToString());
    }
}
