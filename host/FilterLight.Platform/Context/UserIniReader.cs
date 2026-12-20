using System;
using System.IO;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Context;

public enum ContextGame { Poe1, Poe2 }
public sealed class IniObservation(string? selected = null, string? loaded = null)
{
    public string? Selected { get; } = selected;
    public string? Loaded { get; } = loaded;
}
public interface IUserIniReader
{
    Task<IniObservation> ReadApprovedKeysAsync(ContextGame game, CancellationToken ct);
}

public sealed class UserIniReader : IUserIniReader
{
    private readonly string documents;
    public UserIniReader() : this(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments)) { }
    internal UserIniReader(string documents) => this.documents = documents;

    public async Task<IniObservation> ReadApprovedKeysAsync(ContextGame game, CancellationToken ct)
    {
        var path = game switch
        {
            ContextGame.Poe1 => Path.Combine(documents, "My Games", "Path of Exile", "production_Config.ini"),
            ContextGame.Poe2 => Path.Combine(documents, "My Games", "Path of Exile 2", "poe2_production_Config.ini"),
            _ => throw new ArgumentOutOfRangeException(nameof(game))
        };
        try
        {
            using var file = ContextFiles.Open(path);
            if (file.Length is <= 0 or > 1024 * 1024) return new();
            var data = new byte[file.Length];
            await file.ReadExactlyAsync(data, ct).ConfigureAwait(false);
            if (file.Length != data.Length) return new();
            return Extract(data);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or DecoderFallbackException)
        {
            return new();
        }
    }

    private static IniObservation Extract(ReadOnlySpan<byte> data)
    {
        if (data.StartsWith(Encoding.UTF8.Preamble)) data = data[Encoding.UTF8.Preamble.Length..];
        var strict = new UTF8Encoding(false, true);
        string? selected = null, loaded = null;
        foreach (var range in data.Split((byte)'\n'))
        {
            var line = data[range];
            int i = line.IndexOf((byte)'=');
            if (i < 0 || line.Length > 65536) continue;
            var key = line[..i].Trim((byte)' ');
            if (key.SequenceEqual("item_filter"u8))
            {
                if (selected != null) return new();
                selected = strict.GetString(line[(i + 1)..]).Trim();
            }
            if (key.SequenceEqual("item_filter_loaded_successfully"u8))
            {
                if (loaded != null) return new();
                loaded = strict.GetString(line[(i + 1)..]).Trim();
            }
        }
        return new(selected, loaded);
    }
}
