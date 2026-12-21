using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Messages;

namespace FilterLight.Host.Notifications;

internal sealed record HistoryOptions(string Level, int Days, int LimitMiB)
{
    internal static HistoryOptions Read(JsonElement value)
    {
        int ReadNumber(string key, int fallback, int min, int max)
        {
            var field = GameSettings.Property(value, key);
            return field.ValueKind == JsonValueKind.Number && field.TryGetInt32(out int n) && n >= min && n <= max ? n : fallback;
        }
        return new(GameSettings.Text(value, "level") ?? "info", ReadNumber("days", 7, 1, 30), ReadNumber("limitMiB", 100, 10, 1000));
    }
}

// Input is an allowlist of counters and enums. Never persist user-defined labels or log lines.
internal sealed class DiagnosticHistory(string directory, TimeProvider time)
{
    private HistoryOptions? policy;
    private (int Count, Severity Severity, string Mode, int Games, DateTimeOffset? Event)? previous;
    private DateTimeOffset nextMaintenance;
    private DateTimeOffset nextSample;
    private string? path;
    private long remaining;
    private DateTimeOffset retryAfter;
    private bool available = true;

    internal async Task<bool> RecordAsync(NotificationTray tray, HistoryOptions options, CancellationToken ct)
    {
        var now = time.GetUtcNow();
        if (!available && now < retryAfter) return false;
        var mode = tray.Mode is "Live" or "LogOnly" or "Paused" ? tray.Mode : "Unknown";
        var details = options.Level is "debug" or "trace";
        var sample = (tray.Count, tray.Severity, mode, Games: details ? tray.Games.Count : 0, Event: details ? tray.LatestEventAt : null);
        bool maintain = policy != options || now >= nextMaintenance;
        bool log = options.Level switch
        {
            "error" => tray.Severity is Severity.Error or Severity.Critical,
            "warn" => tray.Severity is Severity.Warning or Severity.Error or Severity.Critical,
            _ => true,
        };
        bool write = log && (sample != previous || options.Level == "trace" && now >= nextSample || policy != options);
        previous = sample;
        if (!maintain && !write) return available;
        try
        {
            await Task.Run(() =>
            {
                GameSettings.CreateDirectory(directory);
                if (maintain || remaining < 512)
                {
                    remaining = options.LimitMiB * 1024L * 1024 - 512;
                    foreach (var file in new DirectoryInfo(directory).EnumerateFiles("*.flhistory")
                        .Where(f => Guid.TryParseExact(Path.GetFileNameWithoutExtension(f.Name), "N", out _) &&
                            !f.Attributes.HasFlag(FileAttributes.ReparsePoint)).OrderByDescending(f => f.LastWriteTimeUtc))
                    {
                        ct.ThrowIfCancellationRequested();
                        if (file.LastWriteTimeUtc < now.UtcDateTime.AddDays(-options.Days) || file.Length > remaining)
                            file.Delete();
                        else remaining -= file.Length;
                    }
                    path = Path.Combine(directory, $"{Guid.NewGuid():N}.flhistory");
                    policy = options;
                    nextMaintenance = now.AddHours(1);
                }
                if (!write) return;
                var entry = JsonSerializer.Serialize(new { utc = now, mode, problems = sample.Count, severity = sample.Severity.ToString(), games = sample.Games, lastEventAt = sample.Event });
                File.AppendAllText(GameSettings.LocalPath(path!), entry + Environment.NewLine);
                remaining -= System.Text.Encoding.UTF8.GetByteCount(entry + Environment.NewLine);
                nextSample = now.AddSeconds(10);
            }, ct).ConfigureAwait(false);
            available = true;
            return true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or InvalidDataException)
        {
            available = false;
            policy = null;
            retryAfter = now.AddMinutes(1);
            return false;
        }
    }
}
