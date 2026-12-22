using System;
using System.Collections.Generic;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Detectors.CloudFiles;
using Xunit;

namespace FilterLight.Tests.CloudFiles;

public sealed class CloudSourceTests : IDisposable
{
    private readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("FilterLight-fake-cf-");
    private static readonly CloudSound[] Sounds = [new("test.wav", "owned")];
    private CloudRoot Root(string game = "poe1")
    {
        var path = Path.Combine(folder.FullName, game, "cloudfiles");
        Directory.CreateDirectory(path);
        File.WriteAllBytes(Path.Combine(path, ".filterlight-owner"), Guid.NewGuid().ToByteArray());
        return CloudRoot.Open(folder.FullName, game);
    }
    public void Dispose()
    {
        foreach (var game in new[] { "poe1", "poe2" })
        {
            var path = Path.Combine(folder.FullName, game, "cloudfiles");
            if (!Directory.Exists(path)) continue;
            File.Delete(Path.Combine(path, ".filterlight-owner"));
            Directory.Delete(path);
            Directory.Delete(Path.Combine(folder.FullName, game));
        }
        folder.Delete();
    }

    private sealed class Fake : ICloudApi
    {
        internal RootState State = RootState.Owned;
        internal Action<CloudNotification>? Emit;
        internal int Registers;
        internal bool Fail;
        internal bool RejectDisconnect;
        internal int Inspections;
        internal int Prepared;
        internal RootState AfterRegistration = RootState.Owned;
        internal RootState AfterPreparation = RootState.Owned;
        public RootState Inspect(CloudRoot root)
        {
            Inspections++;
            return State;
        }
        public void Register(CloudRoot root)
        {
            Registers++;
            if (Fail) throw new IOException();
            State = AfterRegistration;
        }
        public long PrepareVerified(CloudRoot root, CloudSound sound)
        {
            State = AfterPreparation;
            return 21 + Prepared++;
        }
        public IDisposable Connect(CloudRoot root, Action<CloudNotification> receive, Action failure)
        {
            Emit = receive;
            return new Stop(this);
        }
        private sealed class Stop(Fake owner) : IDisposable
        {
            public void Dispose()
            {
                if (owner.RejectDisconnect) throw new IOException();
                owner.Emit = null;
            }
        }
    }

    [Fact]
    public async Task EmptySoundSetCannotConnectWithoutOwnershipCheck()
    {
        var api = new Fake();
        await using var source = new CloudSource(Root(), _ => Assert.Fail(), api);
        Assert.Equal(CloudStatus.Unavailable, await source.StartAsync([], 1, TestContext.Current.CancellationToken));
        Assert.Null(api.Emit);
    }

    [Theory]
    [InlineData(RootState.Owned, 1, 0)]
    [InlineData(RootState.Missing, 2, 1)]
    public async Task SingleProbeChecksOwnershipAgainOnlyAfterRegistration(RootState state, int inspections, int registrations)
    {
        var api = new Fake { State = state };
        await using var source = new CloudSource(Root(), _ => Assert.Fail(), api);
        Assert.Equal(CloudStatus.Running, await source.StartAsync(Sounds, 1, TestContext.Current.CancellationToken));
        Assert.Equal(inspections, api.Inspections);
        Assert.Equal(registrations, api.Registers);
        Assert.Equal(1, api.Prepared);
    }

    [Fact]
    public async Task UnconfirmedRegistrationNeverPreparesOrConnects()
    {
        var api = new Fake { State = RootState.Missing, AfterRegistration = RootState.Foreign };
        await using var source = new CloudSource(Root(), _ => Assert.Fail(), api);
        Assert.Equal(CloudStatus.ForeignRoot, await source.StartAsync(Sounds, 1, TestContext.Current.CancellationToken));
        Assert.Equal(0, api.Prepared);
        Assert.Null(api.Emit);
    }

    [Theory]
    [InlineData(RootState.Foreign, CloudStatus.ForeignRoot)]
    [InlineData(RootState.Missing, CloudStatus.RootMissing)]
    public async Task OwnershipLossBetweenSoundsStopsPreparation(RootState state, CloudStatus expected)
    {
        var api = new Fake { AfterPreparation = state };
        await using var source = new CloudSource(Root(), _ => Assert.Fail(), api);
        CloudSound[] sounds = [Sounds[0], new("second.wav", "second")];
        Assert.Equal(expected, await source.StartAsync(sounds, 1, TestContext.Current.CancellationToken));
        Assert.Equal(0, api.Registers);
        Assert.Equal(1, api.Prepared);
        Assert.Null(api.Emit);
    }

