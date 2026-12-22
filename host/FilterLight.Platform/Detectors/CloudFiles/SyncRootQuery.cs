using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Probes;
using static FilterLight.Platform.Detectors.CloudFiles.NativeCloud;

namespace FilterLight.Platform.Detectors.CloudFiles;

internal static class SyncRootQuery
{
    internal const string Argument = "--query-sync-root";
    private const int ResultBase = 20;
    private const int Failed = 2;
    private const int UnsupportedVolume = 3;
    private const int InvalidFunction = unchecked((int)0x80070001);
    private const int MaxPathLength = 32767;
    private const int MaxPayload = 200 * 1024;
    private static readonly TimeSpan Deadline = TimeSpan.FromSeconds(2);

    private enum Operation { OutsideAncestors, QueryDirectory, InspectOwnedRoot }
    [JsonUnmappedMemberHandling(JsonUnmappedMemberHandling.Disallow)]
    private sealed record Request([property: JsonRequired] Operation Operation, [property: JsonRequired] string Path, byte[]? Identity = null);

    internal static CloudLocation Location(string directory, CancellationToken ct)
    {
        try
        {
            var state = RunAsync(new(Operation.OutsideAncestors, directory), ct).GetAwaiter().GetResult();
            return state == RootState.Missing ? CloudLocation.Outside : CloudLocation.Inside;
        }
        catch (IOException ex) when (ex.HResult == InvalidFunction) { return CloudLocation.UnsupportedVolume; }
    }

    internal static RootState QueryDirectory(string directory) =>
        RunAsync(new(Operation.QueryDirectory, directory), CancellationToken.None).GetAwaiter().GetResult();

    internal static RootState InspectOwnedRoot(string directory, byte[] identity) =>
        RunAsync(new(Operation.InspectOwnedRoot, directory, identity), CancellationToken.None).GetAwaiter().GetResult();

    // The provider apphost already isolates its own native query and connection handles.
    internal static RootState InspectOwnedInHelper(CloudRoot root) =>
        Inspect(new(Operation.InspectOwnedRoot, root.DirectoryPath, root.Identity));

    // Missing-root lookups can retain handles inside Windows. The same read-only
    // queries run in an apphost that owns those handles until the process exits.
    private static async Task<RootState> RunAsync(Request request, CancellationToken ct)
    {
        if (request.Path.Length is 0 or > MaxPathLength) throw new IOException("Invalid sync-root query path length.");
        var payload = JsonSerializer.SerializeToUtf8Bytes(request);
        if (payload.Length >= MaxPayload) throw new IOException("Sync-root query request is too large.");
        using var budget = CancellationTokenSource.CreateLinkedTokenSource(ct);
        budget.CancelAfter(Deadline);
        var token = budget.Token;
        var started = Stopwatch.GetTimestamp();
        var start = new ProcessStartInfo(HostExecutable.PathName)
        {
            ArgumentList = { Argument },
            CreateNoWindow = true,
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
        };
        try
        {
            token.ThrowIfCancellationRequested();
            using var child = Process.Start(start) ?? throw new IOException("Could not start sync-root lookup.");
            using var input = child.StandardInput;
            using var output = child.StandardOutput;
            try
            {
                await input.BaseStream.WriteAsync(payload, token).AsTask().WaitAsync(token).ConfigureAwait(false);
                input.Close();
                var remaining = Deadline - Stopwatch.GetElapsedTime(started);
                if (remaining <= TimeSpan.Zero || !child.WaitForExit(remaining)) throw new TimeoutException();
                token.ThrowIfCancellationRequested();
                return (child.ExitCode - ResultBase) switch
                {
                    (int)RootState.Missing => RootState.Missing,
                    (int)RootState.Owned => RootState.Owned,
                    (int)RootState.Foreign => RootState.Foreign,
                    UnsupportedVolume - ResultBase => throw new IOException("Cloud Files unavailable on volume.", InvalidFunction),
                    _ => throw new IOException("Sync-root lookup failed."),
                };
            }
            finally
            {
                if (!child.HasExited)
                {
                    try { child.Kill(); }
                    catch (InvalidOperationException) when (child.HasExited) { /* Raced a normal exit. */ }
                    _ = child.WaitForExit(Deadline);
                }
            }
        }
        catch (OperationCanceledException ex) when (!ct.IsCancellationRequested)
        {
            throw new IOException("Sync-root lookup timed out.", ex);
        }
        catch (Exception ex) when (ex is Win32Exception or TimeoutException)
        {
            throw new IOException("Sync-root lookup process failed.", ex);
        }
    }

    internal static async Task<int> RunHelperAsync()
    {
        if (!Console.IsInputRedirected || !Console.IsOutputRedirected) return Failed;
        using var budget = new CancellationTokenSource(Deadline);
        try
        {
            using var input = Console.OpenStandardInput();
            var payload = new byte[MaxPayload];
            var ct = budget.Token;
            int length = await input.ReadAtLeastAsync(payload, payload.Length, false, ct).AsTask().WaitAsync(ct).ConfigureAwait(false);
            if (length == payload.Length) return Failed;
            var request = JsonSerializer.Deserialize<Request>(payload.AsSpan(0, length));
            if (request is not { Path.Length: > 0 and <= MaxPathLength }) return Failed;
            return ResultBase + (int)await Task.Run(() => Inspect(request), ct).WaitAsync(ct).ConfigureAwait(false);
        }
        catch (IOException ex) when (ex.HResult == InvalidFunction) { return UnsupportedVolume; }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or JsonException or
            OperationCanceledException or DllNotFoundException or EntryPointNotFoundException)
        {
            return Failed;
        }
    }

    private static RootState Inspect(Request request)
    {
        LocalFiles.Validate(request.Path);
        if (!Directory.Exists(request.Path) || new DriveInfo(request.Path).DriveType is not (DriveType.Fixed or DriveType.Removable or DriveType.Ram))
            throw new IOException("Expected a local sync-root directory.");
        return request switch
        {
            { Operation: Operation.OutsideAncestors, Identity: null } =>
                EnvironmentProbe.OutsideRoots(request.Path, directory => QueryNative(directory, null)) ? RootState.Missing : RootState.Foreign,
            { Operation: Operation.QueryDirectory, Identity: null } => QueryNative(request.Path, null),
            { Operation: Operation.InspectOwnedRoot, Identity.Length: > 0 and <= 64 } when Path.GetDirectoryName(request.Path) is { } parent =>
                QueryNative(parent, null) == RootState.Missing ? QueryNative(request.Path, request.Identity) : RootState.Foreign,
            _ => throw new IOException("Invalid sync-root operation."),
        };
    }

    private static unsafe RootState QueryNative(string directory, byte[]? identity)
    {
        RootInfo info = default;
        var hr = CfGetSyncRootInfoByPath(directory, 1, &info, (uint)sizeof(RootInfo), out var returned);
        if (hr is unchecked((int)0x80070186) or unchecked((int)0x80070195) or unchecked((int)0x80070178)) return RootState.Missing;
        WindowsCloudApi.Check(hr);
        const int IdentityOffset = 1056;
        if (identity is null || info.Length != identity.Length || returned < IdentityOffset + info.Length) return RootState.Foreign;
        return new ReadOnlySpan<byte>(info.Identity, identity.Length).SequenceEqual(identity) ? RootState.Owned : RootState.Foreign;
    }
}
