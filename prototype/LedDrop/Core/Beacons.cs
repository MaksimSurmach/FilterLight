namespace LedDrop.Core;

/// <summary>
/// Beacon = a short 3-note chime. Each tier uses its own 3 frequencies (12 distinct in total),
/// so the audio detector can tell tiers apart even when two beacons overlap.
/// </summary>
public static class Beacons
{
    public const int SampleRate = 48000;
    public const double ToneMs = 90, GapMs = 15, FadeMs = 6, Amplitude = 0.35;

    public sealed record Tier(string Id, string Name, int[] Freqs, Color Color);

    public static readonly Tier[] Tiers =
    {
        new("t1", "T1 валюта",  new[] { 1250, 2000, 2750 }, Color.FromArgb(255, 90, 90)),
        new("t2", "T2 уники",   new[] { 1500, 2250, 3000 }, Color.FromArgb(255, 160, 60)),
        new("t3", "T3 рарки",   new[] { 1750, 2500, 3250 }, Color.FromArgb(240, 220, 80)),
        new("t4", "T4 прочее",  new[] { 3500, 3750, 4000 }, Color.FromArgb(200, 200, 200)),
    };

    public static Tier? ByFile(string path)
    {
        var n = Path.GetFileName(path.TrimEnd('\\', '/')).ToLowerInvariant();
        foreach (var t in Tiers)
            if (n == t.Id + ".wav" || n.EndsWith("-" + t.Id + ".wav") || n.EndsWith("-" + t.Id)) return t;
        return null;
    }

    static readonly Dictionary<string, byte[]> Cache = new();

    public static byte[] Wav(Tier t)
    {
        lock (Cache)
        {
            if (Cache.TryGetValue(t.Id, out var b)) return b;
            b = BuildWav(t.Freqs);
            Cache[t.Id] = b;
            return b;
        }
    }

    static byte[] BuildWav(int[] freqs)
    {
        int tone = (int)(SampleRate * ToneMs / 1000), gap = (int)(SampleRate * GapMs / 1000), fade = (int)(SampleRate * FadeMs / 1000);
        int lead = SampleRate * 10 / 1000, tail = SampleRate * 60 / 1000;
        int total = lead + freqs.Length * tone + (freqs.Length - 1) * gap + tail;
        var pcm = new short[total];
        int pos = lead;
        foreach (var f in freqs)
        {
            for (int i = 0; i < tone; i++)
            {
                double env = 1;
                if (i < fade) env = 0.5 - 0.5 * Math.Cos(Math.PI * i / fade);
                else if (i > tone - fade) env = 0.5 - 0.5 * Math.Cos(Math.PI * (tone - i) / fade);
                pcm[pos + i] = (short)(Amplitude * env * Math.Sin(2 * Math.PI * f * i / SampleRate) * short.MaxValue);
            }
            pos += tone + gap;
        }
        using var ms = new MemoryStream();
        using var w = new BinaryWriter(ms);
        int dataBytes = pcm.Length * 2;
        w.Write("RIFF"u8.ToArray()); w.Write(36 + dataBytes); w.Write("WAVE"u8.ToArray());
        w.Write("fmt "u8.ToArray()); w.Write(16); w.Write((short)1); w.Write((short)1);
        w.Write(SampleRate); w.Write(SampleRate * 2); w.Write((short)2); w.Write((short)16);
        w.Write("data"u8.ToArray()); w.Write(dataBytes);
        foreach (var s in pcm) w.Write(s);
        w.Flush();
        return ms.ToArray();
    }
}
