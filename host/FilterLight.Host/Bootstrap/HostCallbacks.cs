using System;
using System.IO;
using System.Text.Json;
using System.Threading;
using System.Threading.Channels;
using System.Threading.Tasks;
using FilterLight.Interop;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;

namespace FilterLight.Host.Bootstrap;

internal sealed class HostCallbacks(IConfigStore config, ISecretStore secrets, HostRpc rpc,
    Func<IProcessFacts?> processFacts, Func<ProcessFact, bool> trustedProcess, HomeAssistantLogin? login = null)
{
    private readonly Channel<JsonElement> inbox = Channel.CreateBounded<JsonElement>(new BoundedChannelOptions(32)
    {
        SingleReader = true,
        SingleWriter = true,
    });
    // Refresh can involve network I/O. It must not stall process facts, storage or other credentials.
    private readonly Channel<JsonElement> grants = Channel.CreateBounded<JsonElement>(32);
    private int closed;

    internal void Enqueue(JsonElement packet)
    {
        if (Volatile.Read(ref closed) != 0) return;
        var method = packet.GetProperty("method"u8).GetString();
        var writer = method == "secrets.get" && GameSettings.Text(GameSettings.Property(packet, "params"), "reference")
            ?.StartsWith(HomeAssistantLogin.Prefix, StringComparison.Ordinal) == true ? grants.Writer : inbox.Writer;
        if (method is "process.lookup" or "secrets.get" or "storage.write" or "storage.read" &&
            !writer.TryWrite(packet) && Volatile.Read(ref closed) == 0)
            throw new BootstrapException("core.unresponsive");
    }

    internal void Complete()
    {
        Interlocked.Exchange(ref closed, 1);
        inbox.Writer.TryComplete();
        grants.Writer.TryComplete();
    }

    internal async Task RunAsync(CancellationToken stopRefresh)
    {
        // Normal shutdown drains accepted writes. Only refreshes are disposable once the actor stops.
        using var lifetime = new CancellationTokenSource();
        using var refreshLifetime = CancellationTokenSource.CreateLinkedTokenSource(lifetime.Token, stopRefresh);
        var regular = ReadAsync(inbox.Reader, lifetime.Token);
        var refresh = ReadAsync(grants.Reader, refreshLifetime.Token);
        var first = await Task.WhenAny(regular, refresh).ConfigureAwait(false);
        // Never leave the other queue parked after a reader faults. WhenAll preserves the fault.
        bool expectedStop = first == refresh && first.IsCanceled && stopRefresh.IsCancellationRequested;
        if (!first.IsCompletedSuccessfully && !expectedStop) await lifetime.CancelAsync().ConfigureAwait(false);
        await Task.WhenAll(regular, refresh).ConfigureAwait(false);
    }

    private async Task ReadAsync(ChannelReader<JsonElement> reader, CancellationToken ct)
    {
        await foreach (var packet in reader.ReadAllAsync(ct).ConfigureAwait(false))
        {
            ct.ThrowIfCancellationRequested();
            var method = packet.GetProperty("method"u8).GetString();
            var fields = packet.GetProperty("params"u8);
            long operation = fields.GetProperty("operationId"u8).GetInt64();
            try
            {
                switch (method)
                {
                    case "process.lookup": await LookupAsync(operation, fields.GetProperty("pid"u8).GetUInt32(), ct).ConfigureAwait(false); break;
                    case "secrets.get": await ReadSecretAsync(operation, GameSettings.RequiredText(fields, "reference"), ct).ConfigureAwait(false); break;
                    case "storage.write": await WriteAsync(operation, fields, ct).ConfigureAwait(false); break;
                    case "storage.read": await ReadBackAsync(operation, ct).ConfigureAwait(false); break;
                }
            }
            catch (Exception failure) when (ExpectedReplyFailure(failure))
            {
                // A stale or refused worker reply is isolated to its operation. The
                // actor owns the operation deadline and any corresponding recovery.
            }
        }
    }

    internal static bool ExpectedReplyFailure(Exception failure) => failure switch
    {
        CoreException error => error.Status is CoreStatus.Busy or CoreStatus.Stopping or CoreStatus.TimedOut,
        BootstrapException error => error.Code is "rpc.busy" or "rpc.stopping" or "rpc.invalid_params" or "host.capability_missing",
        TimeoutException => true,
        _ => false,
    };

    private async Task LookupAsync(long operation, uint pid, CancellationToken ct)
    {
        ProcessFact? process = null;
        try
        {
            if (pid != 0 && processFacts() is { } facts) process = await facts.LookupAsync(pid, ct).ConfigureAwait(false);
        }
        catch (ProcessFactsException) { }
        var args = new System.Collections.Generic.Dictionary<string, object> { ["operationId"] = operation };
        if (process is not null && trustedProcess(process)) args["process"] = EncodeProcess(process);
        await rpc.CallAsync("process.complete", args, ct).ConfigureAwait(false);
    }

    private async Task ReadSecretAsync(long operation, string reference, CancellationToken ct)
    {
        byte[]? secret = null;
        bool unavailable = false;
        try
        {
            using var lease = await secrets.GetAsync(SecretRef.Parse(reference), ct).ConfigureAwait(false);
            if (reference.StartsWith(HomeAssistantLogin.Prefix, StringComparison.Ordinal))
            {
                if (login != null)
                    (secret, unavailable) = await login.AccessAsync(reference, lease, ct).ConfigureAwait(false);
            }
            else secret = lease.AsSpan().ToArray();
        }
        catch (Exception ex) when (ex is SecretStoreException or ArgumentException) { }
        await rpc.CompleteSecretAsync(operation, secret, ct, unavailable: unavailable).ConfigureAwait(false);
    }

    private async Task WriteAsync(long operation, JsonElement fields, CancellationToken ct)
    {
        string outcome;
        try
        {
            var document = await rpc.DownloadAsync(fields.GetProperty("document"u8).GetInt64(), HostRpc.MaxConfigBytes, ct).ConfigureAwait(false);
            ReadOnlyMemory<byte>? expected = null;
            var expectedId = fields.GetProperty("expectedPrimary"u8);
            if (expectedId.ValueKind != JsonValueKind.Null)
                expected = await rpc.DownloadAsync(expectedId.GetInt64(), HostRpc.MaxConfigBytes, ct).ConfigureAwait(false);
            string backupValue = GameSettings.RequiredText(fields, "backup");
            var backup = backupValue switch
            {
                "PreserveExisting" => ConfigBackup.PreserveExisting,
                "SaveLastGood" => ConfigBackup.SaveLastGood,
                "SaveMigrationBackup" => ConfigBackup.SaveMigrationBackup,
                _ => throw new InvalidDataException("Invalid backup policy."),
            };
            var result = await config.WriteAsync(new CommitRequest(document, expected, backup), ct).ConfigureAwait(false);
            outcome = result.Status switch
            {
                WriteStatus.Committed => "Committed",
                WriteStatus.Indeterminate => "Indeterminate",
                _ => result.Fault?.Failure switch
                {
                    StorageFailure.AccessDenied => "AccessDenied",
                    StorageFailure.DiskFull => "DiskFull",
                    StorageFailure.PriorDocumentChanged => "PrimaryChanged",
                    StorageFailure.ReadOnly => "ReadOnly",
                    _ => "Unavailable",
                },
            };
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or UnauthorizedAccessException or FormatException or BootstrapException)
        {
            outcome = "Unavailable";
        }
        await rpc.CallAsync("storage.complete", new() { ["operationId"] = operation, ["outcome"] = outcome }, ct).ConfigureAwait(false);
    }

    private async Task ReadBackAsync(long operation, CancellationToken ct)
    {
        var result = await config.ReadAsync(ConfigSlot.Primary, ct).ConfigureAwait(false);
        var status = ReadStatusName(result.Status);
        if (result.Status == ReadStatus.Found)
        {
            try { await rpc.UploadAsync("readback", result.Document, ct).ConfigureAwait(false); }
            catch (Exception ex) when (ex is IOException or InvalidDataException or BootstrapException) { status = "failed"; }
        }
        await rpc.CallAsync("storage.complete", new() { ["operationId"] = operation, ["primary"] = status }, ct).ConfigureAwait(false);
    }

    internal static string ReadStatusName(ReadStatus status) => status switch
    {
        ReadStatus.Found => "found",
        ReadStatus.Missing => "missing",
        ReadStatus.ReadOnly => "readOnly",
        _ => "failed",
    };

    internal static object EncodeProcess(ProcessFact fact) => new
    {
        pid = fact.Pid,
        processStartTime = HostRpc.Utc(fact.ProcessStartTime),
        exePath = fact.ExecutablePath,
    };
}
