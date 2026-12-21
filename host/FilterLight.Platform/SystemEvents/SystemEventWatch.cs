using System;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;

namespace FilterLight.Platform.SystemEvents;

public enum Reachability
{
    Unknown,
    Reachable,
    Offline,
}

public readonly record struct NetworkReachability(Reachability Lan, Reachability Internet);

public abstract record SystemObservation
{
    public sealed record NetworkChanged(NetworkReachability Reachability) : SystemObservation;
    public sealed record OffsetChanged(int Minutes) : SystemObservation;
    public sealed record Suspended : SystemObservation;
    public sealed record Resumed : SystemObservation;
}

public enum PowerTransition
{
    Suspend,
    Resume,
}

public interface IPowerSignals
{
    IDisposable Subscribe(Action<PowerTransition> handler);
}

internal interface ISystemSignals
{
    IDisposable Subscribe(Action networkChanged, Action<PowerTransition> powerChanged);
    NetworkReachability ReadNetwork();
}

/// <summary>Coalesces OS callbacks and publishes observations off the callback threads.</summary>
public sealed class SystemEventWatch
{
    private static readonly TimeSpan NetworkPollInterval = TimeSpan.FromSeconds(60);
    private readonly ISystemSignals signals;
    private readonly TimeProvider time;

    public SystemEventWatch(IPowerSignals power)
        : this(new WindowsSystemSignals(power), TimeProvider.System)
    {
    }

    internal SystemEventWatch(ISystemSignals signals, TimeProvider time)
    {
        this.signals = signals;
        this.time = time;
    }

    public async Task RunAsync(
        Func<SystemObservation, CancellationToken, ValueTask> publish,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(publish);
        cancellationToken.ThrowIfCancellationRequested();

        var pending = new PendingSignals();
        using var subscription = signals.Subscribe(() => pending.NetworkChanged(announce: true), pending.PowerChanged);
        using var poll = time.CreateTimer(
            _ => pending.NetworkChanged(announce: false), null, NetworkPollInterval, NetworkPollInterval);
        pending.NetworkChanged(announce: true);

        NetworkReachability? lastNetwork = null;
        TimeSpan? lastOffset = null;
        var suspended = false;
        while (await pending.Wake.Reader.WaitToReadAsync(cancellationToken).ConfigureAwait(false))
        {
            cancellationToken.ThrowIfCancellationRequested();
            var update = pending.Take();
            if (update.Power is PowerTransition.Suspend)
            {
                suspended = true;
                await publish(new SystemObservation.Suspended(), cancellationToken).ConfigureAwait(false);
            }
            else if (update.Power is PowerTransition.Resume)
            {
                suspended = false;
                lastNetwork = null;
                await publish(new SystemObservation.Resumed(), cancellationToken).ConfigureAwait(false);
            }

            if (update.ReadNetwork && !suspended)
            {
                cancellationToken.ThrowIfCancellationRequested();
                // Windows caches the local zone even when users switch it while the app runs.
                if (time == TimeProvider.System) TimeZoneInfo.ClearCachedData();
                var offset = time.GetLocalNow().Offset;
                var network = await Task.Run(signals.ReadNetwork, cancellationToken).ConfigureAwait(false);
                if (update.AnnounceNetwork || network != lastNetwork)
                {
                    lastNetwork = network;
                    await publish(new SystemObservation.NetworkChanged(network), cancellationToken).ConfigureAwait(false);
                }
                else if (lastOffset != offset)
                {
                    await publish(new SystemObservation.OffsetChanged((int)offset.TotalMinutes), cancellationToken).ConfigureAwait(false);
                }
                lastOffset = offset;
            }
        }
    }

    private sealed class PendingSignals
    {
        private readonly Lock sync = new();
        private PowerTransition? power;
        private bool readNetwork;
        private bool announceNetwork;

        internal Channel<bool> Wake { get; } = Channel.CreateBounded<bool>(new BoundedChannelOptions(1)
        {
            SingleReader = true,
            AllowSynchronousContinuations = false,
            FullMode = BoundedChannelFullMode.DropWrite,
        });

        internal void NetworkChanged(bool announce)
        {
            lock (sync)
            {
                readNetwork = true;
                announceNetwork |= announce;
                Wake.Writer.TryWrite(true);
            }
        }

        internal void PowerChanged(PowerTransition change)
        {
            lock (sync)
            {
                // A resume still invalidates stale work when both signals were
                // received before the actor could observe the suspend.
                power = change;
                readNetwork = true;
                Wake.Writer.TryWrite(true);
            }
        }

        internal (PowerTransition? Power, bool ReadNetwork, bool AnnounceNetwork) Take()
        {
            lock (sync)
            {
                Wake.Reader.TryRead(out _);
                var update = (power, readNetwork, announceNetwork);
                power = null;
                readNetwork = false;
                announceNetwork = false;
                return update;
            }
        }
    }
}
