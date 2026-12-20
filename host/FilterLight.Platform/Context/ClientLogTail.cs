using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

namespace FilterLight.Platform.Context;

public readonly record struct FileIdentity(ulong Volume, Guid Id);
public enum TailResetReason { SessionChanged, Rotation, Truncation }

public sealed class TailBatch
{
    public bool Reset { get; internal set; }
    public TailResetReason? ResetReason { get; internal set; }
    public TimeSpan NextPoll { get; internal set; } = TimeSpan.FromMilliseconds(250);
    public IReadOnlyList<string> Lines => Complete;
    public IReadOnlySet<string> Warnings => Codes;
    internal List<string> Complete { get; } = [];
    internal HashSet<string> Codes { get; } = [];
}

public interface IClientLogTail
{
    Task<TailBatch> PollAsync(ulong session, CancellationToken ct);
}

// One sequential polling worker per confirmed log. A cursor never leaves the worker.
public sealed partial class ClientLogTail : IClientLogTail
{
    private readonly string path;
    private readonly byte[] chunk = new byte[32 * 1024];
    // Reserve one byte for CR when a full-sized line ends with CRLF.
    private const int MaxLine = 64 * 1024;
    private readonly byte[] line = new byte[MaxLine + 1];
    private readonly UTF8Encoding strict = new(false, true);
    private int used;
    private bool skipping;
    private int invalid;
    private long offset;
    private FileIdentity? identity;
    private ulong currentSession;

    public ClientLogTail(string approvedLogDirectory)
    {
        if (!Path.IsPathFullyQualified(approvedLogDirectory)) throw new ArgumentException("Expected confirmed directory.", nameof(approvedLogDirectory));
        path = Path.Combine(approvedLogDirectory, "Client.txt");
    }

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetFileInformationByHandleEx(SafeFileHandle file, int infoClass, out FileIdentity identity, uint size);

    private static FileIdentity ReadId(FileStream file)
    {
        const int fileIdInfo = 18;
        if (!GetFileInformationByHandleEx(file.SafeFileHandle, fileIdInfo, out var result, 24))
            throw new IOException("File identity unavailable.");
        return result;
    }

    private void Reset()
    {
        used = invalid = 0;
        skipping = false;
        identity = null;
        offset = 0;
    }

    public async Task<TailBatch> PollAsync(ulong session, CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        var result = new TailBatch();
        try
        {
            using var file = ContextFiles.Open(path);
            var id = ReadId(file);
            long end = file.Length;
            if (identity == null || currentSession != session)
            {
                result.Reset = true;
                result.ResetReason = currentSession == session ? TailResetReason.Rotation : TailResetReason.SessionChanged;
                Reset();
                currentSession = session;
                identity = id;
                offset = end;
                if (end > 0)
                {
                    file.Position = end - 1;
                    skipping = file.ReadByte() != '\n';
                }
                return result;
            }
            if (identity != id || end < offset)
            {
                result.Reset = true;
                result.ResetReason = identity != id ? TailResetReason.Rotation : TailResetReason.Truncation;
                Reset();
                identity = id;
            }
            file.Position = offset;
            int count = await file.ReadAsync(chunk, ct).ConfigureAwait(false);
            for (int i = 0; i < count; i++) Consume(chunk[i], result);
            offset += count;
            if (offset < end) result.NextPoll = TimeSpan.Zero;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            result.Reset = identity != null;
            Reset();
            result.Codes.Add("source.clientlog.missing");
            result.NextPoll = TimeSpan.FromSeconds(10);
        }
        return result;
    }

    private void Consume(byte value, TailBatch result)
    {
        if (value == '\n')
        {
            if (!skipping)
            {
                try
                {
                    var text = strict.GetString(line, 0, used > 0 && line[used - 1] == '\r' ? used - 1 : used);
                    if (text.Length != 0) result.Complete.Add(text);
                    invalid = 0;
                }
                catch (DecoderFallbackException)
                {
                    invalid = Math.Min(2, invalid + 1);
                    if (invalid == 2) result.Codes.Add("source.clientlog.invalid_line");
                }
            }
            used = 0;
            skipping = false;
        }
        else if (!skipping)
        {
            if (used == line.Length || (used == MaxLine && value != '\r'))
            {
                skipping = true;
                result.Codes.Add("source.clientlog.line_too_long");
            }
            else line[used++] = value;
        }
    }
}

internal static class ContextFiles
{
    public static FileStream Open(string path)
    {
        if (!Path.IsPathFullyQualified(path) || Path.GetFullPath(path) != path || new FileInfo(path).LinkTarget != null)
            throw new IOException("Untrusted file.");
        for (var dir = Directory.GetParent(path); dir != null; dir = dir.Parent)
            if (dir.LinkTarget != null) throw new IOException("Linked directory.");
        return new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete, 4096, FileOptions.Asynchronous);
    }
}
