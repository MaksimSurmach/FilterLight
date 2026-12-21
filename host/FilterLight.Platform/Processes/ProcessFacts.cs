using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Processes;

public sealed class ProcessFact(uint pid, DateTimeOffset processStartTime, string executablePath)
{
    public uint Pid { get; } = pid;
    public DateTimeOffset ProcessStartTime { get; } = processStartTime;
    public string ExecutablePath { get; } = executablePath;
}

public sealed record ProcessSnapshot(
    DateTimeOffset StartedAt,
    IReadOnlyList<ProcessFact> Processes,
    IReadOnlyList<uint> UninspectedPids);

public enum ProcessFactsFault
{
    AccessDenied,
    Unavailable,
}

public sealed class ProcessFactsException(ProcessFactsFault fault)
    : Exception("Windows process facts could not be read.")
{
    public ProcessFactsFault Fault { get; } = fault;
}

public interface IProcessFacts
{
    Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken);

    /// <summary>Returns null when the process has exited or is missing.</summary>
    Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken);
}

public abstract record ProcessWatchUpdate
{
    public sealed record Observed(ProcessSnapshot Snapshot) : ProcessWatchUpdate;
    public sealed record Failed(ProcessFactsFault Fault) : ProcessWatchUpdate;
}

/// <summary>Polls sequentially off the core loop. The recipient owns session decisions.</summary>
public sealed class ProcessWatcher(IProcessFacts facts, Func<TimeSpan>? interval = null)
{
    public static TimeSpan PollInterval { get; } = TimeSpan.FromSeconds(1);

    public async Task<ProcessWatchUpdate> PollAsync(CancellationToken cancellationToken)
    {
        try
        {
            var snapshot = await facts.SnapshotAsync(cancellationToken).ConfigureAwait(false);
            return new ProcessWatchUpdate.Observed(snapshot);
        }
        catch (ProcessFactsException exception)
        {
            return new ProcessWatchUpdate.Failed(exception.Fault);
        }
    }

    public async Task RunAsync(
        Func<ProcessWatchUpdate, CancellationToken, ValueTask> publish,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(publish);

        using var timer = new PeriodicTimer(interval?.Invoke() ?? PollInterval);
        do
        {
            cancellationToken.ThrowIfCancellationRequested();
            var update = await PollAsync(cancellationToken).ConfigureAwait(false);
            await publish(update, cancellationToken).ConfigureAwait(false);
            if (interval?.Invoke() is { } period && period != timer.Period) timer.Period = period;
        }
        while (await timer.WaitForNextTickAsync(cancellationToken).ConfigureAwait(false));
    }
}