    [Fact]
    public async Task OpenCallbackCopiesProcessInformationAndExcludesProviderSelf()
    {
        var api = new Fake();
        var seen = new List<CloudOpen>();
        await using var source = new CloudSource(Root(), seen.Add, api);
        Assert.Equal(CloudStatus.Running, await source.StartAsync(Sounds, 5, TestContext.Current.CancellationToken));
        var observedAt = DateTimeOffset.UtcNow;
        api.Emit!(new(21, (uint)Environment.ProcessId, null, "test.wav", observedAt));
        api.Emit(new(44, 100, null, "unlisted.wav", observedAt));
        Assert.Empty(seen);
        api.Emit(new(21, 101, "reader.exe", "test.wav", observedAt));
        var fact = Assert.Single(seen);
        Assert.Equal("reader.exe", fact.ImagePath);
        Assert.Equal(101U, fact.ProcessId);
        Assert.Equal(5UL, fact.Generation);
        Assert.Equal("owned", fact.FileId);
        Assert.Equal(observedAt, fact.ObservedAt);
    }

    [Fact]
    public async Task ManagedExceptionStaysInsideCallback()
    {
        var api = new Fake();
        await using var source = new CloudSource(Root(), _ => throw new InvalidOperationException(), api);
        await source.StartAsync(Sounds, 1, TestContext.Current.CancellationToken);
        api.Emit!(new(21, null, null, "test.wav", DateTimeOffset.UtcNow));
        Assert.Equal("source.cloudfiles.callback_failed", source.ProblemCode);
        Assert.Equal(1, source.CallbackFailures);
    }

    [Fact]
    public async Task ExternalRootRemovalTriggersRecheck()
    {
        var api = new Fake();
        await using var source = new CloudSource(Root(), _ => Assert.Fail(), api);
        await source.StartAsync(Sounds, 1, TestContext.Current.CancellationToken);
        api.State = RootState.Missing;
        Assert.Equal(CloudStatus.RootMissing, await source.RecheckAsync(TestContext.Current.CancellationToken));
        Assert.Equal("source.cloudfiles.root_missing", source.ProblemCode);
    }

    [Fact]
    public async Task FailedDisconnectKeepsCallbackAliveForRetry()
    {
        var api = new Fake { RejectDisconnect = true };
        await using var source = new CloudSource(Root(), _ => Assert.Fail(), api);
        await source.StartAsync(Sounds, 1, TestContext.Current.CancellationToken);
        await Assert.ThrowsAsync<IOException>(() => source.StopAsync(TestContext.Current.CancellationToken));
        Assert.NotNull(api.Emit);
        api.RejectDisconnect = false;
        await source.StopAsync(TestContext.Current.CancellationToken);
        Assert.Null(api.Emit);
    }

    [Fact]
    public async Task OneGameRootFailureIsIsolated()
    {
        var api = new Fake();
        var bad = new Fake { State = RootState.Missing, Fail = true };
        var facts = new List<CloudOpen>();
        await using var first = new CloudSource(Root(), facts.Add, api);
        await using var second = new CloudSource(Root("poe2"), _ => Assert.Fail(), bad);
        await first.StartAsync(Sounds, 1, TestContext.Current.CancellationToken);
        Assert.Equal(CloudStatus.Unavailable, await second.StartAsync(Sounds, 1, TestContext.Current.CancellationToken));
        api.Emit!(new(21, null, null, "test.wav", DateTimeOffset.UtcNow));
        Assert.Single(facts);
        Assert.Equal(CloudStatus.Running, first.Status);
    }

    [Fact]
    public async Task ForeignRootIsNeverUpdated()
    {
        var api = new Fake { State = RootState.Foreign };
        await using var source = new CloudSource(Root(), _ => Assert.Fail(), api);
        Assert.Equal(CloudStatus.ForeignRoot, await source.StartAsync(Sounds, 1, TestContext.Current.CancellationToken));
        Assert.Equal(0, api.Registers);
        Assert.Null(api.Emit);
    }

    [Fact]
    public void ExistingUnmarkedDirectoryCannotBeAdopted()
    {
        Directory.CreateDirectory(Path.Combine(folder.FullName, "poe1", "cloudfiles"));
        Assert.Throws<IOException>(() => CloudRoot.Open(folder.FullName, "poe1"));
    }
}
