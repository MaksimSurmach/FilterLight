using System;
using System.IO;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;
using NAudio.Wave;
using Xunit;

namespace FilterLight.Tests.Audio;

public sealed class AudioTests : IDisposable
{
    private readonly string path = Path.Combine(Path.GetTempPath(), Guid.NewGuid() + ".mp3");
    private readonly AudioImporter importer = new();
    public void Dispose() => File.Delete(path);
    private Task<ImportedSound> Import() => importer.ImportAsync(new(path), TestContext.Current.CancellationToken);

    [Fact]
    public async Task ValidPcmAndMp3NormalizeToWav()
    {
        var original = await importer.ImportAsync(new(), TestContext.Current.CancellationToken);
        using var wav = new WaveFileReader(new MemoryStream(original.Wave));
        MediaFoundationEncoder.EncodeToMp3(wav, path, 128000);
        using var decoded = new WaveFileReader(new MemoryStream((await Import()).Wave));
        Assert.Equal(16, decoded.WaveFormat.BitsPerSample);
        Assert.Equal(48000, decoded.WaveFormat.SampleRate);
        Assert.True(decoded.Length > 0);
    }

    [Theory]
    [InlineData(399, false, false)]
    [InlineData(400, true, false)]
    [InlineData(24000, true, false)]
    [InlineData(24001, true, true)]
    [InlineData(80000, true, true)]
    [InlineData(80001, false, false)]
    public async Task DurationBoundaries(int frames, bool valid, bool warning)
    {
        using (var writer = new WaveFileWriter(path, new WaveFormat(8000, 16, 1)))
            writer.Write(new byte[frames * 2], 0, frames * 2);
        if (!valid)
        {
            await Assert.ThrowsAsync<InvalidAudioException>(Import);
            return;
        }
        var result = await Import();
        Assert.Equal(warning ? "sound.too_long_for_reliable_detection" : null, result.Warning);
        using var normalized = new WaveFileReader(new MemoryStream(result.Wave));
        Assert.Equal(48000, normalized.WaveFormat.SampleRate);
    }

    [Fact]
    public async Task FloatingPointWaveIsRejected()
    {
        using (var file = new WaveFileWriter(path, WaveFormat.CreateIeeeFloatWaveFormat(44100, 1)))
            file.Write(new byte[44100], 0, 44100);
        await Assert.ThrowsAsync<InvalidAudioException>(Import);
    }

    [Theory]
    [InlineData(7999, 1, false)]
    [InlineData(8000, 2, true)]
    [InlineData(44100, 1, true)]
    [InlineData(48000, 2, true)]
    [InlineData(48001, 1, false)]
    [InlineData(44100, 3, false)]
    public async Task ChannelsAndRate(int rate, int channels, bool valid)
    {
        using (var file = new WaveFileWriter(path, new WaveFormat(rate, 16, channels)))
            file.Write(new byte[rate * channels * 2], 0, rate * channels * 2);
        if (!valid)
        {
            await Assert.ThrowsAsync<InvalidAudioException>(Import);
            return;
        }
        using var normalized = new WaveFileReader(new MemoryStream((await Import()).Wave));
        Assert.Equal(rate == 44100 ? rate : 48000, normalized.WaveFormat.SampleRate);
        Assert.Equal(channels, normalized.WaveFormat.Channels);
    }

    [Fact]
    public async Task SizeAndTruncation()
    {
        var bytes = (await importer.ImportAsync(new(), TestContext.Current.CancellationToken)).Wave;
        File.WriteAllBytes(path, bytes[..^1]);
        await Assert.ThrowsAsync<InvalidAudioException>(Import);
        int start = bytes.Length;
        Array.Resize(ref bytes, AudioImporter.Limit);
        "JUNK"u8.CopyTo(bytes.AsSpan(start));
        BitConverter.GetBytes(bytes.Length - start - 8).CopyTo(bytes, start + 4);
        BitConverter.GetBytes(bytes.Length - 8).CopyTo(bytes, 4);
        File.WriteAllBytes(path, bytes);
        await Import();
        Array.Resize(ref bytes, bytes.Length + 1);
        BitConverter.GetBytes(bytes.Length - 8).CopyTo(bytes, 4);
        File.WriteAllBytes(path, bytes);
        await Assert.ThrowsAsync<InvalidAudioException>(Import);
    }
}
