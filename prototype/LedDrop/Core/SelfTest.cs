using System.IO.Pipes;
using System.Media;
using LedDrop.Detectors;

namespace LedDrop.Core;

/// <summary>Actions that imitate the game from inside LedDrop itself, to prove each detector is wired up.</summary>
public static class SelfTest
{
    public static async Task OpenFilesAsync()
    {
        Bus.IncludeSelf = true;
        Bus.Info("selftest", "самотест: открываю каждый маячок из LedDrop (как будто это игра)");
        try
        {
            foreach (var g in Game.All.Where(g => g.Exists))
                foreach (var t in Beacons.Tiers)
                {
                    foreach (var dir in new[] { g.PlainDir, g.CloudDir, g.ProjDir })
                    {
                        var p = Path.Combine(dir, t.Id + ".wav");
                        try
                        {
                            var b = await Task.Run(() => File.ReadAllBytes(p));
                            Bus.Info("selftest", $"{g.Name} {Path.GetFileName(dir)}/{t.Id}.wav прочитан, {b.Length} байт, совпадает={b.AsSpan().SequenceEqual(Beacons.Wav(t))}");
                        }
                        catch (Exception ex) { Bus.Info("selftest", $"{g.Name} {Path.GetFileName(dir)}/{t.Id}.wav: {ex.Message}"); }
                    }
                    try
                    {
                        using var c = new NamedPipeClientStream(".", g.PipeName(t.Id), PipeDirection.In);
                        await c.ConnectAsync(1000);
                        using var ms = new MemoryStream();
                        await c.CopyToAsync(ms);
                        Bus.Info("selftest", $"{g.Name} pipe {t.Id}: получено {ms.Length} байт");
                    }
                    catch (Exception ex) { Bus.Info("selftest", $"{g.Name} pipe {t.Id}: {ex.Message}"); }
                }
            await Task.Delay(800);
        }
        finally { Bus.IncludeSelf = false; }
    }

    public static async Task PlayBeaconsAsync(AudioDetector audio)
    {
        var wasRunning = audio.Running;
        audio.ListenSelf = true;
        if (!wasRunning) audio.Start();
        Bus.Info("selftest", "самотест: включаю захват звука LedDrop и проигрываю t1..t4");
        await Task.Delay(3000); // let the capture start
        foreach (var t in Beacons.Tiers)
        {
            await Task.Run(() => { using var sp = new SoundPlayer(new MemoryStream(Beacons.Wav(t))); sp.PlaySync(); });
            await Task.Delay(400);
        }
        await Task.Delay(1000);
        audio.ListenSelf = false;
        if (!wasRunning) audio.Stop();
    }
}
