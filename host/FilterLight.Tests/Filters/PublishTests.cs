using System;
using System.IO;
using System.Collections.Concurrent;
using System.Text.Json;
using FilterLight.Interop;
using FilterLight.Platform.Probes;
using FilterLight.Tests.Bootstrap;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Filters;
using Xunit;

namespace FilterLight.Tests.Filters;

public sealed class PublishTests : IDisposable
{
    private readonly string root = Directory.CreateTempSubdirectory().FullName;
    private static CancellationToken Token => TestContext.Current.CancellationToken;
    private string Original => Path.Combine(root, "input.filter");
    private string Destination => Path.Combine(root, "generated.filter");
    private FilterPublisher Publisher => new(GameId.Poe1, root, Original, Destination, new AudioImporter());
    public PublishTests() => File.WriteAllText(Original, "Show");
    public void Dispose() => Directory.Delete(root, true);

    private GenerationPlan Plan(string? input = null, FilterPublisher? owner = null)
    {
        var id = Guid.NewGuid();
        var directory = (owner ?? Publisher).SoundDirectory(id);
        var a = Path.Combine(directory, "a.wav");
        var b = Path.Combine(directory, "b.wav");
        var filter = Encoding.UTF8.GetBytes($"Show\n CustomAlertSound \"{a}\"\nShow\n CustomAlertSound \"{b}\"\n");
        return new(GameId.Poe1, id, filter, Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(Original))),
            [new("a", a, new()), new("b", b, new(input))]);
    }

    private async Task<GenerationPlan> Publish()
    {
        var plan = Plan();
        Assert.Null((await Publisher.PublishAsync(plan, Token)).Error);
        Assert.Equal(plan.FilterBytes, File.ReadAllBytes(Destination));
        Assert.Equal("Show", File.ReadAllText(Original));
        return plan;
    }

    [Fact]
    public async Task MonitorDetectsChangesWithoutOpeningWatchedAudioAndRespectsEventPolicy()
    {
        var publisher = new FilterPublisher(GameId.Poe1, root, Original, Destination, new AudioImporter())
        {
            RepairAllowed = name => name != "a",
        };
        Assert.False(publisher.HasPublishedCopy());
        var plan = await Publish();
        Assert.True(publisher.HasPublishedCopy());
        Assert.NotNull(await publisher.ReadActiveGenerationAsync(Token));
        var watched = plan.Sounds[0].OwnedWavPath;
        using (File.Open(watched, FileMode.Open, FileAccess.Read, FileShare.None))
            Assert.False(publisher.AssetsChanged());
        File.Delete(watched);
        Assert.True(publisher.AssetsChanged());
        await Assert.ThrowsAsync<InvalidDataException>(() => publisher.ReadActiveGenerationAsync(Token));
        Assert.False(File.Exists(watched));
        Assert.Equal(Integrity.Restored, (await publisher.RestoreSoundAsync("a", Token)).State);
        Assert.NotNull(await publisher.ReadActiveGenerationAsync(Token));
        File.AppendAllText(Original, "\n# source edit");
        Assert.True(publisher.AssetsChanged());
        Assert.False((await publisher.ReadActiveGenerationAsync(Token))!.FilterCurrent);
        File.AppendAllText(Destination, "\n# private user edit");
        Assert.True(publisher.AssetsChanged());
        Assert.False(publisher.HasPublishedCopy());
        File.Delete(Destination);
        Assert.True(publisher.HasPublishedCopy());
    }

    [Fact]
    public void RecoveryWaitsForStableSnapshotsAndDoesNotLoopOnRejectedInput()
    {
        var watch = new FilterRecovery();
        Assert.False(watch.Ready(FilterRecovery.Digest(Original), TimeSpan.FromSeconds(0)));
        File.WriteAllText(Original, "");
        Assert.False(watch.Ready(FilterRecovery.Digest(Original), TimeSpan.FromSeconds(1)));
        File.WriteAllText(Original, "Show\n    BaseType");
        Assert.False(watch.Ready(FilterRecovery.Digest(Original), TimeSpan.FromSeconds(2)));
        File.AppendAllText(Original, " Orb\n");
        var final = FilterRecovery.Digest(Original);
        Assert.False(watch.Ready(final, TimeSpan.FromMilliseconds(3000)));
        Assert.False(watch.Ready(final, TimeSpan.FromMilliseconds(5999)));
        Assert.True(watch.Ready(final, TimeSpan.FromMilliseconds(6000)));
        Assert.False(watch.Ready(final, TimeSpan.FromMilliseconds(9000)));
        Assert.False(watch.Ready(null, TimeSpan.FromSeconds(12)));
        Assert.False(watch.Ready(final, TimeSpan.FromMilliseconds(15000)));
    }

    [Fact]
    public void FailedAutomaticPublicationCanRecoverOnTheNextEdit()
    {
        var watch = new FilterRecovery();
        string? digest = FilterRecovery.Digest(Original);
        Assert.False(watch.Ready(digest, TimeSpan.Zero));
        Assert.True(watch.Ready(digest, TimeSpan.FromSeconds(3)));
        Assert.Equal("filter.source_changed", FilterRecovery.PublicationFault(digest, "filter.publish_failed"));
        Assert.Equal("filter.publish_failed", FilterRecovery.PublicationFault(null, "filter.publish_failed"));
        Assert.False(watch.Ready(digest, TimeSpan.FromSeconds(6)));
        File.AppendAllText(Original, "\n# saved again");
        digest = FilterRecovery.Digest(Original);
        Assert.False(watch.Ready(digest, TimeSpan.FromSeconds(9)));
        Assert.True(watch.Ready(digest, TimeSpan.FromSeconds(12)));
    }

    [Fact]
    public async Task RealRecoveryPathHandlesDetectorFailureBeforePlanningAndKeepsThePreviousCopy()
    {
        var current = await Publish();
        var install = Path.Combine(root, "unrelated");
        var settings = JsonSerializer.SerializeToElement(new
        {
            schemaVersion = 1,
            revision = 1,
            commitId = "fixture-native-bootstrap",
            games = new { poe1 = new { enabled = true, installPath = install, myGamesPath = root } },
            filters = new
            {
                poe1 = new
                {
                    source = new { kind = "local", path = Original },
                    generatedName = Path.GetFileName(Destination),
                    regeneration = "automatic",
                    bindings = new[] { new { blockId = "first", eventName = "currency" } }
                }
            },
            targets = Array.Empty<object>(),
            pipelines = Array.Empty<object>(),
        });
        var order = new ConcurrentQueue<string>();
        var store = new TestConfig(order) { Primary = JsonSerializer.SerializeToUtf8Bytes(settings) };
        CoreClient? client = null;
        await using var application = new HostApplication(callback => client = new CoreClient(callback), store,
            new TestSecrets(), new TestSources(order, announceDetector: true), root, _ => new TestProcesses("unused", "other"));
        await application.StartAsync(Token);
        using var rpc = new HostRpc(client!);
        var standard = GameSettings.Read(settings, "poe1", root);
        Assert.Equal("auto", standard.Mode);
        var available = new FailedProbe(true, standard.Sounds);
        var chooser = new WindowsGameSources(available, new AudioImporter(), root);
        var automatic = await chooser.ChooseAsync(standard, 1, rpc, false, Token);
        Assert.Equal("cloudfiles", automatic.Detector);
        Assert.Equal(Path.Combine(root, "FilterLight", "sounds", "poe1"), automatic.Game.Sounds);
        Assert.Equal(1, available.Count);
        var manual = await chooser.ChooseAsync(standard with { ManualSounds = true }, 1, rpc, false, Token);
        Assert.Equal("oplock", manual.Detector);
        Assert.Equal(standard.Sounds, manual.Game.Sounds);
        Assert.Equal(2, available.Count);
        var probe = new FailedProbe();
        var adapter = new WindowsGameSources(probe, new AudioImporter(), root);
        var game = GameSettings.Read(settings, "poe1", root) with { Sounds = root };
        File.AppendAllText(Original, "\n# saved\n");
        var rearm = await adapter.ReplaceAsync(game, 2, 1, false, rpc, Token);
        Assert.True(rearm.ProbeFailed);
        Assert.Equal("host.capability_missing", rearm.Fault);
        var publish = await adapter.ReplaceAsync(game with { RecoveryHash = FilterRecovery.Digest(Original) }, 3, 1, true, rpc, Token);
        Assert.True(publish.ProbeFailed);
        Assert.Equal("filter.source_changed", publish.Fault);
        Assert.Equal(4, probe.Count);
        var retry = new FilterRecovery();
        var interval = TimeSpan.FromSeconds(60);
        Assert.True(retry.ProbeDue(TimeSpan.Zero, interval));
        Assert.False(retry.ProbeDue(interval - TimeSpan.FromMilliseconds(1), interval));
        Assert.True(retry.ProbeDue(interval, interval));
        Assert.Equal(current.FilterBytes, File.ReadAllBytes(Destination));
        Assert.Equal(current.Generation, (await Publisher.ReadActiveGenerationAsync(Token))!.Id);
        await application.StopAsync(TimeSpan.FromSeconds(5));
    }

    [Fact]
    public async Task MovingSoundsRequiresTheVerifiedPreviousCopy()
    {
        await Publish();
        var next = new FilterPublisher(GameId.Poe1, Path.Combine(root, "next"), Original, Destination, new AudioImporter())
        { PreviousPublisher = Publisher };
        Assert.True(Publisher.OwnsCurrentCopy());
        Assert.Null((await next.PublishAsync(Plan(owner: next), Token)).Error);
        Assert.True(next.OwnsCurrentCopy());
        Assert.False(Publisher.OwnsCurrentCopy());
        File.WriteAllText(Destination, "user data");
        Assert.False(next.OwnsCurrentCopy());
        Assert.NotNull((await next.PublishAsync(Plan(owner: next), Token)).Error);
        Assert.Equal("user data", File.ReadAllText(Destination));
    }

    private sealed class FailedProbe(bool detect = false, string? unsupported = null) : IEnvironmentProbe
    {
        internal int Count { get; private set; }
        public Task<EnvironmentFacts> InspectAsync(GamePaths paths, CancellationToken ct) =>
            Task.FromResult(new EnvironmentFacts(true, true, true, false, true, true, true, true)
            { Location = paths.Sounds == unsupported ? CloudLocation.UnsupportedVolume : CloudLocation.Outside });

        public Task<ProbeResult> ProbeOpenAsync(DetectorKind kind, OwnedSound probe, CancellationToken ct)
        {
            Count++;
            return Task.FromResult(new ProbeResult(detect ? ProbeOutcome.Detected : ProbeOutcome.TimedOut));
        }

        public Task<IntegrityReport> CheckFilterAsync(IFilterPublisher publisher, GameId game, CancellationToken ct) =>
            publisher.CheckAsync(game, ct);
    }

    [Fact]
    public async Task DetectorFailureOrConcurrentSourceEditDoesNotCommitTheStagedCopy()
    {
        var initial = await Publish();
        var candidate = Plan();
        var result = await Publisher.PublishAsync(candidate, () =>
        {
            Assert.True(File.Exists(candidate.Sounds[0].OwnedWavPath));
            Assert.Equal(initial.FilterBytes, File.ReadAllBytes(Destination));
            return Task.FromResult<string?>("source.oplock.rearm_delayed");
        }, Token);
        Assert.Equal("source.oplock.rearm_delayed", result.Error);
        var changed = await Publisher.PublishAsync(Plan(), () =>
        {
            File.AppendAllText(Original, "\n# another save");
            return Task.FromResult<string?>(null);
        }, Token);
        Assert.Equal("filter.publish_failed", changed.Error);
        Assert.Equal(initial.FilterBytes, File.ReadAllBytes(Destination));
        Assert.Equal(initial.Generation, (await Publisher.ReadActiveGenerationAsync(Token))!.Id);
    }

    [Fact]
    public async Task ReopenDistinguishesUnchangedReplacedAndMissingFilterWithoutRepublishing()
    {
        var plan = await Publish();
        Assert.True((await Publisher.ReadActiveGenerationAsync(Token))!.FilterCurrent);
        File.WriteAllText(Original, "Show\n    Rarity Unique");
        Assert.False((await Publisher.ReadActiveGenerationAsync(Token))!.FilterCurrent);
        Assert.Equal(plan.FilterBytes, File.ReadAllBytes(Destination));
        File.Delete(Destination);
        Assert.Null(await Publisher.ReadActiveGenerationAsync(Token));
        Assert.False(File.Exists(Destination));
    }

    [Fact]
    public async Task MissingSoundIsRestoredAndDamagedBackupIsIsolated()
    {
        var plan = await Publish();
        var a = plan.Sounds[0].OwnedWavPath;
        var b = plan.Sounds[1].OwnedWavPath;
        var expected = File.ReadAllBytes(a);
        File.Delete(a);
        File.Delete(Path.Combine(Publisher.BackupDirectory(plan.Generation), "b.wav"));
        File.WriteAllText(b, "damaged");
        File.Delete(Original);
        var report = await Publisher.CheckAsync(GameId.Poe1, Token);
        Assert.False(report.FilterCurrent);
        Assert.Equal(Integrity.Restored, report.Sounds[0].State);
        Assert.Equal("sound.restore_failed", report.Sounds[1].Error);
        Assert.Equal(expected, File.ReadAllBytes(a));
        Assert.Equal("damaged", File.ReadAllText(b));
    }

    [Fact]
    public async Task UnchangedPlainFileDoesNotRequireADataOpen()
    {
        var plan = await Publish();
        using var locked = File.Open(plan.Sounds[0].OwnedWavPath, FileMode.Open, FileAccess.Read, FileShare.None);
        var report = await Publisher.CheckAsync(GameId.Poe1, Token);
        Assert.All(report.Sounds, check => Assert.Equal(Integrity.Healthy, check.State));
    }

    [Fact]
    public async Task PreviewReadsVerifiedBackupWithoutOpeningTheWatchedFile()
    {
        var plan = await Publish();
        var path = plan.Sounds[0].OwnedWavPath;
        var expected = File.ReadAllBytes(path);
        using var locked = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.None);
        Assert.Equal(expected, await Publisher.ReadSoundBackupAsync("a", Token));
        File.WriteAllText(Path.Combine(Publisher.BackupDirectory(plan.Generation), "a.wav"), "not the owned backup");
        await Assert.ThrowsAsync<InvalidDataException>(() => Publisher.ReadSoundBackupAsync("a", Token));
    }

    [Fact]
    public async Task RestoreRepairsOnlyTheNamedOwnedSound()
    {
        var plan = await Publish();
        File.Delete(plan.Sounds[0].OwnedWavPath);
        File.Delete(plan.Sounds[1].OwnedWavPath);
        Assert.Equal(Integrity.Restored, (await Publisher.RestoreSoundAsync("a", Token)).State);
        Assert.True(File.Exists(plan.Sounds[0].OwnedWavPath));
        Assert.False(File.Exists(plan.Sounds[1].OwnedWavPath));
    }

    [Fact]
    public async Task CleanupRequiresConfirmedIdleAndPreservesCurrentAndPrevious()
    {
        var old = await Publish();
        var previous = await Publish();
        var active = await Publish();
        Assert.True((await Publisher.CleanupAsync(() => false, Token)).Deferred);
        Assert.True(File.Exists(old.Sounds[0].OwnedWavPath));
        Assert.Equal(new CleanupReport(1, false), await Publisher.CleanupAsync(() => true, Token));
        Assert.False(File.Exists(old.Sounds[0].OwnedWavPath));
        Assert.True(File.Exists(previous.Sounds[0].OwnedWavPath));
        Assert.True(File.Exists(active.Sounds[0].OwnedWavPath));
        Assert.Equal(active.FilterBytes, File.ReadAllBytes(Destination));
    }

    [Fact]
    public async Task ConcurrentCleanupCannotCrossPublicationEvenAcrossInstances()
    {
        var oldest = await Publish();
        await Publish();
        await Publish();
        var paused = new PausedImporter();
        var writer = new FilterPublisher(GameId.Poe1, root, Original, Destination, paused);
        var publishing = writer.PublishAsync(Plan(), Token);
        await paused.Started.Task.WaitAsync(Token);
        try
        {
            Assert.Equal(new CleanupReport(0, true), await Publisher.CleanupAsync(() => true, Token));
            Assert.True(File.Exists(oldest.Sounds[0].OwnedWavPath));
            Assert.False((await writer.CheckAsync(GameId.Poe1, Token)).FilterCurrent);
        }
        finally { paused.Resume.TrySetResult(); }
        Assert.Null((await publishing).Error);
        Assert.Equal(2, (await Publisher.CleanupAsync(() => true, Token)).Removed);
        Assert.True((await Publisher.CheckAsync(GameId.Poe1, Token)).FilterCurrent);
    }

    private sealed class PausedImporter : IAudioImporter
    {
        internal TaskCompletionSource Started { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        internal TaskCompletionSource Resume { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);

        public async Task<ImportedSound> ImportAsync(ApprovedAudioInput input, CancellationToken ct)
        {
            Started.TrySetResult();
            await Resume.Task.WaitAsync(ct);
            return await new AudioImporter().ImportAsync(input, ct);
        }
    }

    [Fact]
    public async Task CleanupRefusesMixedOrUnverifiedFolders()
    {
        var mixed = await Publish();
        var damaged = await Publish();
        var extra = Path.Combine(Publisher.SoundDirectory(mixed.Generation), "user.txt");
        File.WriteAllText(extra, "retain");
        File.WriteAllText(damaged.Sounds[0].OwnedWavPath, "changed");
        await Publish();
        await Publish();
        Assert.Equal(new CleanupReport(0, true), await Publisher.CleanupAsync(() => true, Token));
        Assert.Equal("retain", File.ReadAllText(extra));
        Assert.True(File.Exists(mixed.Sounds[1].OwnedWavPath));
        Assert.True(File.Exists(damaged.Sounds[1].OwnedWavPath));
    }

    [Fact]
    public async Task BusySoundIsNotOverwritten()
    {
        var a = (await Publish()).Sounds[0].OwnedWavPath;
        File.WriteAllText(a, "damaged");
        using (File.Open(a, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
        {
            Assert.Equal(Integrity.Busy, (await Publisher.CheckAsync(GameId.Poe1, Token)).Sounds[0].State);
            Assert.Equal("damaged", File.ReadAllText(a));
        }
        Assert.Equal(Integrity.Restored, (await Publisher.CheckAsync(GameId.Poe1, Token)).Sounds[0].State);
    }

    [Fact]
    public async Task InterruptedPublishPreservesPreviousSet()
    {
        var first = await Publish();
        var next = Plan();
        using (File.OpenRead(Destination))
            Assert.Equal("filter.publish_failed", (await Publisher.PublishAsync(next, Token)).Error);
        Assert.True(File.Exists(next.Sounds[1].OwnedWavPath));
        Assert.Equal(first.FilterBytes, File.ReadAllBytes(Destination));
        File.Delete(first.Sounds[0].OwnedWavPath);
        Assert.Equal(Integrity.Restored, (await Publisher.CheckAsync(GameId.Poe1, Token)).Sounds[0].State);
        await Publish();
        Assert.True(File.Exists(first.Sounds[0].OwnedWavPath));
    }

    [Fact]
    public async Task FakeWavAndStaleSourcesDoNotReplaceWorkingGeneration()
    {
        var first = await Publish();
        var fake = Path.Combine(root, "fake.wav");
        File.WriteAllText(fake, "not a sound");
        Assert.Equal("sound.invalid_audio", (await Publisher.PublishAsync(Plan(fake), Token)).Error);
        var stale = Plan();
        File.AppendAllText(Original, "\nHide");
        Assert.Equal("filter.publish_failed", (await Publisher.PublishAsync(stale, Token)).Error);
        Assert.Equal(first.FilterBytes, File.ReadAllBytes(Destination));
        Assert.All((await Publisher.CheckAsync(GameId.Poe1, Token)).Sounds, s => Assert.Equal(Integrity.Healthy, s.State));
    }

    [Fact]
    public async Task UnownedOutputIsNeverOverwritten()
    {
        File.WriteAllText(Destination, "user filter");
        Assert.Equal("filter.publish_failed", (await Publisher.PublishAsync(Plan(), Token)).Error);
        Assert.Equal("user filter", File.ReadAllText(Destination));
    }
}
