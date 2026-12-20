using System;
using System.Buffers.Binary;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;

namespace FilterLight.Platform.Detectors.CloudFiles;

internal sealed class CloudProviderProcess : IDisposable
{
    internal const string Argument = "--cloudfiles-provider";
    private const byte Ready = 1;
    private const int MaxPathLength = 32767;
    private const int MaxFrame = 400 * 1024;
    private static readonly TimeSpan Deadline = TimeSpan.FromSeconds(2);

    [JsonUnmappedMemberHandling(JsonUnmappedMemberHandling.Disallow)]
    private sealed record Request([property: JsonRequired] string Directory,
        [property: JsonRequired] byte[] Identity, [property: JsonRequired] uint HostPid);

    private readonly Process child;
    private readonly uint workerPid;
    private readonly StreamWriter input;
    private readonly StreamReader output;
    private readonly StreamReader error;
    private readonly CancellationTokenSource stop = new();
    private Task pump = Task.CompletedTask;
    private int disposed;
    private int failed;

    internal int ProcessId => (int)workerPid;

    private CloudProviderProcess(Process child)
    {
        this.child = child;
        workerPid = (uint)child.Id;
        input = child.StandardInput;
        output = child.StandardOutput;
        error = child.StandardError;
    }

    internal static CloudProviderProcess Connect(CloudRoot root, Action<CloudNotification> receive, Action failure)
    {
        root.Verify();
        var start = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "FilterLight.exe"))
        {
            ArgumentList = { Argument },
            CreateNoWindow = true,
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        try
        {
            var process = Process.Start(start) ?? throw new IOException("Cloud Files provider could not start.");
            var provider = new CloudProviderProcess(process);
            try
            {
                provider.WaitForReadyAsync(root).GetAwaiter().GetResult();
                var token = provider.stop.Token;
                provider.pump = Task.Run(() => provider.ReplayAsync(receive, failure, token));
                return provider;
            }
            catch
            {
                provider.Close(checkExit: false);
                throw;
            }
        }
        catch (Exception ex) when (ex is Win32Exception or TimeoutException or OperationCanceledException)
        {
            throw new IOException("Cloud Files provider could not start.", ex);
        }
    }

    private async Task WaitForReadyAsync(CloudRoot root)
    {
        using var budget = new CancellationTokenSource(Deadline);
        var ct = budget.Token;
        await WriteFrameAsync(input.BaseStream, new Request(root.DirectoryPath, root.Identity, (uint)Environment.ProcessId), ct)
            .WaitAsync(ct).ConfigureAwait(false);
        byte[] response = new byte[1];
        await output.BaseStream.ReadExactlyAsync(response, ct).AsTask().WaitAsync(ct).ConfigureAwait(false);
        if (response[0] != Ready) throw new IOException("Unexpected Cloud Files provider response.");
    }

    private async Task ReplayAsync(Action<CloudNotification> receive, Action failure, CancellationToken ct)
    {
        try
        {
            while (Volatile.Read(ref disposed) == 0)
            {
                var open = await ReadFrameAsync<CloudNotification>(output.BaseStream, ct).ConfigureAwait(false);
                if (open.Path is not { Length: > 0 and <= MaxPathLength } || open.ImagePath?.Length > MaxPathLength ||
                    open.ObservedAt == default || open.ObservedAt.Offset != TimeSpan.Zero)
                    throw new IOException("Invalid Cloud Files provider observation.");
                if (open.ProcessId != workerPid && open.ProcessId != Environment.ProcessId && Volatile.Read(ref disposed) == 0)
                    receive(open);
            }
        }
        catch (Exception)
        {
            if (Volatile.Read(ref disposed) == 0)
            {
                Volatile.Write(ref failed, 1);
                failure();
            }
        }
    }

    public void Dispose() => Close(checkExit: true);

    private void Close(bool checkExit)
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        IOException? shutdownError = null;
        try
        {
            input.Dispose();
            if (!child.WaitForExit(Deadline))
            {
                try { child.Kill(); }
                catch (InvalidOperationException) when (child.HasExited) { /* Raced a normal exit. */ }
                _ = child.WaitForExit(Deadline);
                throw new IOException("Cloud Files provider shutdown timed out.");
            }
            if (checkExit && child.ExitCode != 0 && Volatile.Read(ref failed) == 0)
                throw new IOException("Cloud Files provider shutdown failed.");
        }
        catch (Win32Exception ex) { shutdownError = new IOException("Cloud Files provider shutdown failed.", ex); }
        catch (IOException ex) { shutdownError = ex; }
        finally
        {
            stop.Cancel();
            // Observe the pump even when the child required termination.
            try { pump.WaitAsync(Deadline).GetAwaiter().GetResult(); }
            catch (Exception ex) when (ex is TimeoutException or IOException or InvalidOperationException)
            {
                shutdownError ??= new IOException("Cloud Files callback drain failed.", ex);
            }
            finally
            {
                output.Dispose();
                error.Dispose();
                child.Dispose();
                stop.Dispose();
            }
        }
        if (shutdownError is not null) throw shutdownError;
    }

    internal static async Task<int> RunHelperAsync()
    {
        if (!Console.IsInputRedirected || !Console.IsOutputRedirected) return 2;
        using var input = Console.OpenStandardInput();
        using var output = Console.OpenStandardOutput();
        using var start = new CancellationTokenSource(Deadline);
        using var stop = new CancellationTokenSource();
        var token = start.Token;
        RootConnection? connection = null;
        int result = 1;
        try
        {
            var request = await ReadFrameAsync<Request>(input, token).AsTask().WaitAsync(token).ConfigureAwait(false);
            if (request is not { Directory.Length: > 0 and <= MaxPathLength, Identity.Length: > 0 and <= 64, HostPid: > 0 } ||
                request.HostPid == Environment.ProcessId) return 2;
            var notifications = Channel.CreateBounded<CloudNotification>(32);
            var fault = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            connection = await Task.Run(() =>
            {
                var root = CloudRoot.OpenExisting(request.Directory);
                if (!root.Identity.AsSpan().SequenceEqual(request.Identity) || SyncRootQuery.InspectOwnedInHelper(root) != RootState.Owned)
                    throw new IOException("Cloud Files provider root ownership changed.");
                return new RootConnection(root, request.HostPid, open =>
                {
                    if (!notifications.Writer.TryWrite(open)) fault.TrySetResult();
                }, () => fault.TrySetResult());
            }, token).WaitAsync(token).ConfigureAwait(false);

            await output.WriteAsync(new byte[] { Ready }, token).AsTask().WaitAsync(token).ConfigureAwait(false);
            var parent = ParentClosedAsync(input, stop.Token);
            var sending = SendAsync(output, notifications.Reader, stop.Token);
            var completion = await Task.WhenAny(parent, sending, fault.Task).ConfigureAwait(false);
            await completion.ConfigureAwait(false);
            if (completion == parent) result = 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or JsonException or
            OperationCanceledException or DllNotFoundException or EntryPointNotFoundException)
        { result = 1; }
        finally
        {
            await stop.CancelAsync().ConfigureAwait(false);
            if (connection is not null)
            {
                try { await Task.Run(connection.Dispose).WaitAsync(Deadline).ConfigureAwait(false); }
                catch (Exception ex) when (ex is IOException or TimeoutException) { result = 1; }
            }
        }
        return result;
    }

    private static async Task ParentClosedAsync(Stream input, CancellationToken ct)
    {
        byte[] extra = new byte[1];
        if (await input.ReadAsync(extra, ct).ConfigureAwait(false) != 0)
            throw new IOException("Unexpected Cloud Files provider input.");
    }

    private static async Task SendAsync(Stream output, ChannelReader<CloudNotification> notifications, CancellationToken ct)
    {
        await foreach (var open in notifications.ReadAllAsync(ct).ConfigureAwait(false))
            await WriteFrameAsync(output, open, ct).ConfigureAwait(false);
    }

    private static async Task WriteFrameAsync<T>(Stream stream, T value, CancellationToken ct)
    {
        var payload = JsonSerializer.SerializeToUtf8Bytes(value);
        if (payload.Length > MaxFrame) throw new IOException("Cloud Files provider frame is too large.");
        byte[] header = new byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(header, payload.Length);
        await stream.WriteAsync(header, ct).ConfigureAwait(false);
        await stream.WriteAsync(payload, ct).ConfigureAwait(false);
    }

    private static async ValueTask<T> ReadFrameAsync<T>(Stream stream, CancellationToken ct)
    {
        byte[] header = new byte[4];
        await stream.ReadExactlyAsync(header, ct).ConfigureAwait(false);
        var size = BinaryPrimitives.ReadInt32LittleEndian(header);
        if (size is < 1 or > MaxFrame) throw new IOException("Invalid Cloud Files provider frame size.");
        byte[] payload = new byte[size];
        await stream.ReadExactlyAsync(payload, ct).ConfigureAwait(false);
        return JsonSerializer.Deserialize<T>(payload) ?? throw new IOException("Invalid Cloud Files provider frame.");
    }
}
