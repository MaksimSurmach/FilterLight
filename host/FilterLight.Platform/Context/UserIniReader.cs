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
    private readonly bool useConfirmedDirectory;
    public UserIniReader() : this(Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments)) { }
    internal UserIniReader(string documents) : this(documents, false) { }

    private UserIniReader(string documents, bool useConfirmedDirectory)
    {
        this.documents = documents;
        this.useConfirmedDirectory = useConfirmedDirectory;
    }

    public static UserIniReader ForConfirmedDirectory(string directory) => new(directory, true);

    public static string Filename(ContextGame game) => game switch
    {
        ContextGame.Poe1 => "production_Config.ini",
        ContextGame.Poe2 => "poe2_production_Config.ini",
        _ => throw new ArgumentOutOfRangeException(nameof(game)),
    };

    public async Task<IniObservation> ReadApprovedKeysAsync(ContextGame game, CancellationToken ct)
    {
        var directory = useConfirmedDirectory ? documents : game switch
        {
            ContextGame.Poe1 => Path.Combine(documents, "My Games", "Path of Exile"),
            ContextGame.Poe2 => Path.Combine(documents, "My Games", "Path of Exile 2"),
            _ => throw new ArgumentOutOfRangeException(nameof(game))
        };
        try
        {
            using var file = ContextFiles.Open(Path.Combine(directory, Filename(game)));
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
