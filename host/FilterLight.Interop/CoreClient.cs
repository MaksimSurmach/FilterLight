using System;
using System.Collections.Concurrent;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Contracts;
using FilterLight.Contracts.Generated;

namespace FilterLight.Interop;

public interface ICoreClient : IAsyncDisposable
{
    CoreStatus TryPush(ReadOnlySpan<byte> message);
    Task<RpcResponse> CallAsync(RpcRequest request, CancellationToken cancellationToken);
    Task<CoreStatus> ShutdownAsync(uint milliseconds);
}

public sealed class CoreException(CoreStatus status, string code = "core.faulted") : Exception(code)
{
    public uint? ActualAbiVersion { get; init; }
    public CoreStatus Status { get; } = status;
    public string Code { get; } = code;
}

internal sealed class CallbackState
{
    private readonly ContractValidation validator = new();
    private readonly Action<JsonElement>? notify;
    internal ReceivePacket Receive { get; }
    internal ConcurrentDictionary<long, TaskCompletionSource<RpcResponse>> Pending { get; } = new();

    internal CallbackState(Action<JsonElement>? notify)
    {
        this.notify = notify;
        Receive = OnPacket;
    }

    private int OnPacket(nint context, nint address, nuint length)
    {
        byte[]? copy = null;
        try
        {
            try
            {
                if (GCHandle.FromIntPtr(context).Target != this || length > 65536) return 1;
                copy = new byte[(int)length];
                Marshal.Copy(address, copy, 0, copy.Length);
                using var document = JsonDocument.Parse(copy);
                var value = document.RootElement;
                if (value.TryGetProperty("method"u8, out _))
                {
                    if (!validator.Validate("https://filterlight.local/schemas/rpc/notification.schema.json", value).IsValid) return 1;
                    notify?.Invoke(value.Clone());
                    return 0;
                }
                var response = ContractValidation.Decode<RpcResponse>("https://filterlight.local/schemas/rpc/response.schema.json", value, validator);
                if (response.Id.Integer is not long id) return 1;
                if (Pending.TryRemove(id, out var pending)) pending.TrySetResult(response);
                // A cancelled or timed-out caller has already removed its entry.
                return 0;
            }
            finally
            {
                if (copy is not null) CryptographicOperations.ZeroMemory(copy);
                Native.Free(address);
            }
        }
        catch (Exception)
        {
            // The dispatcher records the failure. No managed exception may unwind into Rust.
            return 1;
        }
    }
}

public sealed class CoreClient : ICoreClient
{
    public const uint Abi = 1;
    private readonly CoreHandle handle;
    private readonly CallbackState state;
    private long nextId;
    private int stopping;
    private int closed;

    public CoreClient(Action<JsonElement>? notification = null) : this(Native.Version(), notification) { }
    internal CoreClient(uint actualVersion, Action<JsonElement>? notification)
    {
        if (actualVersion != Abi) throw new CoreException(CoreStatus.Invalid, "core.abi_mismatch") { ActualAbiVersion = actualVersion };
        state = new CallbackState(notification);
        handle = new CoreHandle(state);
    }
    public CoreStatus FinalHealth { get; private set; }
    public CoreStatus Status
    {
        get
        {
            if (Volatile.Read(ref closed) != 0) return CoreStatus.Stopping;
            try { return Native.Status(handle); }
            catch (ObjectDisposedException) { return CoreStatus.Stopping; }
        }
    }
    public CoreStatus TryPush(ReadOnlySpan<byte> message)
    {
        if (Volatile.Read(ref stopping) != 0) return CoreStatus.Stopping;
        try { return Native.Push(handle, message, (nuint)message.Length); }
        catch (ObjectDisposedException) { return CoreStatus.Stopping; }
    }

    public async Task<RpcResponse> CallAsync(RpcRequest request, CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(request);
        cancellationToken.ThrowIfCancellationRequested();
        if (Volatile.Read(ref stopping) != 0) throw new CoreException(CoreStatus.Stopping, "rpc.stopping");
        // Distinct internal IDs prevent late replies from completing a reused caller ID.
        var original = request.Id;
        if ((original.String is null) == (original.Integer is null) || original.String is "" || original.Integer is < -9007199254740991 or > 9007199254740991)
            throw new CoreException(CoreStatus.Invalid, "rpc.invalid_params");
        var id = Interlocked.Increment(ref nextId);
        if (id > 9007199254740991) throw new CoreException(CoreStatus.Faulted);
        var packet = ContractValidation.Encode(new RpcRequest { Id = id, Jsonrpc = request.Jsonrpc, Method = request.Method, Params = request.Params });
        var pending = new TaskCompletionSource<RpcResponse>(TaskCreationOptions.RunContinuationsAsynchronously);
        if (!state.Pending.TryAdd(id, pending)) throw new CoreException(CoreStatus.Faulted);
        try
        {
            CoreStatus result;
            try { result = Native.Call(handle, packet, (nuint)packet.Length); }
            finally { CryptographicOperations.ZeroMemory(packet); }
            if (result != CoreStatus.Ok) throw new CoreException(result, result switch
            {
                CoreStatus.Invalid or CoreStatus.TooLarge => "rpc.invalid_params",
                CoreStatus.Busy => "rpc.busy",
                CoreStatus.Stopping => "rpc.stopping",
                _ => "core.faulted"
            });
            var response = await pending.Task.WaitAsync(TimeSpan.FromSeconds(10), cancellationToken).ConfigureAwait(false);
            response.Id = new RpcResponseId { Integer = original.Integer, String = original.String };
            return response;
        }
        catch (ObjectDisposedException) { throw new CoreException(CoreStatus.Stopping, "rpc.stopping"); }
        finally { state.Pending.TryRemove(id, out _); }
    }

    public async Task<CoreStatus> ShutdownAsync(uint milliseconds)
    {
        if (Volatile.Read(ref closed) != 0) return CoreStatus.Ok;
        if (Interlocked.Exchange(ref stopping, 2) == 2) return CoreStatus.Busy;
        try
        {
            if (Volatile.Read(ref closed) != 0) return CoreStatus.Ok;
            var result = await Task.Run(() => Native.Shutdown(handle, milliseconds)).ConfigureAwait(false);
            if (result == CoreStatus.Ok && Interlocked.Exchange(ref closed, 1) == 0)
            {
                FinalHealth = Native.Status(handle);
                handle.Dispose();
                foreach (var pending in state.Pending.Values) pending.TrySetException(new CoreException(CoreStatus.Stopping, "rpc.stopping"));
            }
            return result;
        }
        finally { Volatile.Write(ref stopping, 1); }
    }

    public async ValueTask DisposeAsync()
    {
        var status = await ShutdownAsync(5000).ConfigureAwait(false);
        if (status != CoreStatus.Ok) throw new CoreException(status, "core.unresponsive");
    }
}
