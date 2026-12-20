using System.Text;
using System.Text.RegularExpressions;
using LedDrop.Core;

namespace LedDrop.Detectors;

/// <summary>
/// Tails logs\Client.txt of both games. Not a drop detector — gives context: zone changes,
/// FMOD/filter errors (e.g. "Failed to open file [...LedDrop...]"), deaths, whispers.
/// </summary>
public sealed class ClientLogWatcher : IDetector
{
    public string Id => "log";
    public string Title => "Client.txt (контекст)";
    public string Status { get; private set; } = "остановлен";
    public bool Running { get; private set; }

    readonly Dictionary<string, long> _offsets = new(StringComparer.OrdinalIgnoreCase);
    System.Threading.Timer? _timer;

    static readonly Regex Line = new(@"^\S+ \S+ \d+ \w+ \[(\w+) Client \d+\] (.*)$");
    static readonly (Regex re, string label)[] Rules =
    {
        (new(@"^\[SCENE\] Set Source \[(.+)\]"), "зона"),
        (new(@"LedDrop", RegexOptions.IgnoreCase), "LedDrop"),
        (new(@"^\[FMOD\]|^\[SOUND\] (?!Changing|Device)", RegexOptions.None), "звук"),
        (new(@"[Ff]ilter"), "фильтр"),
        (new(@"has been slain"), "смерть"),
        (new(@"^@(From|От)"), "шёпот"),
    };

    public void Start()
    {
        if (Running) return;
        Game.DiscoverInstalls();
        foreach (var f in Files())
            _offsets[f] = new FileInfo(f).Length;  // start at the end: only new lines
        Running = true;
        Status = _offsets.Count == 0 ? "Client.txt не найден" : $"читаю {_offsets.Count} лог(а)";
        _timer = new System.Threading.Timer(_ => Poll(), null, 250, 250);
    }

    IEnumerable<string> Files()
    {
        var dirs = Game.All.SelectMany(g => g.InstallDirs).ToList();
        foreach (var p in Game.RunningPoe())
            if (!string.IsNullOrEmpty(p.path)) dirs.Add(Path.GetDirectoryName(p.path)!);
        return dirs.Select(d => Path.Combine(d, "logs", "Client.txt")).Where(File.Exists).Distinct(StringComparer.OrdinalIgnoreCase);
    }

    void Poll()
    {
        try
        {
            foreach (var f in Files())
            {
                var len = new FileInfo(f).Length;
                if (!_offsets.TryGetValue(f, out var off)) { _offsets[f] = len; continue; }
                if (len < off) off = 0;
                if (len == off) continue;
                using var fs = new FileStream(f, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
                fs.Seek(off, SeekOrigin.Begin);
                var bytes = new byte[len - off];
                int read = fs.Read(bytes, 0, bytes.Length);
                var text = Encoding.UTF8.GetString(bytes, 0, read);
                int lastNl = text.LastIndexOf('\n');
                if (lastNl < 0) continue;
                _offsets[f] = off + Encoding.UTF8.GetByteCount(text[..(lastNl + 1)]);
                var game = ProcInfo.GameOf(f);
                foreach (var raw in text[..lastNl].Split('\n'))
                {
                    var m = Line.Match(raw.TrimEnd('\r'));
                    if (!m.Success) continue;
                    var msg = m.Groups[2].Value;
                    if (msg.StartsWith('#') || msg.StartsWith('$') || msg.StartsWith('&') || msg.StartsWith('%')) continue; // chat
                    foreach (var (re, label) in Rules)
                        if (re.IsMatch(msg))
                        {
                            Bus.Publish(new DropEvent(DateTime.Now, Id, game, "", label, 0, "", msg, IsContext: true));
                            break;
                        }
                }
            }
        }
        catch { }
    }

    public void Stop()
    {
        _timer?.Dispose(); _timer = null;
        Running = false;
        Status = "остановлен";
    }

    public void Dispose() => Stop();
}
