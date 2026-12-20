using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Host.Bootstrap;

internal sealed record Drop(string Game, string Name)
{
    public override string ToString() => $"{Game} — {Name}";
    internal static Drop[] Choices(JsonElement document)
    {
        if (!document.TryGetProperty("filters"u8, out var filters) || filters.ValueKind != JsonValueKind.Object) return [];
        return filters.EnumerateObject()
            .Where(game => game.Name is "poe1" or "poe2" && GameSettings.Property(game.Value, "bindings").ValueKind == JsonValueKind.Array)
            .SelectMany(game => game.Value.GetProperty("bindings"u8).EnumerateArray()
                .Select(binding => new Drop(game.Name, GameSettings.Text(binding, "eventName") ?? string.Empty)))
            .Where(drop => drop.Name.Length != 0).Distinct().ToArray();
    }
}

internal sealed partial class HostApplication
{
    private bool emergencyStopFailed;
    internal Task HeartbeatAsync(CancellationToken ct) => rpc.CallAsync("core.hello", [], ct);
    internal Task SetPausedAsync(bool paused, CancellationToken ct) =>
        rpc.CallAsync(paused ? "app.pause" : "app.resume", [], ct);

    internal async Task<Drop[]> DropsAsync(CancellationToken ct) =>
        Drop.Choices(await rpc.CallAsync("config.get", [], ct).ConfigureAwait(false));

    internal Task<JsonElement> TestDropAsync(Drop choice, CancellationToken ct) =>
        rpc.CallAsync("pipeline.testEvent", new Dictionary<string, object>
        {
            ["game"] = choice.Game,
            ["name"] = choice.Name,
            ["type"] = "drop",
            ["confirmed"] = true,
        }, ct);

    internal async Task EmergencyStopAsync()
    {
        foreach (var activity in activities.Values) activity.StopObservations();
        _ = foreground.CancelAsync();
        try { await StopAsync(TimeSpan.FromSeconds(2)).ConfigureAwait(false); }
        catch (Exception ex) when (ex is OperationCanceledException or BootstrapException or FilterLight.Interop.CoreException or
            TimeoutException or System.IO.IOException or UnauthorizedAccessException)
        {
            // The core may be stalled. Source delivery is disabled before offering process restart.
            emergencyStopFailed = true;
        }
    }
}
