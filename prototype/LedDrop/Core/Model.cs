using System.Collections.Concurrent;
using System.Diagnostics;

namespace LedDrop.Core;

/// <summary>One observation from any detector (or a context line from Client.txt).</summary>
public sealed record DropEvent(
    DateTime Time,
    string Method,      // cloudfiles / projfs / etw / pipe / audio / log / selftest / info
    string Game,        // PoE1 / PoE2 / ?
    string Tier,        // t1..t4 or ""
    string File,
    int Pid,
    string Process,
    string Detail,
    bool IsContext = false);

/// <summary>Detectors push events here; the UI (or selftest) drains them.</summary>
public static class Bus
{
    public static readonly ConcurrentQueue<DropEvent> Queue = new();
    public static event Action<DropEvent>? Published;
    public static readonly int SelfPid = Environment.ProcessId;
    public static volatile bool IncludeSelf;   // self-test mode: do not drop our own file opens

    public static void Publish(DropEvent e)
    {
        Queue.Enqueue(e);
        Published?.Invoke(e);
    }

    public static void Info(string method, string text) =>
        Publish(new DropEvent(DateTime.Now, method, "", "", "", 0, "", text, IsContext: true));

    public static bool ShouldDropSelf(int pid) => pid == SelfPid && !IncludeSelf;
}

public static class ProcInfo
{
    static readonly ConcurrentDictionary<int, (string name, string path, DateTime at)> Cache = new();

    public static (string name, string path) Get(int pid)
    {
        if (pid <= 0) return ("?", "");
        if (Cache.TryGetValue(pid, out var c) && (DateTime.Now - c.at).TotalSeconds < 30) return (c.name, c.path);
        string name = "?", path = "";
        try
        {
            using var p = Process.GetProcessById(pid);
            name = p.ProcessName;
            try { path = p.MainModule?.FileName ?? ""; } catch { }
        }
        catch { }
        Cache[pid] = (name, path, DateTime.Now);
        return (name, path);
    }

    public static bool IsPoe(string name) => name.StartsWith("PathOfExile", StringComparison.OrdinalIgnoreCase);

    public static string GameOf(string processPath, string filePath = "")
    {
        if (processPath.Contains("Path of Exile 2", StringComparison.OrdinalIgnoreCase)) return "PoE2";
        if (processPath.Contains("Path of Exile", StringComparison.OrdinalIgnoreCase)) return "PoE1";
        if (filePath.Contains("Path of Exile 2", StringComparison.OrdinalIgnoreCase) || filePath.Contains("poe2-", StringComparison.OrdinalIgnoreCase)) return "PoE2";
        if (filePath.Contains("Path of Exile", StringComparison.OrdinalIgnoreCase) || filePath.Contains("poe1-", StringComparison.OrdinalIgnoreCase)) return "PoE1";
        return "?";
    }
}

public interface IDetector : IDisposable
{
    string Id { get; }
    string Title { get; }
    string Status { get; }
    bool Running { get; }
    void Start();
    void Stop();
}
