using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;
using FilterLight.Interop;
using FilterLight.Platform.Storage;

namespace FilterLight.Host.Bootstrap;

// Dedicated worker for authenticated platform requests. Its nested RPC calls can
// wait while the regular callback worker completes secrets, storage and lookups.
internal sealed class PlatformCallbacks(ISecretStore secrets, HostRpc rpc,
    Func<string, JsonElement, CancellationToken, Task<object>> dispatch, HomeAssistantLogin? login = null)
{
    private readonly Channel<JsonElement> inbox = Channel.CreateBounded<JsonElement>(new BoundedChannelOptions(32)
    {
        SingleReader = true,
        SingleWriter = true,
    });
    private int closed;

    internal void Enqueue(JsonElement notification)
    {
        // The actor bounds outstanding operations below this inbox capacity.
        if (Volatile.Read(ref closed) == 0 && !inbox.Writer.TryWrite(notification) && Volatile.Read(ref closed) == 0)
            throw new BootstrapException("core.invariant_failed");
    }

    internal void Complete()
    {
        Interlocked.Exchange(ref closed, 1);
        inbox.Writer.TryComplete();
    }

    internal async Task RunAsync(CancellationToken ct)
    {
        Task? pendingLogin = null;
        try
        {
            await foreach (var request in inbox.Reader.ReadAllAsync(ct).ConfigureAwait(false))
            {
                if (!TryRequest(request, out var operation, out var method, out var fields)) continue;
                if (method == "ha.login" && pendingLogin is not { IsCompleted: false })
                {
                    pendingLogin = RespondAsync(operation, method, fields, ct);
                    continue;
                }
                await RespondAsync(operation, method, fields, ct, method == "ha.login").ConfigureAwait(false);
            }
        }
        finally
        {
            if (pendingLogin != null) await pendingLogin.ConfigureAwait(false);
        }
    }

    private async Task RespondAsync(long operation, string method, JsonElement fields, CancellationToken ct, bool busy = false)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(method == "ha.login" ? 125 : 30));
        Dictionary<string, object> response = new() { ["operationId"] = operation };
        try
        {
            if (busy) throw new BootstrapException("rpc.busy");
            var result = method switch
            {
                "ha.login" when login != null => await login.LoginAsync(GameSettings.RequiredText(fields, "url"), timeout.Token).ConfigureAwait(false),
                "secrets.set" => await SetSecretAsync(fields, timeout.Token).ConfigureAwait(false),
                "secrets.delete" => await DeleteSecretAsync(fields, timeout.Token).ConfigureAwait(false),
                _ => await dispatch(method, fields, timeout.Token).ConfigureAwait(false),
            };
            response["result"] = result;
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            response["error"] = new { code = "rpc.timeout" };
        }
        catch (TimeoutException) { response["error"] = new { code = "rpc.timeout" }; }
        catch (BootstrapException ex) { response["error"] = new { code = ex.Code }; }
        catch (SecretStoreException) { response["error"] = new { code = "storage.secret_unavailable" }; }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception or NotSupportedException)
        {
            response["error"] = new { code = "host.capability_missing" };
        }
        catch (Exception ex) when (ex is InvalidDataException or ArgumentException or FormatException or JsonException or KeyNotFoundException)
        {
            response["error"] = new { code = "rpc.invalid_params" };
        }
        catch (CoreException error) when (HostCallbacks.ExpectedReplyFailure(error))
        {
            string code = error.Status switch
            {
                CoreStatus.Busy => "rpc.busy",
                CoreStatus.TimedOut => "rpc.timeout",
                _ => "rpc.stopping",
            };
            response["error"] = new { code };
        }
        catch (Exception error) when (CanIsolate(error))
        {
            Trace.TraceError("FilterLight platform request failed unexpectedly (rpc.internal).");
            response["error"] = new { code = "rpc.internal" };
        }

        if (operation == 0)
        {
            if (response.ContainsKey("error"))
                Trace.TraceWarning("FilterLight could not apply the committed platform settings.");
            return;
        }

        using var replyTimeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        replyTimeout.CancelAfter(TimeSpan.FromSeconds(5));
        try { await rpc.CallAsync("platform.complete", response, replyTimeout.Token).ConfigureAwait(false); }
        catch (Exception error) when (HostCallbacks.ExpectedReplyFailure(error))
        {
            // A stale or refused reply belongs to this operation.
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested)
        {
            Trace.TraceWarning("FilterLight could not submit a platform completion in time (rpc.timeout).");
        }
        catch (Exception error) when (CanIsolate(error))
        {
            // Keep later work live. The actor owns the failed operation's deadline.
            Trace.TraceError("FilterLight could not submit a platform completion (rpc.internal).");
        }
    }

    internal static bool CanIsolate(Exception error) =>
        error is not (OperationCanceledException or OutOfMemoryException or AccessViolationException);

    private static bool TryRequest(JsonElement request, out long operation, out string method, out JsonElement fields)
    {
        operation = 0;
        method = GameSettings.Text(request, "method") ?? string.Empty;
        fields = GameSettings.Property(request, "params");
        var id = GameSettings.Property(request, "operationId");
        return id.ValueKind == JsonValueKind.Number && id.TryGetInt64(out operation) &&
            operation is >= 0 and <= 9007199254740991 && fields.ValueKind == JsonValueKind.Object &&
            (operation == 0 ? method == "settings.changed" : method is not ("" or "settings.changed"));
    }

    private async Task<object> SetSecretAsync(JsonElement fields, CancellationToken ct)
    {
        var name = GameSettings.RequiredText(fields, "id");
        if (name.StartsWith("targets/ha-oauth/", StringComparison.Ordinal) || !name.StartsWith("targets/", StringComparison.Ordinal) || name.AsSpan("targets/".Length).IndexOf('/') < 1)
            throw new BootstrapException("rpc.invalid_params");
        var id = SecretId.Parse(name);
        var value = GameSettings.RequiredText(fields, "value");
        var size = Encoding.UTF8.GetByteCount(value);
        if (size is < 1 or > 64 * 1024) throw new BootstrapException("rpc.invalid_params");
        var bytes = Encoding.UTF8.GetBytes(value);
        try
        {
            var reference = await secrets.SetAsync(id, bytes, ct).ConfigureAwait(false);
            return new { reference = reference.Value };
        }
        finally { CryptographicOperations.ZeroMemory(bytes); }
    }

    private async Task<object> DeleteSecretAsync(JsonElement fields, CancellationToken ct)
    {
        var reference = SecretRef.Parse(GameSettings.RequiredText(fields, "reference"));
        if (!reference.Value.StartsWith("secret://targets/", StringComparison.Ordinal))
            throw new BootstrapException("rpc.invalid_params");
        login?.Forget(reference.Value);
        await secrets.DeleteAsync(reference, ct).ConfigureAwait(false);
        return new { };
    }
}
