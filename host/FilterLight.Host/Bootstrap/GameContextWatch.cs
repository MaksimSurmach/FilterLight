using System;
using System.Collections.Generic;
using System.IO;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Interop;
using FilterLight.Platform.Context;
using FilterLight.Platform.Filters;

namespace FilterLight.Host.Bootstrap;

internal sealed record VerifiedLifetime(uint Pid, string StartedAt);

internal sealed class GameContextWatch(
    string game, ulong sourceGeneration, TimeSpan logPoll, HostRpc rpc,
    IClientLogTail? log, IUserIniReader? ini, string? iniPath, TimeProvider time, Func<ulong>? nextGeneration = null, int iniSeconds = 30)
{
    private const int MaxFrame = 64 * 1024;
    private readonly TimeSpan iniPoll = TimeSpan.FromSeconds(iniSeconds);
    private readonly ContextGame iniGame = game == "poe1" ? ContextGame.Poe1 : ContextGame.Poe2;
    private VerifiedLifetime? observedSession;
    private VerifiedLifetime? activeSession;
    private ulong cursor;
    private ulong generation = sourceGeneration;
    private TailResetReason? pendingReset;
    private long? lastLog;
    private long? lastIni;
    private TimeSpan nextLog;
    private IniStamp? lastStamp;

    private sealed record IniStamp(long Length, DateTime WriteUtc);

    internal string Game => game;

    internal static GameContextWatch? Create(GameSettings settings, ulong generation, HostRpc rpc, Func<ulong>? nextGeneration = null)
    {
        var context = settings.Context;
        if (!context.LogEnabled && !context.IniEnabled) return null;
        var game = settings.Id == GameId.Poe1 ? ContextGame.Poe1 : ContextGame.Poe2;
        IClientLogTail? log = null;
        IUserIniReader? ini = null;
        string? iniPath = null;
        if (context.LogEnabled)
        {
            try
            {
                var path = GameSettings.LocalPath(context.LogPath);
                if (!Path.GetFileName(path).Equals("Client.txt", StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException("Unexpected client log filename.");
                log = new ClientLogTail(Path.GetDirectoryName(path)!);
            }
            catch (Exception ex) when (PathFailure(ex))
            {
                ObservationRelay.Report(rpc, settings.Key, generation, "clientlog", "source.clientlog.missing");
            }
        }
        if (context.IniEnabled)
        {
            var expected = Path.Combine(settings.GameDirectory, UserIniReader.Filename(game));
            try
            {
                var path = GameSettings.LocalPath(context.IniPath ?? expected);
                if (!path.Equals(expected, StringComparison.OrdinalIgnoreCase))
                    throw new InvalidDataException("Unexpected game settings path.");
                iniPath = path;
                ini = UserIniReader.ForConfirmedDirectory(settings.GameDirectory);
            }
            catch (Exception ex) when (PathFailure(ex))
            {
                // Empty approved settings leave the core's filter selection unknown.
                _ = rpc.Push(new
                {
                    kind = "iniObservation",
                    game = settings.Key,
                    sourceGeneration = generation,
                    observedAt = HostRpc.Utc(DateTimeOffset.UtcNow),
                    settings = new Dictionary<string, string>()
                });
            }
        }
        return new GameContextWatch(settings.Key, generation, context.LogPoll, rpc, log, ini, iniPath, TimeProvider.System, nextGeneration, context.IniSeconds);
    }

    private static bool PathFailure(Exception error) => error is IOException or InvalidDataException or UnauthorizedAccessException or ArgumentException;

    internal void UpdateSession(VerifiedLifetime? session) => Volatile.Write(ref observedSession, session);

    internal async Task RunAsync(CancellationToken ct)
    {
        if (log is null && ini is null) return;
        using var timer = new PeriodicTimer(logPoll, time);
        do { await PollAsync(ct).ConfigureAwait(false); }
        while (await timer.WaitForNextTickAsync(ct).ConfigureAwait(false));
    }

    internal async Task PollAsync(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        var now = time.GetTimestamp();
        var session = Volatile.Read(ref observedSession);
        var changed = session != activeSession;
        if (changed)
        {
            activeSession = session;
            cursor = checked(cursor + 1);
            pendingReset = null;
            lastLog = null;
        }
        if (log is not null && session is not null && (lastLog is null || time.GetElapsedTime(lastLog.Value, now) >= nextLog))
        {
            var batch = await log.PollAsync(cursor, ct).ConfigureAwait(false);
            ct.ThrowIfCancellationRequested();
            lastLog = now;
            nextLog = batch.NextPoll == TimeSpan.FromMilliseconds(250) ? logPoll : batch.NextPoll;
            if (session == Volatile.Read(ref observedSession)) PublishLog(session, batch);
        }
        if (ini is not null)
        {
            var stamp = ReadStamp(iniPath!);
            if (changed || stamp != lastStamp || lastIni is null || time.GetElapsedTime(lastIni.Value, now) >= iniPoll)
            {
                lastStamp = stamp;
                lastIni = now;
                var keys = await ini.ReadApprovedKeysAsync(iniGame, ct).ConfigureAwait(false);
                ct.ThrowIfCancellationRequested();
                PublishIni(keys);
            }
        }
    }

    private static IniStamp? ReadStamp(string path)
    {
        try
        {
            var info = new FileInfo(path);
            return info.Exists ? new IniStamp(info.Length, info.LastWriteTimeUtc) : null;
        }
        catch (Exception ex) when (PathFailure(ex)) { return null; }
    }

    private void PublishIni(IniObservation keys)
    {
        var settings = new Dictionary<string, string>(StringComparer.Ordinal);
        if (keys.Selected is not null) settings["itemFilter"] = keys.Selected;
        if (keys.Loaded is not null) settings["itemFilterLoadedSuccessfully"] = keys.Loaded;
        if (JsonSerializer.SerializeToUtf8Bytes(settings).Length > MaxFrame - 256) settings.Clear();
        _ = rpc.Push(new { kind = "iniObservation", game, sourceGeneration = generation, observedAt = HostRpc.Utc(time.GetUtcNow()), settings });
    }

    private void PublishLog(VerifiedLifetime session, TailBatch batch)
    {
        var sessionId = new { pid = session.Pid, processStartTime = session.StartedAt };
        var observedAt = HostRpc.Utc(time.GetUtcNow());
        if (batch.ResetReason is { } reason)
        {
            generation = nextGeneration?.Invoke() ?? checked(generation + 1);
            pendingReset = reason;
        }
        foreach (var code in batch.Warnings) ObservationRelay.Report(rpc, game, generation, "clientlog", code);
        if (pendingReset is { } reset)
        {
            var status = rpc.Push(new { kind = "contextReset", game, sourceGeneration = generation, observedAt, sessionId, reason = reset.ToString() });
            if (status is not (CoreStatus.Ok or CoreStatus.Evicted)) return;
            pendingReset = null;
        }
        if (batch.Lines.Count == 0) return;

        var packet = new { kind = "logLines", game, sourceGeneration = generation, observedAt, sessionId, lines = new List<string>() };
        var envelope = JsonSerializer.SerializeToUtf8Bytes(packet).Length;
        var length = envelope;
        foreach (var line in batch.Lines)
        {
            var encoded = JsonEncodedText.Encode(line).EncodedUtf8Bytes.Length + 2;
            if (envelope + encoded > MaxFrame)
            {
                ObservationRelay.Report(rpc, game, generation, "clientlog", "source.clientlog.line_too_long");
                continue;
            }
            int separator = packet.lines.Count == 0 ? 0 : 1;
            if (length + separator + encoded > MaxFrame)
            {
                _ = rpc.Push(packet);
                packet.lines.Clear();
                length = envelope;
                separator = 0;
            }
            packet.lines.Add(line);
            length += separator + encoded;
        }
        if (packet.lines.Count > 0) _ = rpc.Push(packet);
    }
}
