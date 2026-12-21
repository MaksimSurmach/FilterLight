using System;
using System.Buffers.Binary;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using NAudio.Wave;
using NAudio.Wave.SampleProviders;

namespace FilterLight.Platform.Audio;

// Constructed by the trusted host only. Uploaded assets must already be resolved locally.
public sealed record ApprovedAudioInput(string? LocalFile = null);
public sealed record ImportedSound(byte[] Wave, string? Warning);
public sealed class InvalidAudioException() : Exception("sound.invalid_audio");
public interface IAudioImporter
{
    Task<ImportedSound> ImportAsync(ApprovedAudioInput input, CancellationToken ct);
}

public sealed class AudioImporter : IAudioImporter
{
    public const int Limit = 5 * 1024 * 1024;

    public Task<ImportedSound> ImportAsync(ApprovedAudioInput input, CancellationToken ct) =>
        Task.Run(() => Import(input, ct), ct);

    private static ImportedSound Import(ApprovedAudioInput input, CancellationToken ct)
    {
        try
        {
            using var source = input.LocalFile is { } path
                ? LocalFiles.Read(path)
                : typeof(AudioImporter).Assembly.GetManifestResourceStream("DefaultWhistle")!;
            if (source.Length is < 12 or > Limit) throw new InvalidAudioException();
            byte[] data = new byte[source.Length];
            source.ReadExactly(data);
            using var memory = new MemoryStream(data, writable: false);
            using WaveStream reader = Open(memory, data);
            var f = reader.WaveFormat;
            if (f.Encoding != WaveFormatEncoding.Pcm || f.SampleRate is < 8000 or > 48000 ||
                f.Channels is < 1 or > 2 || f.BitsPerSample is not (8 or 16 or 24 or 32) ||
                f.BlockAlign != f.Channels * f.BitsPerSample / 8 ||
                f.AverageBytesPerSecond != f.SampleRate * f.BlockAlign)
                throw new InvalidAudioException();

            // Bound actual decoded bytes even if container metadata lies.
            using var pcm = new MemoryStream();
            byte[] buffer = new byte[f.BlockAlign * 4096];
            int count;
            while ((count = reader.Read(buffer, 0, buffer.Length)) > 0)
            {
                ct.ThrowIfCancellationRequested();
                if (pcm.Length + count > 10 * f.AverageBytesPerSecond) throw new InvalidAudioException();
                pcm.Write(buffer, 0, count);
            }
            if (pcm.Length * 20 < f.AverageBytesPerSecond || pcm.Length % f.BlockAlign != 0 ||
                (reader is WaveFileReader && pcm.Length != reader.Length)) throw new InvalidAudioException();
            string? warning = pcm.Length > 3 * f.AverageBytesPerSecond ? "sound.too_long_for_reliable_detection" : null;
            // Only reuse the bytes after full validation. A float round trip can change PCM samples.
            if (reader is WaveFileReader && f.BitsPerSample == 16 && f.SampleRate is 44100 or 48000)
                return new(data, warning);
            pcm.Position = 0;
            using var raw = new RawSourceWaveStream(pcm, f);
            var samples = raw.ToSampleProvider();
            if (f.SampleRate is not (44100 or 48000))
                samples = new WdlResamplingSampleProvider(samples, 48000);
            using var output = new MemoryStream();
            WaveFileWriter.WriteWavFileToStream(output, samples.ToWaveProvider16());
            return new(output.ToArray(), warning);
        }
        catch (Exception ex) when (ex is not (OperationCanceledException or OutOfMemoryException or InvalidAudioException))
        {
            // Codec and I/O errors can contain private paths.
            throw new InvalidAudioException();
        }
    }

    private static WaveStream Open(MemoryStream stream, byte[] data)
    {
        if (data.AsSpan().StartsWith("RIFF"u8))
        {
            if (BinaryPrimitives.ReadUInt32LittleEndian(data.AsSpan(4)) != data.Length - 8 ||
                !data.AsSpan(8).StartsWith("WAVE"u8)) throw new InvalidAudioException();
            return new WaveFileReader(stream);
        }
        var frame = Mp3Frame.LoadFromStream(stream);
        if (frame?.MpegLayer != MpegLayer.Layer3 || !(data.AsSpan().StartsWith("ID3"u8) || frame.FileOffset == 0))
            throw new InvalidAudioException();
        stream.Position = 0;
        return new StreamMediaFoundationReader(stream);
    }
}

public static partial class LocalFiles
{
    [LibraryImport("ntdll.dll")]
    private static partial sbyte RtlSetThreadPlaceholderCompatibilityMode(sbyte mode);

    internal static void ValidateOriginal(string path)
    {
        // Windows may hide placeholder attributes. Limit the override to this synchronous
        // metadata check and restore the worker thread's previous mode before returning.
        const sbyte exposePlaceholders = 2;
        var previous = RtlSetThreadPlaceholderCompatibilityMode(exposePlaceholders);
        if (previous < 0) throw new IOException("Cannot verify local audio.");
        try
        {
            for (int i = 3; i <= path.Length; i++)
            {
                if (i != path.Length && path[i] != Path.DirectorySeparatorChar) continue;
                var attributes = File.GetAttributes(path[..i]);
                if ((attributes & (FileAttributes.ReparsePoint | FileAttributes.Offline | FileAttributes.Device)) != 0 ||
                    attributes.HasFlag(FileAttributes.Directory) != (i < path.Length))
                    throw new IOException("Expected a regular local audio file.");
            }
            Validate(path);
        }
        finally { _ = RtlSetThreadPlaceholderCompatibilityMode(previous); }
    }

    public static void Validate(string path)
    {
        if (!Path.IsPathFullyQualified(path) || !char.IsAsciiLetter(path[0]) || path[1] != ':' ||
            path.AsSpan(2).Contains(':') || Path.GetFullPath(path) != path || new FileInfo(path).LinkTarget != null)
            throw new IOException("Expected an approved local path.");
        for (var parent = Directory.GetParent(path); parent != null; parent = parent.Parent)
            if (parent.LinkTarget != null) throw new IOException("Unexpected linked directory.");
    }

    public static FileStream Read(string path)
    {
        Validate(path);
        return new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
    }
}
