using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Security.Cryptography;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Contracts.Generated;
using FilterLight.Interop;

namespace FilterLight.Host.Bootstrap;

internal sealed class HostRpc(ICoreClient core) : IDisposable
{
    internal const int ChunkBytes = 32 * 1024;
    internal const int MaxConfigBytes = 4 * 1024 * 1024;
    private const int MaxBlobBytes = 8 * 1024 * 1024;
    internal static readonly JsonElement Null = JsonSerializer.SerializeToElement<string?>(null);
    private readonly SemaphoreSlim transfers = new(1, 1);

    internal async Task<JsonElement> CallAsync(string method, Dictionary<string, object> fields, CancellationToken ct)
    {
        var result = await CallRawAsync(method, fields, ct).ConfigureAwait(false);
        if (result.ValueKind != JsonValueKind.Object || !result.TryGetProperty("blobId"u8, out var blob)) return result;
        int size = result.GetProperty("size"u8).GetInt32();
        if (size is < 1 or > MaxBlobBytes) throw new InvalidDataException("Invalid core response size.");
        var bytes = await DownloadAsync(blob.GetInt64(), size, ct).ConfigureAwait(false);
        if (bytes.Length != size) throw new InvalidDataException("Incomplete core response.");
        using var document = JsonDocument.Parse(bytes);
        return document.RootElement.Clone();
    }

    private async Task<JsonElement> CallRawAsync(string method, Dictionary<string, object> fields, CancellationToken ct)
    {
        var request = new RpcRequest
        {
            Id = 1,
            Jsonrpc = Jsonrpc.The20,
            Method = method,
            Params = fields,
        };
        RpcResponse response;
        for (int attempt = 0; ; attempt++)
        {
            try
            {
                response = await core.CallAsync(request, ct).ConfigureAwait(false);
                break;
            }
            catch (CoreException error) when (error.Status == CoreStatus.Busy && attempt < 2)
            {
                // Native rejected admission. The core did not receive this request.
                await Task.Delay(TimeSpan.FromMilliseconds(10), ct).ConfigureAwait(false);
            }
        }
        if (response.Error is { } rejected) throw new BootstrapException(rejected.Data?.Code ?? "core.startup_failed");
        if (response.Result.ValueKind == JsonValueKind.Undefined) throw new BootstrapException("core.startup_failed");
        return response.Result;
    }

    internal async Task UploadAsync(string slot, ReadOnlyMemory<byte> bytes, CancellationToken ct)
    {
        if (bytes.Length > MaxConfigBytes) throw new InvalidDataException("Host input is too large.");
        for (int offset = 0; offset < bytes.Length; offset += ChunkBytes)
        {
            var chunk = bytes.Slice(offset, Math.Min(ChunkBytes, bytes.Length - offset));
            await CallRawAsync("config.chunk", new() { ["slot"] = slot, ["offset"] = offset, ["data"] = chunk }, ct).ConfigureAwait(false);
        }
    }

    internal async Task<byte[]> DownloadAsync(long blob, int limit, CancellationToken ct)
    {
        if (blob <= 0 || limit is < 1 or > MaxBlobBytes) throw new InvalidDataException("Invalid core transfer.");
        await transfers.WaitAsync(ct).ConfigureAwait(false);
        try
        {
            using var output = new MemoryStream();
            while (true)
            {
                var page = await CallRawAsync("host.read", new() { ["blobId"] = blob, ["offset"] = output.Length }, ct).ConfigureAwait(false);
                var bytes = page.GetProperty("data"u8).GetBytesFromBase64();
                bool done = page.GetProperty("done"u8).GetBoolean();
                if (bytes.Length > ChunkBytes || output.Length + bytes.Length > limit || (!done && bytes.Length == 0))
                    throw new InvalidDataException("Invalid core transfer chunk.");
                output.Write(bytes);
                if (done) return output.ToArray();
            }
        }
        finally { transfers.Release(); }
    }

    internal async Task CompleteSecretAsync(long operation, byte[]? secret, CancellationToken ct, bool unavailable = false)
    {
        if (unavailable || secret is null || secret.Length == 0 || secret.Length > ChunkBytes * 2)
        {
            if (secret is not null) CryptographicOperations.ZeroMemory(secret);
            var fields = new Dictionary<string, object> { ["operationId"] = operation };
            if (unavailable) fields["unavailable"] = true;
            await CallRawAsync("secrets.complete", fields, ct).ConfigureAwait(false);
            return;
        }

        try
        {
            int offset = 0;
            if (secret.Length > ChunkBytes)
            {
                await CallRawAsync("secrets.chunk", new()
                {
                    ["operationId"] = operation,
                    ["offset"] = offset,
                    ["data"] = (ReadOnlyMemory<byte>)secret.AsMemory(0, ChunkBytes),
                }, ct).ConfigureAwait(false);
                offset = ChunkBytes;
            }
            await CallRawAsync("secrets.complete", new()
            {
                ["operationId"] = operation,
                ["offset"] = offset,
                ["data"] = (ReadOnlyMemory<byte>)secret.AsMemory(offset),
            }, ct).ConfigureAwait(false);
        }
        finally { CryptographicOperations.ZeroMemory(secret); }
    }

    internal CoreStatus Push<T>(T observation) => core.TryPush(JsonSerializer.SerializeToUtf8Bytes(observation));

    internal static string Utc(DateTimeOffset time) => time.UtcDateTime.ToString("O", CultureInfo.InvariantCulture);

    public void Dispose() => transfers.Dispose();
}

internal sealed class BootstrapException(string code) : Exception(code)
{
    internal string Code { get; } = code;
}
