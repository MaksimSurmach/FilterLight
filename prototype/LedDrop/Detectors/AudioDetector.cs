using System.Collections.Concurrent;
using LedDrop.Core;
using NAudio.CoreAudioApi;
using NAudio.Wave;

namespace LedDrop.Detectors;

/// <summary>
/// Captures ONLY the audio of the PoE process (Windows process loopback, Win10 2004+/Win11)
/// and looks for the 3-tone signature of each beacon. Works no matter how the game reads the file.
/// </summary>
public sealed class AudioDetector : IDetector
{
    public string Id => "audio";
    public string Title => "Звук процесса (loopback)";
    public string Status { get; private set; } = "остановлен";
    public bool Running { get; private set; }

    /// <summary>Also capture our own process (for the self-test "play beacons" button).</summary>
    public bool ListenSelf { get; set; }

    readonly ConcurrentDictionary<int, Capture> _caps = new();
    System.Threading.Timer? _scan;

    public IReadOnlyDictionary<int, Capture> Captures => _caps;

    public void Start()
    {
        if (Running) return;
        Running = true;
        _scan = new System.Threading.Timer(_ => Scan(), null, 0, 2000);
        Status = "ищу процесс PoE…";
    }

    void Scan()
    {
        try
        {
            var want = new Dictionary<int, (string name, string game)>();
            foreach (var p in Game.RunningPoe()) want[p.pid] = (p.name, p.game?.Name ?? "?");
            if (ListenSelf) want[Bus.SelfPid] = ("LedDrop (самотест)", "self");

            foreach (var pid in _caps.Keys.Where(k => !want.ContainsKey(k)).ToList())
                if (_caps.TryRemove(pid, out var c)) c.Dispose();

            foreach (var (pid, info) in want)
                if (!_caps.ContainsKey(pid))
                {
                    var c = new Capture(pid, info.name, info.game);
                    if (_caps.TryAdd(pid, c)) _ = c.StartAsync();
                }

            Status = _caps.Count == 0 ? "PoE не запущен — жду"
                : string.Join(" | ", _caps.Values.Select(c => $"{c.Name}#{c.Pid}: {c.State}"));
        }
        catch (Exception ex) { Status = "ошибка: " + ex.Message; }
    }

    public void Stop()
    {
        _scan?.Dispose(); _scan = null;
        foreach (var c in _caps.Values) c.Dispose();
        _caps.Clear();
        Running = false;
        Status = "остановлен";
    }

    public void Dispose() => Stop();

    public sealed class Capture : IDisposable
    {
        public int Pid { get; }
        public string Name { get; }
        public string Game { get; }
        public string State { get; private set; } = "запуск";
        public double LevelDb { get; private set; } = -120;

        WasapiRecorder? _rec;
        ToneDetector? _det;
        double _rmsAcc; int _rmsN;

        public Capture(int pid, string name, string game) { Pid = pid; Name = name; Game = game; }

        public async Task StartAsync()
        {
            try
            {
                _rec = await new WasapiRecorderBuilder()
                    .WithProcessLoopback((uint)Pid, ProcessLoopbackMode.IncludeTargetProcessTree)
                    .WithFormat(WaveFormat.CreateIeeeFloatWaveFormat(48000, 2))
                    .BuildAsync();
                var fmt = _rec.WaveFormat;
                _det = new ToneDetector(fmt.SampleRate, OnTier);
                int ch = fmt.Channels;
                bool isFloat = fmt.Encoding == WaveFormatEncoding.IeeeFloat || fmt.BitsPerSample == 32;
                _rec.DataAvailable += (buffer, flags, devPos, qpc) => OnData(buffer, ch, isFloat);
                _rec.StartRecording();
                State = $"захват {fmt.SampleRate} Гц";
            }
            catch (Exception ex) { State = "ошибка: " + ex.Message; Bus.Info("audio", $"{Name}#{Pid}: {ex.Message}"); }
        }

        void OnData(ReadOnlySpan<byte> buffer, int ch, bool isFloat)
        {
            int frameBytes = (isFloat ? 4 : 2) * ch;
            int frames = buffer.Length / frameBytes;
            for (int i = 0; i < frames; i++)
            {
                float s = 0;
                for (int c = 0; c < ch; c++)
                {
                    int o = i * frameBytes + c * (isFloat ? 4 : 2);
                    s += isFloat ? BitConverter.ToSingle(buffer.Slice(o, 4)) : BitConverter.ToInt16(buffer.Slice(o, 2)) / 32768f;
                }
                s /= ch;
                _rmsAcc += s * s; _rmsN++;
                if (_rmsN >= 9600)
                {
                    LevelDb = 10 * Math.Log10(_rmsAcc / _rmsN + 1e-12);
                    _rmsAcc = 0; _rmsN = 0;
                }
                _det!.Push(s);
            }
        }

        void OnTier(Beacons.Tier t, string detail)
        {
            Bus.Publish(new DropEvent(DateTime.Now, "audio", Game, t.Id, $"♪ {t.Name}", Pid, Name, detail));
        }

