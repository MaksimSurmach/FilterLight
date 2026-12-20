using System;
using System.Collections.Concurrent;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.SystemEvents;
using FilterLight.Platform.Context;
using FilterLight.Platform.SystemEvents;
using Xunit;

namespace FilterLight.Tests.Bootstrap;

public sealed class ContextBootstrapTests
{
    private static CancellationToken TestCancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task ConfirmedLifetimeAttachesAtEndAndRotationAdvancesGeneration()
    {
        using var workspace = new TestProfile();
        var log = Path.Combine(workspace.Root, "Client.txt");
        File.WriteAllText(log, "old fixture line\n");
        var time = new ManualTime();
        var core = new TestCore(new ConcurrentQueue<string>(), TestProfile.EmptyConfig);
        using var rpc = new HostRpc(core);
        var watch = new GameContextWatch("poe1", 1, TimeSpan.FromMilliseconds(250), rpc,
            new ClientLogTail(workspace.Root), null, null, time);

        await watch.PollAsync(TestCancellation);
        Assert.Empty(core.Observations);
        watch.UpdateSession(new VerifiedLifetime(21, "2026-01-01T01:02:03.1234567Z"));
        await watch.PollAsync(TestCancellation);
        var attached = Assert.Single(core.Observations).Observation;
        Assert.Equal("SessionChanged", attached.GetProperty("reason"u8).GetString());
        Assert.Equal(21u, attached.GetProperty("sessionId"u8).GetProperty("pid"u8).GetUInt32());

        File.AppendAllText(log, "new fixture line\n");
        time.Advance(TimeSpan.FromMilliseconds(250));
        await watch.PollAsync(TestCancellation);
        var firstLines = core.Observations.Last().Observation;
        Assert.Equal("new fixture line", firstLines.GetProperty("lines"u8)[0].GetString());
        Assert.Equal(2, firstLines.GetProperty("sourceGeneration"u8).GetInt32());

        File.Move(log, log + ".previous");
        File.WriteAllText(log, "rotated fixture line\n");
        time.Advance(TimeSpan.FromMilliseconds(250));
        await watch.PollAsync(TestCancellation);
        var packets = core.Observations.ToArray();
        Assert.Equal("Rotation", packets[^2].Observation.GetProperty("reason"u8).GetString());
        Assert.Equal(3, packets[^2].Observation.GetProperty("sourceGeneration"u8).GetInt32());
        Assert.Equal(3, packets[^1].Observation.GetProperty("sourceGeneration"u8).GetInt32());
        Assert.Equal("rotated fixture line", packets[^1].Observation.GetProperty("lines"u8)[0].GetString());

        watch.UpdateSession(null);
        File.AppendAllText(log, "unverified fixture line\n");
        time.Advance(TimeSpan.FromMilliseconds(250));
        await watch.PollAsync(TestCancellation);
        Assert.Equal(packets.Length, core.Observations.Count);
    }

    [Fact]
    public async Task EncodedFramesStayWithinLimitAndPreserveCompleteLines()
    {
        var time = new ManualTime();
        var core = new TestCore(new ConcurrentQueue<string>(), TestProfile.EmptyConfig);
        using var rpc = new HostRpc(core);
        var batch = new TailBatch();
        // JSON expansion makes the first two lines require separate frames.
        var valid = new string('Ω', 6000);
        batch.Complete.AddRange([valid, valid, new string('Ω', 12000), "after oversize"]);
        var watch = new GameContextWatch("poe1", 1, TimeSpan.FromMilliseconds(250), rpc, new FixedTail(batch), null, null, time);
        watch.UpdateSession(new VerifiedLifetime(21, "2026-01-01T01:02:03Z"));
        await watch.PollAsync(TestCancellation);

        Assert.All(core.Observations, packet => Assert.InRange(packet.Bytes, 1, 65536));
        var lines = core.Observations.Where(packet => packet.Observation.GetProperty("kind"u8).ValueEquals("logLines"u8))
            .SelectMany(packet => packet.Observation.GetProperty("lines"u8).EnumerateArray()).Select(line => line.GetString());
        Assert.Equal([valid, valid, "after oversize"], lines);
        Assert.Contains(core.Observations, packet => packet.Observation.TryGetProperty("code"u8, out var code) &&
            code.ValueEquals("source.clientlog.line_too_long"u8));
    }

    [Fact]
    public async Task ApprovedIniObservationPublishesOnlyFilterKeysOnChange()
    {
        using var workspace = new TestProfile();
        var path = Path.Combine(workspace.Root, UserIniReader.Filename(ContextGame.Poe1));
        File.WriteAllText(path, "privateKey=fixture\nitem_filter=generated.filter\n");
        var time = new ManualTime();
        var core = new TestCore(new ConcurrentQueue<string>(), TestProfile.EmptyConfig);
        using var rpc = new HostRpc(core);
        var watch = new GameContextWatch("poe1", 1, TimeSpan.FromMilliseconds(250), rpc, null,
            UserIniReader.ForConfirmedDirectory(workspace.Root), path, time);

        await watch.PollAsync(TestCancellation);
        var ini = Assert.Single(core.Observations).Observation.GetProperty("settings"u8);
        Assert.Equal("generated.filter", ini.GetProperty("itemFilter"u8).GetString());
        Assert.Single(ini.EnumerateObject());
        await watch.PollAsync(TestCancellation);
        Assert.Single(core.Observations);

        File.WriteAllText(path, "item_filter=updated.filter\nitem_filter_loaded_successfully=updated.filter\n");
        await watch.PollAsync(TestCancellation);
        Assert.Equal("updated.filter", core.Observations.Last().Observation.GetProperty("settings"u8)
            .GetProperty("itemFilterLoadedSuccessfully"u8).GetString());
    }

    [Fact]
    public async Task WindowsSignalThreadReportsLocallyAndStopsOnCancellation()
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(TestCancellation);
        stop.CancelAfter(TimeSpan.FromSeconds(5));
        var observed = new TaskCompletionSource<SystemObservation>(TaskCreationOptions.RunContinuationsAsynchronously);
        var worker = WindowsSystemEventThread.RunAsync((value, _) =>
        {
            observed.TrySetResult(value);
            return ValueTask.CompletedTask;
        }, stop.Token);
        Assert.IsType<SystemObservation.NetworkChanged>(await observed.Task.WaitAsync(stop.Token));
        await stop.CancelAsync();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => worker.WaitAsync(TimeSpan.FromSeconds(3), TestCancellation));
    }

    private sealed class ManualTime : TimeProvider
    {
        private DateTimeOffset now = DateTimeOffset.UnixEpoch;
        public override long TimestampFrequency => TimeSpan.TicksPerSecond;
        public override long GetTimestamp() => now.UtcTicks;
        public override DateTimeOffset GetUtcNow() => now;
        internal void Advance(TimeSpan duration) => now += duration;
    }

    private sealed class FixedTail(TailBatch batch) : IClientLogTail
    {
        public Task<TailBatch> PollAsync(ulong session, CancellationToken ct) => Task.FromResult(batch);
    }
}
