using System;
using System.Buffers.Binary;
using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Detectors.CloudFiles;
using Xunit;

namespace FilterLight.Tests.CloudFiles;

// These tests launch the production apphost with short OS probe deadlines.
// Keep competing fixture processes out of that window without relaxing the deadlines.
[CollectionDefinition(DisableParallelization = true)]
public sealed class NativeDetectorGroup;

[Collection<NativeDetectorGroup>]
public sealed class NativeCloudTests(ITestOutputHelper log)
{
    [Fact]
    public async Task ProviderDisconnectsWhenItsParentChannelCloses()
    {
        var folder = Directory.CreateTempSubdirectory("FilterLight-Cf-provider-exit-");
        CloudRoot? owned = null;
        bool registered = false;
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        limit.CancelAfter(TimeSpan.FromSeconds(8));
        var ct = limit.Token;
        try
        {
            owned = CloudRoot.Open(folder.FullName, "poe1");
            new WindowsCloudApi().Register(owned);
            registered = true;
            var start = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "FilterLight.exe"))
            {
                ArgumentList = { CloudProviderProcess.Argument },
                UseShellExecute = false,
                CreateNoWindow = true,
                RedirectStandardInput = true,
                RedirectStandardOutput = true,
            };
            using var child = Process.Start(start) ?? throw new InvalidOperationException();
            using var input = child.StandardInput;
            using var output = child.StandardOutput;
            try
            {
                var request = JsonSerializer.SerializeToUtf8Bytes(new { Directory = owned.DirectoryPath, owned.Identity, HostPid = Environment.ProcessId });
                var header = new byte[4];
                BinaryPrimitives.WriteInt32LittleEndian(header, request.Length);
                await input.BaseStream.WriteAsync(header, ct);
                await input.BaseStream.WriteAsync(request, ct);
                var ready = new byte[1];
                await output.BaseStream.ReadExactlyAsync(ready, ct).AsTask().WaitAsync(ct);
                Assert.Equal(1, ready[0]);

                input.Close();
                await child.WaitForExitAsync(ct);
                Assert.Equal(0, child.ExitCode);
                using var next = CloudProviderProcess.Connect(owned, _ => Assert.Fail(), () => Assert.Fail());
            }
            finally
            {
                if (!child.HasExited) child.Kill();
            }
        }
        finally
        {
            if (registered && owned is not null)
                WindowsCloudApi.Check(NativeCloud.CfUnregisterSyncRoot(owned.DirectoryPath));
            folder.Delete(recursive: true);
        }
    }

    [Fact]
    public async Task UnexpectedProviderExitNotifiesHost()
    {
        var folder = Directory.CreateTempSubdirectory("FilterLight-Cf-provider-");
        CloudRoot? owned = null;
        bool registered = false;
        var token = TestContext.Current.CancellationToken;
        try
        {
            owned = CloudRoot.Open(folder.FullName, "poe1");
            var api = new WindowsCloudApi();
            api.Register(owned);
            registered = true;
            var lost = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            using var provider = CloudProviderProcess.Connect(owned, _ => Assert.Fail(),
                () => lost.TrySetResult(Thread.CurrentThread.IsThreadPoolThread));
            Assert.NotEqual(Environment.ProcessId, provider.ProcessId);
            using var child = Process.GetProcessById(provider.ProcessId);
            child.Kill();
            await child.WaitForExitAsync(token).WaitAsync(TimeSpan.FromSeconds(5), token);
            Assert.False(await lost.Task.WaitAsync(TimeSpan.FromSeconds(5), token));
        }
        finally
        {
            if (registered && owned is not null)
                WindowsCloudApi.Check(NativeCloud.CfUnregisterSyncRoot(owned.DirectoryPath));
            folder.Delete(recursive: true);
        }
    }

    [Fact]
    public async Task IsolatedRootLookupPreservesAncestorAndIdentityChecks()
    {
        var folder = Directory.CreateTempSubdirectory("FilterLight-Cf-lookup-");
        CloudRoot? owned = null;
        bool registered = false;
        var token = TestContext.Current.CancellationToken;
        try
        {
            Assert.Equal(Platform.Probes.CloudLocation.Outside, SyncRootQuery.Location(folder.FullName, token));
            Assert.Throws<IOException>(() => SyncRootQuery.QueryDirectory("relative"));
            owned = CloudRoot.Open(folder.FullName, "poe1");
            var api = new WindowsCloudApi();
            Assert.Equal(RootState.Missing, api.Inspect(owned));
            api.Register(owned);
            registered = true;
            var child = Directory.CreateDirectory(Path.Combine(owned.DirectoryPath, "deeper", "sounds"));

            Assert.Equal(RootState.Owned, api.Inspect(owned));
            Assert.Equal(RootState.Foreign, SyncRootQuery.InspectOwnedRoot(owned.DirectoryPath, [1]));
            var probe = new Platform.Probes.EnvironmentProbe();
            Assert.False((await probe.InspectAsync(new(child.FullName, folder.FullName), token)).OutsideSyncRoots);
            Assert.Throws<IOException>(() => CloudRoot.Open(child.FullName, "poe2"));
        }
        finally
        {
            if (registered && owned is not null)
                WindowsCloudApi.Check(NativeCloud.CfUnregisterSyncRoot(owned.DirectoryPath));
            folder.Delete(recursive: true);
        }
    }

    [Fact]
    public async Task IsolatedLookupExitsIfTheRequestPipeStaysOpen()
    {
        var token = TestContext.Current.CancellationToken;
        var start = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "FilterLight.exe"))
        {
            ArgumentList = { SyncRootQuery.Argument },
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
        };
        using var child = Process.Start(start) ?? throw new InvalidOperationException();
        using var input = child.StandardInput;
        using var output = child.StandardOutput;
        try
        {
            await child.WaitForExitAsync(token).WaitAsync(TimeSpan.FromSeconds(8), token);
            Assert.Equal(2, child.ExitCode);
            Assert.Equal(string.Empty, await output.ReadToEndAsync(token));
        }
        finally
        {
            if (!child.HasExited) child.Kill();
        }
    }

    private static async Task<uint> ReadAsync(string path, byte[] expected, CancellationToken token)
    {
        var start = new ProcessStartInfo("node") { RedirectStandardOutput = true, UseShellExecute = false, CreateNoWindow = true };
        start.ArgumentList.Add("-e");
        start.ArgumentList.Add("process.stdout.write(require('node:fs').readFileSync(process.argv[1]).toString('base64'))");
        start.ArgumentList.Add(path);
        using var helper = Process.Start(start) ?? throw new InvalidOperationException();
        try
        {
            var output = helper.StandardOutput.ReadToEndAsync(token);
            await helper.WaitForExitAsync(token).WaitAsync(TimeSpan.FromSeconds(5), token);
            Assert.Equal(0, helper.ExitCode);
            Assert.Equal(expected, Convert.FromBase64String(await output));
            return (uint)helper.Id;
        }
        finally { if (!helper.HasExited) helper.Kill(); }
    }

    [Fact]
    public async Task DisconnectPreservesReadableBytes()
    {
        var token = TestContext.Current.CancellationToken;
        var folder = Directory.CreateTempSubdirectory("FilterLight-Cf-");
        CloudRoot? owned = null;
        var api = new WindowsCloudApi();
        try
        {
            owned = CloudRoot.Open(folder.FullName, "poe1");
            var sound = new CloudSound("probe.wav", "probe");
            var path = Path.Combine(owned.DirectoryPath, sound.Name);
            var bytes = await File.ReadAllBytesAsync(Path.Combine(AppContext.BaseDirectory, "default-whistle.wav"), token);
            await File.WriteAllBytesAsync(path, bytes, token);
            Assert.Equal(RootState.Missing, api.Inspect(owned));
            api.Register(owned);
            Assert.Equal(RootState.Owned, api.Inspect(owned));
            log.WriteLine("Temporary provider registration confirmed.");
            var id = owned.PrepareOwnedSound(api, sound);
            Assert.Equal(id, owned.PrepareOwnedSound(api, sound));
            var opened = new TaskCompletionSource<CloudOpen>(TaskCreationOptions.RunContinuationsAsynchronously);
            int hostOpens = 0;
            await using var source = new CloudSource(owned, fact =>
            {
                if (fact.ProcessId == Environment.ProcessId) Interlocked.Increment(ref hostOpens);
                if (fact.ImagePath?.EndsWith("node.exe", StringComparison.OrdinalIgnoreCase) == true) opened.TrySetResult(fact);
            });
            Assert.Equal(CloudStatus.Running, await source.StartAsync([sound], 9, token));
            GC.Collect();
            Assert.Equal(bytes, await File.ReadAllBytesAsync(path, token));
            var pid = await ReadAsync(path, bytes, token);
            var fact = await opened.Task.WaitAsync(TimeSpan.FromSeconds(3), token);
            Assert.Equal(pid, fact.ProcessId);
            Assert.NotNull(fact.ImagePath);
            Assert.True(Path.IsPathFullyQualified(fact.ImagePath));
            Assert.Equal(9UL, fact.Generation);
            Assert.Equal("probe", fact.FileId);
            Assert.EndsWith("probe.wav", fact.Path, StringComparison.OrdinalIgnoreCase);
            Assert.Equal(0, source.CallbackFailures);
            await source.StopAsync(token);
            Assert.Equal(0, Interlocked.CompareExchange(ref hostOpens, 0, 0));
            await ReadAsync(path, bytes, token);
            log.WriteLine("External open matched helper PID, all bytes remained readable after disconnect.");
        }
        finally
        {
            if (owned != null && api.Inspect(owned) == RootState.Owned)
            {
                WindowsCloudApi.Check(NativeCloud.CfUnregisterSyncRoot(owned.DirectoryPath));
            }
            if (owned != null)
            {
                File.Delete(Path.Combine(owned.DirectoryPath, "probe.wav"));
                File.Delete(Path.Combine(owned.DirectoryPath, ".filterlight-owner"));
                Directory.Delete(owned.DirectoryPath);
                Directory.Delete(Path.Combine(folder.FullName, "poe1"));
            }
            folder.Delete();
        }
    }
}