        public void Dispose()
        {
            try { _rec?.StopRecording(); } catch { }
            try { _rec?.Dispose(); } catch { }
            State = "остановлен";
        }
    }
}

/// <summary>Goertzel bank over the 12 beacon frequencies + neighbours; finds the 3-tone sequences.</summary>
public sealed class ToneDetector
{
    const double WinMs = 30, HopMs = 5, MinToneMs = 35, NeighbourHz = 125;
    const double MinRatio = 15;      // tone vs neighbours (~12 dB)
    const double MinAmp = 0.0015;    // ~ -56 dBFS

    readonly int _n, _hop, _minRun;
    readonly float[] _ring;
    int _pos, _sinceHop;
    readonly double[] _win;
    readonly (int freq, double c0, double cLo, double cHi)[] _bank;
    readonly int[] _run;
    readonly double[] _lastSeen;     // seconds (stream time) when a tone reached MinToneMs
    readonly double[] _lastRatio, _lastAmp;
    readonly Dictionary<string, double> _lastFire = new();
    readonly Action<Beacons.Tier, string> _onTier;
    readonly int _rate;
    long _samples;

    public ToneDetector(int rate, Action<Beacons.Tier, string> onTier)
    {
        _rate = rate; _onTier = onTier;
        _n = (int)(rate * WinMs / 1000); _hop = (int)(rate * HopMs / 1000);
        _minRun = (int)Math.Ceiling(MinToneMs / HopMs);
        _ring = new float[_n];
        _win = Enumerable.Range(0, _n).Select(i => 0.5 - 0.5 * Math.Cos(2 * Math.PI * i / (_n - 1))).ToArray();
        var freqs = Beacons.Tiers.SelectMany(t => t.Freqs).Distinct().ToArray();
        _bank = freqs.Select(f => (f, Coef(f), Coef(f - NeighbourHz), Coef(f + NeighbourHz))).ToArray();
        _run = new int[freqs.Length];
        _lastSeen = Enumerable.Repeat(-10.0, freqs.Length).ToArray();
        _lastRatio = new double[freqs.Length]; _lastAmp = new double[freqs.Length];
    }

    double Coef(double f) => 2 * Math.Cos(2 * Math.PI * f / _rate);

    public void Push(float s)
    {
        _ring[_pos] = s; _pos = (_pos + 1) % _n; _samples++;
        if (++_sinceHop >= _hop) { _sinceHop = 0; Analyze(); }
    }

    double[]? _frame;

    double Power(double coef)
    {
        var fr = _frame!;
        double s1 = 0, s2 = 0;
        for (int i = 0; i < fr.Length; i++)
        {
            double s0 = fr[i] + coef * s1 - s2;
            s2 = s1; s1 = s0;
        }
        return s1 * s1 + s2 * s2 - coef * s1 * s2;
    }

    void Analyze()
    {
        _frame ??= new double[_n];
        for (int i = 0; i < _n; i++) _frame[i] = _ring[(_pos + i) % _n] * _win[i];
        double now = (double)_samples / _rate;
        double winSum = _n / 2.0;
        for (int k = 0; k < _bank.Length; k++)
        {
            var (f, c0, cLo, cHi) = _bank[k];
            double p = Power(c0);
            double amp = 2 * Math.Sqrt(Math.Max(p, 0)) / winSum;
            if (amp < MinAmp) { _run[k] = 0; continue; }
            double nb = (Power(cLo) + Power(cHi)) / 2 + 1e-18;
            double ratio = p / nb;
            if (ratio >= MinRatio)
            {
                if (++_run[k] == _minRun)
                {
                    _lastSeen[k] = now; _lastRatio[k] = ratio; _lastAmp[k] = amp;
                    CheckSequences(f, now);
                }
            }
            else _run[k] = 0;
        }
    }

    int Idx(int f) => Array.FindIndex(_bank, b => b.freq == f);

    void CheckSequences(int freqJustSeen, double now)
    {
        foreach (var t in Beacons.Tiers)
        {
            if (t.Freqs[2] != freqJustSeen) continue;
            int a = Idx(t.Freqs[0]), b = Idx(t.Freqs[1]), c = Idx(t.Freqs[2]);
            double dbc = _lastSeen[c] - _lastSeen[b], dab = _lastSeen[b] - _lastSeen[a];
            if (dbc < 0.04 || dbc > 0.25 || dab < 0.04 || dab > 0.25) continue;
            if (_lastFire.TryGetValue(t.Id, out var lf) && now - lf < 0.4) continue;
            _lastFire[t.Id] = now;
            double minRatio = new[] { _lastRatio[a], _lastRatio[b], _lastRatio[c] }.Min();
            double minAmp = new[] { _lastAmp[a], _lastAmp[b], _lastAmp[c] }.Min();
            _onTier(t, $"3 тона ок: шаги {dab * 1000:0}/{dbc * 1000:0} мс, уровень {20 * Math.Log10(minAmp):0} dBFS, тон/шум {10 * Math.Log10(minRatio):0} dB");
        }
    }
}
