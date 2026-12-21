using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Messages;
using FilterLight.Platform.Diagnostics;
using FilterLight.Platform.Foreground;

namespace FilterLight.Host.Notifications;

internal enum HostProblem
{
    WebviewUnavailable,
    EventLogUnavailable,
    CoreUnresponsive,
    UiBindFailed,
    UiSetupUnavailable,
}

internal sealed record NotificationEpisode(string Id, RenderedMessage Message, IReadOnlyList<string> Actions);
internal sealed record NotificationTray(int Count, Severity Severity, string Mode, IReadOnlyList<string> Games,
    DateTimeOffset? LatestEventAt, string? LatestEventName);
internal sealed record NotificationView(NotificationTray Tray, IReadOnlyList<NotificationEpisode> Critical, bool GameFullscreen, HistoryOptions History, AppLanguage Language);

internal sealed class NotificationRouter
{
    private readonly Func<string, Dictionary<string, object>, CancellationToken, Task<JsonElement>> call;
    private readonly IForegroundWindow foreground;
    private readonly IEventSink events;
    private readonly IMessageCatalog catalog;
    private AppLanguage? language;
    private bool eventLogUnavailable;
    private bool reportedEventLogUnavailable;

    internal NotificationRouter(HostRpc rpc, IForegroundWindow foreground, IEventSink events, IMessageCatalog catalog)
        : this(rpc.CallAsync, foreground, events, catalog) { }

    internal NotificationRouter(Func<string, Dictionary<string, object>, CancellationToken, Task<JsonElement>> call,
        IForegroundWindow foreground, IEventSink events, IMessageCatalog catalog)
    {
        this.call = call;
        this.foreground = foreground;
        this.events = events;
        this.catalog = catalog;
    }

    /// <summary>Called by the serialized host notification pump.</summary>
    internal async Task<NotificationView> PollAsync(bool allowModal, CancellationToken ct)
    {
        Dictionary<string, object> fields = new() { ["allowModal"] = allowModal };
        if (foreground.Read(ct) is { } active)
        {
            fields["foreground"] = new { pid = active.Pid, processStartTime = HostRpc.Utc(active.ProcessStartTime), fullscreen = active.Fullscreen };
        }

        JsonElement response = await call("notifications.poll", fields, ct).ConfigureAwait(false);
        string? setting = GameSettings.Text(response, "language");
        if (language?.Code != AppLanguage.Resolve(setting, System.Globalization.CultureInfo.CurrentUICulture.Name))
            language = new AppLanguage(setting, catalog);
        var critical = response.GetProperty("critical"u8).EnumerateArray()
            .Where(item => ParseSeverity(item) == Severity.Critical)
            .Select(Render)
            .ToArray();

        bool attempted = false;
        bool unavailable = false;
        foreach (var item in response.GetProperty("eventLog"u8).EnumerateArray())
        {
            var severity = ParseSeverity(item);
            if (severity is not (Severity.Error or Severity.Critical)) continue;

            NotificationEpisode entry = Render(item);
            var osSeverity = severity == Severity.Critical ? EventSeverity.Critical : EventSeverity.Error;
            var result = await events.WriteAsync(new ProblemEpisode(entry.Id, entry.Message.Code, osSeverity, entry.Message.Text), ct)
                .ConfigureAwait(false);
            attempted = true;
            unavailable |= result == EventWriteResult.Unavailable;
        }

        if (attempted) eventLogUnavailable = unavailable;
        if (reportedEventLogUnavailable != eventLogUnavailable)
        {
            try
            {
                await ReportAsync(HostProblem.EventLogUnavailable, eventLogUnavailable, ct).ConfigureAwait(false);
                reportedEventLogUnavailable = eventLogUnavailable;
            }
            catch (Exception exception) when (HostCallbacks.ExpectedReplyFailure(exception))
            {
                // Retry the typed warning or recovery fact on the next poll.
                // Event Log writes already attempted are not repeated.
            }
        }

        return new NotificationView(
            ReadTray(response.GetProperty("tray"u8)),
            critical,
            response.GetProperty("gameFullscreen"u8).GetBoolean(), HistoryOptions.Read(GameSettings.Property(response, "history")), language);
    }

    internal async Task ReportAsync(HostProblem kind, bool active, CancellationToken ct)
    {
        var label = kind switch
        {
            HostProblem.WebviewUnavailable => "webviewUnavailable",
            HostProblem.EventLogUnavailable => "eventLogUnavailable",
            HostProblem.CoreUnresponsive => "coreUnresponsive",
            HostProblem.UiBindFailed => "uiBindFailed",
            HostProblem.UiSetupUnavailable => "uiSetupUnavailable",
            _ => throw new ArgumentOutOfRangeException(nameof(kind)),
        };

        await call("notifications.report", new() { ["kind"] = label, ["active"] = active }, ct).ConfigureAwait(false);
    }

    private NotificationEpisode Render(JsonElement item)
    {
        var id = RequiredString(item, "id");
        var code = RequiredString(item, "code");
        var severity = ParseSeverity(item);
        var details = item.GetProperty("details"u8).EnumerateObject()
            .ToDictionary(property => property.Name, property => property.Value, StringComparer.Ordinal);
        string[] actions = item.GetProperty("actions"u8).EnumerateArray()
            .Select(action => RequiredString(action, "kind"))
            .ToArray();
        return new NotificationEpisode(id, (language?.Messages ?? catalog).Render(code, severity, details), actions);
    }

    private static NotificationTray ReadTray(JsonElement tray)
    {
        var latest = tray.GetProperty("latestEvent"u8);
        DateTimeOffset? at = null;
        string? name = null;
        if (latest.ValueKind == JsonValueKind.Object)
        {
            if (latest.GetProperty("time"u8).TryGetDateTimeOffset(out var observed)) at = observed;
            name = latest.GetProperty("name"u8).GetString();
        }

        string[] games = tray.GetProperty("games"u8).EnumerateArray()
            .Select(game => game.GetString())
            .OfType<string>()
            .ToArray();
        return new NotificationTray(
            tray.GetProperty("count"u8).GetInt32(), ParseSeverity(tray), RequiredString(tray, "mode"), games, at, name);
    }

    private static string RequiredString(JsonElement item, string name) =>
        item.GetProperty(name).GetString() ?? throw new InvalidDataException("Invalid notification response.");

    private static Severity ParseSeverity(JsonElement item) => item.GetProperty("severity"u8).GetString() switch
    {
        "Warning" => Severity.Warning,
        "Error" => Severity.Error,
        "Critical" => Severity.Critical,
        _ => Severity.Unknown,
    };
}
