using System;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Processes;

namespace FilterLight.Host.Bootstrap;

internal sealed class HostGameActivity(SourceStart source, GameContextWatch? context) : IAsyncDisposable
{
    private CancellationTokenSource? lifetime;
    private Task? pump;
    internal SourceStart Source => source;
    internal GameContextWatch? Context => context;

    internal void Start(CancellationToken ct)
    {
        source.Running?.EnableObservations();
        if (context is null) return;
        lifetime = CancellationTokenSource.CreateLinkedTokenSource(ct);
        pump = context.RunAsync(lifetime.Token);
    }

    internal void StopObservations() => source.Running?.DisableObservations();

    public async ValueTask DisposeAsync()
    {
        StopObservations();
        var detector = source.Running?.DisposeAsync().AsTask() ?? Task.CompletedTask;
        if (lifetime is null)
        {
            await detector.ConfigureAwait(false);
            return;
        }
        try
        {
            await lifetime.CancelAsync().ConfigureAwait(false);
            if (pump is not null) await pump.ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
        finally
        {
            lifetime.Dispose();
            await detector.ConfigureAwait(false);
        }
    }
}

internal sealed class CurrentProcessFacts(Func<IProcessFacts> current) : IProcessFacts
{
    public Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken) => current().SnapshotAsync(cancellationToken);
    public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken) => current().LookupAsync(pid, cancellationToken);
}
