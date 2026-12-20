using System;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Contracts.Generated;
using FilterLight.Interop;
using Xunit;

namespace FilterLight.Tests.Interop;

public sealed class CoreClientTests
{
    private static RpcRequest Hello(long id) => new() { Id = id, Jsonrpc = Jsonrpc.The20, Method = "core.hello" };

    [Fact]
    public void IncompatibleAbiFailsBeforeInit()
    {
        var error = Assert.Throws<CoreException>(() => new CoreClient(99, null));
        Assert.Equal("core.abi_mismatch", error.Code);
    }

    [Fact]
    public async Task DelegateSurvivesForcedGC()
    {
        await using var core = new CoreClient();
        for (int batch = 0; batch < 32; batch++)
        {
            var calls = Enumerable.Range(1, 64).Select(id => core.CallAsync(Hello(id), TestContext.Current.CancellationToken)).ToArray();
            GC.Collect(2, GCCollectionMode.Forced, true, true);
            var results = await Task.WhenAll(calls);
            for (int i = 0; i < results.Length; i++)
            {
                Assert.Equal(i + 1, results[i].Id.Integer);
                Assert.Equal("1.0.0", results[i].Result.GetProperty("apiVersion"u8).GetString());
            }
        }
        Assert.Equal(CoreStatus.Ok, core.Status);
    }

    [Fact]
    public async Task ShutdownPreventsLateCallbacks()
    {
        for (int cycle = 0; cycle < 5; cycle++)
        {
            int calls = 0;
            await using var core = new CoreClient(_ => Interlocked.Increment(ref calls));
            var pending = core.CallAsync(Hello(1), TestContext.Current.CancellationToken);
            Assert.Equal(CoreStatus.Ok, await core.ShutdownAsync(5000));
            Assert.Equal(1, (await pending).Id.Integer);
            Assert.Equal(CoreStatus.Stopping, core.TryPush("{}"u8));
            Assert.Equal(CoreStatus.Ok, await core.ShutdownAsync(0));
            Assert.Equal(1, calls);
        }
    }

    [Fact]
    public async Task TimeoutKeepsCallbackAliveUntilRetry()
    {
        using var release = new ManualResetEventSlim();
        var entered = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        await using var core = new CoreClient(_ =>
        {
            entered.TrySetResult();
            if (!release.Wait(TimeSpan.FromSeconds(10))) throw new TimeoutException();
        });
        try
        {
            Assert.Equal(CoreStatus.TimedOut, await core.ShutdownAsync(0));
            await entered.Task.WaitAsync(TimeSpan.FromSeconds(5), TestContext.Current.CancellationToken);
            GC.Collect();
            Assert.Equal(CoreStatus.Stopping, core.TryPush("{}"u8));
        }
        finally { release.Set(); }
        Assert.Equal(CoreStatus.Ok, await core.ShutdownAsync(5000));
    }

    [Fact]
    public async Task ManagedExceptionDoesNotCrossCallbackBoundary()
    {
        await using var core = new CoreClient(_ => throw new InvalidOperationException("synthetic"));
        Assert.Equal(CoreStatus.Ok, await core.ShutdownAsync(5000));
        Assert.Equal(CoreStatus.CallbackFailed, core.FinalHealth);
    }

    [Fact]
    public async Task MalformedInputAndBusinessRejectionsStaySeparate()
    {
        await using var core = new CoreClient();
        Assert.Equal(CoreStatus.TooLarge, core.TryPush(new byte[65537]));
        for (int i = 0; i < 9; i++) Assert.Equal(CoreStatus.Invalid, core.TryPush([255]));
        Assert.Equal(CoreStatus.ProtocolErrors, core.Status);
        var request = Hello(1);
        request.Id = "caller-id";
        request.Method = "unknown.request";
        var response = await core.CallAsync(request, TestContext.Current.CancellationToken);
        Assert.Equal("caller-id", response.Id.String);
        Assert.Equal(-32601, response.Error?.Code);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => core.CallAsync(request, new CancellationToken(true)));
    }
}
