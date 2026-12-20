using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Detectors.CloudFiles;
using FilterLight.Platform.Detectors.Oplock;

namespace FilterLight.Platform.Probes;

public enum DetectorKind { CloudFiles, Oplock }
public enum ProbeOutcome { Detected, Unavailable, TimedOut, HelperFailed }
public readonly record struct ProbeResult(ProbeOutcome Outcome, int? Helper = null, uint? Reader = null);

public sealed partial class EnvironmentProbe
{
    private const string Name = "_probe.wav";
    private const string Marker = ".filterlight-owner";
    private static readonly TimeSpan Deadline = TimeSpan.FromSeconds(2);
    private static string Stage(string folder, bool plain)
    {
        CloudRoot.EnsureLocal(folder);
        var marker = Path.Combine(folder, Marker);
        if (plain && !Directory.Exists(folder))
        {
            Directory.CreateDirectory(folder);
            using var file = new FileStream(marker, FileMode.CreateNew, FileAccess.Write);
            file.Write(Guid.NewGuid().ToByteArray());
        }
        LocalFiles.Validate(marker);
        if (new FileInfo(marker).Length != 16) throw new IOException("Missing ownership.");
        var path = Path.Combine(folder, Name);
        LocalFiles.Validate(path);
        using var sample = typeof(AudioImporter).Assembly.GetManifestResourceStream("DefaultWhistle")!;
        if (!File.Exists(path))
        {
            using var output = new FileStream(path, FileMode.CreateNew, FileAccess.Write);
            sample.CopyTo(output);
        }
        else
        {
            using var existing = LocalFiles.Read(path);
            if (existing.Length != sample.Length) throw new IOException("Unexpected probe content.");
            byte[] expected = new byte[sample.Length], actual = new byte[expected.Length];
            sample.ReadExactly(expected);
            existing.ReadExactly(actual);
            if (!expected.AsSpan().SequenceEqual(actual)) throw new IOException("Unexpected probe content.");
        }
        return path;
    }

    public async Task<ProbeResult> ProbeOpenAsync(DetectorKind kind, OwnedSound probe, CancellationToken ct)
    {
        var (sounds, game) = probe;
        if (game is not ("poe1" or "poe2")) throw new ArgumentOutOfRangeException(nameof(probe));
        if (!Path.IsPathFullyQualified(sounds)) throw new ArgumentException("Expected confirmed directory.", nameof(probe));
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(Deadline);
        var token = timeout.Token;
        var opens = Channel.CreateBounded<uint>(8);
        try
        {
            token.ThrowIfCancellationRequested();
            if (kind == DetectorKind.CloudFiles)
            {
                var root = CloudRoot.Open(sounds, game);
                var path = Stage(root.DirectoryPath, false);
                await using var source = new CloudSource(root, open =>
                {
                    if (open.ProcessId is uint pid) opens.Writer.TryWrite(pid);
                });
                if (await source.StartAsync([new(Name, Name)], 1, token).ConfigureAwait(false) != CloudStatus.Running)
                    return new(ProbeOutcome.Unavailable);
                return await RunAsync(path, opens.Reader, true, token).ConfigureAwait(false);
            }
            var directory = Path.Combine(sounds, game, "plain");
            var plain = Stage(directory, true);
            await using var watch = new OplockWatch(directory, Name, Name, 1,
                _ => opens.Writer.TryWrite(0), _ => opens.Writer.TryComplete());
            while (!watch.Armed)
            {
                if (watch.Completion.IsCompleted) return new(ProbeOutcome.Unavailable);
                await Task.Delay(5, token).ConfigureAwait(false);
            }
            return await RunAsync(plain, opens.Reader, false, token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested) { return new(ProbeOutcome.TimedOut); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or DllNotFoundException or EntryPointNotFoundException or ChannelClosedException)
        {
            return new(ProbeOutcome.Unavailable);
        }
        catch (Win32Exception) { return new(ProbeOutcome.HelperFailed); }
    }

    private static async Task<ProbeResult> RunAsync(string path, ChannelReader<uint> opens, bool requirePid, CancellationToken ct)
    {
        var info = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "FilterLight.exe"))
        {
            CreateNoWindow = true,
            UseShellExecute = false,
            ArgumentList = { "--probe", path }
        };
        ct.ThrowIfCancellationRequested();
        using var child = Process.Start(info);
        if (child == null) return new(ProbeOutcome.HelperFailed);
        try
        {
            await child.WaitForExitAsync(ct).ConfigureAwait(false);
            if (child.ExitCode != 0) return new(ProbeOutcome.HelperFailed, child.Id);
            while (true)
            {
                uint observed = await opens.ReadAsync(ct).ConfigureAwait(false);
                if (!requirePid || observed == child.Id)
                    return new(ProbeOutcome.Detected, child.Id, requirePid ? observed : null);
            }
        }
        finally
        {
            if (!child.HasExited)
            {
                try { child.Kill(); }
                catch (InvalidOperationException) when (child.HasExited) { /* Raced a normal exit. */ }
            }
        }
    }
}
