using System.Diagnostics;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.Win32;

namespace LedDrop.Core;

public sealed class Game
{
    public required string Id { get; init; }          // poe1 / poe2
    public required string Name { get; init; }        // PoE1 / PoE2
    public required string FolderName { get; init; }  // "Path of Exile" / "Path of Exile 2"

    public string MyGamesDir => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments), "My Games", FolderName);
    public string LedDir => Path.Combine(MyGamesDir, "LedDrop");
    public string PlainDir => Path.Combine(LedDir, "plain");
    public string CloudDir => Path.Combine(LedDir, "cloudfiles");
    public string ProjDir => Path.Combine(LedDir, "projfs");
    public string PipeName(string tier) => $"LedDrop-{Id}-{tier}.wav";
    public bool Exists => Directory.Exists(MyGamesDir);

    /// <summary>Install folders found on disk (Steam libraries + standalone defaults).</summary>
    public List<string> InstallDirs { get; } = new();

    public static readonly Game Poe1 = new() { Id = "poe1", Name = "PoE1", FolderName = "Path of Exile" };
    public static readonly Game Poe2 = new() { Id = "poe2", Name = "PoE2", FolderName = "Path of Exile 2" };
    public static readonly Game[] All = { Poe1, Poe2 };

    public static Game? ById(string id) => All.FirstOrDefault(g => g.Id == id || g.Name == id);

    public static void DiscoverInstalls()
    {
        var roots = new List<string>();
        try
        {
            var steam = Registry.GetValue(@"HKEY_CURRENT_USER\Software\Valve\Steam", "SteamPath", null) as string;
            if (!string.IsNullOrEmpty(steam))
            {
                steam = steam.Replace('/', '\\');
                roots.Add(Path.Combine(steam, "steamapps", "common"));
                var vdf = Path.Combine(steam, "steamapps", "libraryfolders.vdf");
                if (File.Exists(vdf))
                    foreach (Match m in Regex.Matches(File.ReadAllText(vdf), "\"path\"\\s+\"([^\"]+)\""))
                        roots.Add(Path.Combine(m.Groups[1].Value.Replace(@"\\", @"\"), "steamapps", "common"));
            }
        }
        catch { }
        roots.Add(@"C:\Program Files (x86)\Grinding Gear Games");
        roots.Add(@"C:\Program Files\Grinding Gear Games");
        roots.Add(@"C:\Program Files\Epic Games");

        foreach (var g in All)
        {
            g.InstallDirs.Clear();
            foreach (var r in roots.Distinct(StringComparer.OrdinalIgnoreCase))
            {
                var d = Path.Combine(r, g.FolderName);
                if (Directory.Exists(d) && !g.InstallDirs.Contains(d, StringComparer.OrdinalIgnoreCase)) g.InstallDirs.Add(d);
            }
        }
    }

    public static List<(int pid, string name, string path, Game? game)> RunningPoe()
    {
        var list = new List<(int, string, string, Game?)>();
        foreach (var p in Process.GetProcesses())
        {
            try
            {
                if (!ProcInfo.IsPoe(p.ProcessName)) continue;
                string path = "";
                try { path = p.MainModule?.FileName ?? ""; } catch { }
                var gname = ProcInfo.GameOf(path);
                list.Add((p.Id, p.ProcessName, path, ById(gname)));
            }
            catch { }
            finally { p.Dispose(); }
        }
        return list;
    }
}

/// <summary>Writes beacons and test filters into Documents\My Games\&lt;game&gt;.</summary>
public static class Installer
{
    public static readonly string[] FilterKinds = { "A-plain", "B-plain-relative", "C-cloudfiles", "D-projfs", "E-pipe" };

    public static string Install(Game g)
    {
        var sb = new StringBuilder();
        if (!g.Exists) { sb.AppendLine($"{g.Name}: папка {g.MyGamesDir} не найдена, пропускаю"); return sb.ToString(); }
        Directory.CreateDirectory(g.PlainDir);
        Directory.CreateDirectory(g.CloudDir);
        Directory.CreateDirectory(g.ProjDir); // must stay empty: ProjFS projects files itself

        foreach (var t in Beacons.Tiers)
        {
            WriteIfDifferent(Path.Combine(g.PlainDir, t.Id + ".wav"), Beacons.Wav(t));
            // Cloud Files: real files, converted to placeholders by the detector on start.
            var cf = Path.Combine(g.CloudDir, t.Id + ".wav");
            if (!File.Exists(cf)) File.WriteAllBytes(cf, Beacons.Wav(t));
        }

        foreach (var kind in FilterKinds)
        {
            var path = Path.Combine(g.MyGamesDir, $"LedDrop-{kind}.filter");
            File.WriteAllText(path, BuildFilter(g, kind), new UTF8Encoding(false));
            sb.AppendLine($"{g.Name}: {Path.GetFileName(path)}");
        }
        sb.AppendLine($"{g.Name}: маячки в {g.LedDir}");
        return sb.ToString();
    }

    static void WriteIfDifferent(string path, byte[] data)
    {
        if (File.Exists(path) && new FileInfo(path).Length == data.Length) return;
        File.WriteAllBytes(path, data);
    }

    public static string SoundPath(Game g, string kind, string tier) => kind switch
    {
        "A-plain" => Path.Combine(g.PlainDir, tier + ".wav"),
        "B-plain-relative" => $"LedDrop/plain/{tier}.wav",
        "C-cloudfiles" => Path.Combine(g.CloudDir, tier + ".wav"),
        "D-projfs" => Path.Combine(g.ProjDir, tier + ".wav"),
        "E-pipe" => @"\\.\pipe\" + g.PipeName(tier),
        _ => throw new ArgumentException(kind)
    };

    static string BuildFilter(Game g, string kind)
    {
        string S(string tier) => $"    CustomAlertSound \"{SoundPath(g, kind, tier)}\" 200";
        return $$"""
# LedDrop test filter ({{kind}}) for {{g.Name}} - generated {{DateTime.Now:yyyy-MM-dd HH:mm}}
# Each tier plays its own beacon file. LedDrop watches how the game opens/plays it.
# Shows everything. Test filter only, not for farming.

# T1: any currency (red)
Show
    Class "Stackable Currency"
    SetFontSize 45
    SetTextColor 255 255 255 255
    SetBorderColor 255 255 255 255
    SetBackgroundColor 200 0 0 255
    PlayEffect Red
    MinimapIcon 0 Red Star
{{S("t1")}}

# T2: uniques (orange)
Show
    Rarity Unique
    SetFontSize 42
    SetTextColor 0 0 0 255
    SetBorderColor 0 0 0 255
    SetBackgroundColor 255 140 0 255
    PlayEffect Orange
    MinimapIcon 0 Orange Star
{{S("t2")}}

# T3: rares (yellow)
Show
    Rarity Rare
    SetFontSize 40
    SetTextColor 0 0 0 255
    SetBorderColor 0 0 0 255
    SetBackgroundColor 255 230 0 255
    PlayEffect Yellow
    MinimapIcon 1 Yellow Diamond
{{S("t3")}}

# T4: everything else (white)
Show
    SetFontSize 36
    SetTextColor 0 0 0 255
    SetBorderColor 0 0 0 255
    SetBackgroundColor 220 220 220 230
    MinimapIcon 2 White Circle
{{S("t4")}}

""";
    }
}
