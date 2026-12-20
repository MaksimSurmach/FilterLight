using System.Text;
using LedDrop.Core;
using LedDrop.Detectors;

namespace LedDrop;

static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        if (args.Contains("--selftest")) return RunSelfTest(args).GetAwaiter().GetResult();
        if (args.Contains("--listen")) return RunListen(args).GetAwaiter().GetResult();
        ApplicationConfiguration.Initialize();
        Application.Run(new MainForm());
        return 0;
    }

    /// <summary>Headless check: install, start every detector, imitate the game from inside LedDrop, write a report.</summary>
    static async Task<int> RunSelfTest(string[] args)
    {
        var outIdx = Array.IndexOf(args, "--out");
        var outPath = outIdx >= 0 && outIdx + 1 < args.Length ? args[outIdx + 1] : Path.Combine(AppContext.BaseDirectory, "selftest.txt");
        var sb = new StringBuilder();
        var lockObj = new object();
        Bus.Published += e => { lock (lockObj) sb.AppendLine(Format(e)); };

        Game.DiscoverInstalls();
        foreach (var g in Game.All) { sb.AppendLine($"[install] {Installer.Install(g).Trim()}"); sb.AppendLine($"[install] {g.Name} installs: {string.Join(", ", g.InstallDirs)}"); }

        var cf = new CloudFilesDetector();
        var dets = new IDetector[] { cf, new OplockDetector(), new ProjFsDetector(), new EtwDetector(), new PipeDetector(), new ClientLogWatcher() };
        var audio = new AudioDetector();
        foreach (var d in dets) d.Start();
        await Task.Delay(500);

        sb.AppendLine("---- open files (hydrated) ----");
        await SelfTest.OpenFilesAsync();

        sb.AppendLine("---- cloudfiles dehydrate mode ----");
        cf.DehydrateAfterUse = true;
        await SelfTest.OpenFilesAsync();   // closes → dehydrate
        await Task.Delay(1500);
        await SelfTest.OpenFilesAsync();   // reads → FETCH_DATA expected
        cf.DehydrateAfterUse = false;
        cf.Rehydrate();

        sb.AppendLine("---- audio ----");
        await SelfTest.PlayBeaconsAsync(audio);

        await Task.Delay(500);
        foreach (var d in dets.Append(audio)) sb.AppendLine($"[status] {d.Id}: {d.Status}");
        foreach (var d in dets.Append(audio)) d.Dispose();
        lock (lockObj) File.WriteAllText(outPath, sb.ToString());
        return 0;
    }

    /// <summary>Headless listener: start file-based detectors, record N seconds, write events (for external-process tests).</summary>
    static async Task<int> RunListen(string[] args)
    {
        int secs = int.TryParse(args.SkipWhile(a => a != "--listen").Skip(1).FirstOrDefault(), out var s) ? s : 20;
        var outIdx = Array.IndexOf(args, "--out");
        var outPath = outIdx >= 0 && outIdx + 1 < args.Length ? args[outIdx + 1] : Path.Combine(AppContext.BaseDirectory, "listen.txt");
        var sb = new StringBuilder();
        var lockObj = new object();
        Bus.Published += e => { lock (lockObj) sb.AppendLine(Format(e)); };
        var cf = new CloudFilesDetector { DehydrateAfterUse = args.Contains("--dehydrate") };
        var dets = new IDetector[] { cf, new OplockDetector(), new ProjFsDetector(), new EtwDetector(), new PipeDetector() };
        foreach (var d in dets) d.Start();
        File.WriteAllText(outPath + ".ready", "1");
        await Task.Delay(secs * 1000);
        if (cf.DehydrateAfterUse) cf.Rehydrate();
        foreach (var d in dets) d.Dispose();
        lock (lockObj) File.WriteAllText(outPath, sb.ToString());
        return 0;
    }

    public static string Format(DropEvent e) =>
        $"{e.Time:HH:mm:ss.fff}\t{e.Method}\t{e.Game}\t{e.Tier}\t{e.File}\t{e.Process}#{e.Pid}\t{e.Detail}";
}
