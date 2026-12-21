using System;
using System.Globalization;
using System.Net.Http;
using System.Reflection;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Host.Tray;

/// <summary>Portable builds offer a link to a fixed repository, never a command or URL from a feed.</summary>
internal static class ReleaseCheck
{
    internal const string Releases = "https://github.com/MaksimSurmach/FilterLight/releases";
    internal const string Unavailable = "Unable to check GitHub Releases. Check your connection and try again later.";
    internal static readonly string Installed = typeof(ReleaseCheck).Assembly
        .GetCustomAttribute<AssemblyInformationalVersionAttribute>()!.InformationalVersion.Split('+')[0];

    internal static async Task<string?> FindAsync(HttpClient client, string installed, CancellationToken ct)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get,
            "https://api.github.com/repos/MaksimSurmach/FilterLight/releases?per_page=30");
        request.Headers.UserAgent.ParseAdd("FilterLight/0.2");
        using var response = await client.SendAsync(request, ct).ConfigureAwait(false);
        response.EnsureSuccessStatusCode();
        using var json = JsonDocument.Parse(await response.Content.ReadAsByteArrayAsync(ct).ConfigureAwait(false));
        if (json.RootElement.ValueKind != JsonValueKind.Array || Parse(installed) is not { } current)
            throw new JsonException();
        string? result = null;
        var best = current;
        foreach (var release in json.RootElement.EnumerateArray())
        {
            if (release.ValueKind != JsonValueKind.Object ||
                !release.TryGetProperty("draft"u8, out var draft) || draft.ValueKind != JsonValueKind.False ||
                !release.TryGetProperty("prerelease"u8, out var preview) ||
                preview.ValueKind is not (JsonValueKind.True or JsonValueKind.False) ||
                !release.TryGetProperty("tag_name"u8, out var tag) || tag.ValueKind != JsonValueKind.String ||
                tag.GetString() is not { Length: > 1 and < 64 } name || name[0] != 'v' ||
                Parse(name[1..]) is not { } candidate || candidate <= best ||
                preview.GetBoolean() != (candidate.Revision != int.MaxValue) ||
                (current.Revision == int.MaxValue && preview.GetBoolean()) ||
                !release.TryGetProperty("assets"u8, out var assets) || assets.ValueKind != JsonValueKind.Array)
                continue;
            foreach (var asset in assets.EnumerateArray())
            {
                if (asset.ValueKind != JsonValueKind.Object || !asset.TryGetProperty("name"u8, out var file) ||
                    file.ValueKind != JsonValueKind.String || file.GetString() != $"FilterLight-{name[1..]}-win-x64.exe") continue;
                best = candidate;
                result = name;
                break;
            }
        }
        return result;
    }

    // Only the two release formats produced by our build are eligible.
    private static Version? Parse(string text)
    {
        var parts = text.Split("-preview.", StringSplitOptions.None);
        int revision = int.MaxValue;
        if (parts.Length > 2 || !Version.TryParse(parts[0], out var version) ||
            version.Build < 0 || version.Revision >= 0 || version.ToString() != parts[0]) return null;
        if (parts.Length == 2 && (!int.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out revision) ||
            revision is 0 or int.MaxValue || revision.ToString(CultureInfo.InvariantCulture) != parts[1])) return null;
        return new Version(version.Major, version.Minor, version.Build, revision);
    }
}
