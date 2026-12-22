using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;

namespace FilterLight.Platform.Filters;

public enum GameId { Poe1, Poe2 }
public sealed record SoundPreparation(string EventName, string OwnedWavPath, ApprovedAudioInput Input);
/// The Rust planner renders FilterBytes against the fresh generation directory supplied by the host.
public sealed record GenerationPlan(GameId Game, Guid Generation, byte[] FilterBytes,
    string? SourceSha256, IReadOnlyList<SoundPreparation> Sounds);
public sealed record PublishResult(string? Error, IReadOnlyList<string> LongSounds);
public enum Integrity { Healthy, Restored, Busy, Failed }
public sealed record EventCheck(string EventName, Integrity State)
{
    public string? Error => State == Integrity.Failed ? "sound.restore_failed" : null;
}
public sealed record IntegrityReport(bool FilterCurrent, IReadOnlyList<EventCheck> Sounds);
public sealed record ActiveFilterGeneration(Guid Id, IReadOnlyList<string> EventNames, bool UsesCloudFiles, bool FilterCurrent);
public interface IFilterPublisher
{
    Task<PublishResult> PublishAsync(GenerationPlan plan, CancellationToken ct);
    Task<IntegrityReport> CheckAsync(GameId game, CancellationToken ct);
}

// One binding per confirmed game/filter destination. Never take paths from a recovery journal.
public sealed partial class FilterPublisher : IFilterPublisher
{
    private sealed record Stamp(long Size, long Written, long Created, FileAttributes Attributes)
    {
        public static Stamp? Read(string path)
        {
            var file = new FileInfo(path);
            return file.Exists ? new(file.Length, file.LastWriteTimeUtc.Ticks, file.CreationTimeUtc.Ticks, file.Attributes) : null;
        }
    }
    private sealed record Asset(string Hash, Stamp Stamp);
    private sealed record Manifest(Guid Generation, string? SourceHash, Dictionary<string, Asset> Assets,
        Guid? Previous, bool Cloud, string JournalName);
    private readonly Dictionary<string, Stamp> checkedStamps = new(StringComparer.Ordinal);
    private Guid checkedGeneration;
    private readonly Dictionary<string, Stamp?> observed = new(StringComparer.OrdinalIgnoreCase);
    public Func<string, bool>? RepairAllowed { private get; init; }

    // Metadata only. Opening a watched WAV would itself trigger an oplock break.
    public bool AssetsChanged() => observed.Any(pair => Stamp.Read(pair.Key) != pair.Value);

    // Only a previously approved root can authorize replacing an existing copy.
    // The destination digest and the generation's separate marker must both match.
    internal FilterPublisher? PreviousPublisher { get; init; }

    internal bool OwnsCurrentCopy()
    {
        if (!File.Exists(destination) || !Directory.Exists(owned)) return false;
        try
        {
            LocalFiles.Validate(owned);
            _ = ReadCandidate(Journal(DigestFile(destination)));
            return true;
        }
        catch (Exception ex) when (Recoverable(ex)) { return false; }
    }

    public bool HasPublishedCopy()
    {
        try
        {
            using var lease = Acquire();
            if (File.Exists(destination))
            {
                _ = ReadCandidate(Journal(DigestFile(destination)));
                return true;
            }
            var pattern = Path.GetFileName(Journal(new string('?', 64)));
            foreach (var journal in Directory.EnumerateFiles(owned, pattern).Take(32))
            {
                try { _ = ReadCandidate(journal); return true; }
                catch (Exception ex) when (Recoverable(ex)) { continue; }
            }
        }
        catch (Exception ex) when (Recoverable(ex)) { return false; }
        return false;
    }
    private readonly GameId game;
    private readonly string? original;
    private readonly string destination;
    private readonly string owned;
    private readonly IAudioImporter importer;
    private readonly Action<string, string>? verifyPlaceholder;

    public FilterPublisher(GameId game, string ownedDirectory, string? originalFilter, string generatedFilter,
        IAudioImporter importer, Action<string, string>? verifyPlaceholder = null)
    {
        this.game = game;
        this.importer = importer;
        this.verifyPlaceholder = verifyPlaceholder;
        original = originalFilter;
        destination = generatedFilter;
        owned = ownedDirectory;
    }

    private string GameName => game == GameId.Poe1 ? "poe1" : "poe2";
    public string SoundDirectory(Guid id) => Path.Combine(owned, id.ToString("N"), GameName,
        verifyPlaceholder == null ? "plain" : "cloudfiles");
    public string BackupDirectory(Guid id) => Path.Combine(owned, id.ToString("N"), GameName, "backup");

    private static string Digest(byte[] bytes) => Convert.ToHexString(SHA256.HashData(bytes));
    private static string DigestFile(string path)
    {
        using var stream = LocalFiles.Read(path);
        return Convert.ToHexString(SHA256.HashData(stream));
    }

    private static void WriteNew(string path, byte[] bytes)
    {
        LocalFiles.Validate(path);
        using var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None);
        file.Write(bytes);
        file.Flush(true);
    }

    private static Stamp Replace(string path, byte[] bytes, bool overwrite, CancellationToken ct, bool repair = false)
    {
        LocalFiles.Validate(path);
        var temporary = Path.Combine(Path.GetDirectoryName(path)!, Path.GetRandomFileName());
        WriteNew(temporary, bytes);
        try
        {
            ct.ThrowIfCancellationRequested();
            // Even a reader sharing delete must defer repair. Windows requires our
            // exclusive probe to close before renaming over the old file.
            if (repair && overwrite)
                File.Open(path, FileMode.Open, FileAccess.Read, FileShare.None).Dispose();
            var stamp = Stamp.Read(temporary) ?? throw new InvalidDataException();
            File.Move(temporary, path, overwrite);
            return stamp;
        }
        finally { File.Delete(temporary); }
    }

    internal static string JournalPrefix(string gameName, string path) =>
        gameName + "-" + Digest(Encoding.UTF8.GetBytes(path)) + "-";

    private string Journal(string hash) => Path.Combine(owned, JournalPrefix(GameName, destination) + hash + ".json");

    private Manifest Current()
    {
        using var stream = LocalFiles.Read(Journal(DigestFile(destination)));
        var manifest = JsonSerializer.Deserialize<Manifest>(stream);
        if (manifest?.Assets == null || manifest.Generation == Guid.Empty) throw new InvalidDataException();
        foreach (var name in manifest.Assets.Keys) ValidateName(name);
        return manifest;
    }

    private static void ValidateName(string name)
    {
        if (string.IsNullOrWhiteSpace(name) || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
            throw new InvalidDataException();
    }

    private static bool Recoverable(Exception ex) =>
        ex is IOException or UnauthorizedAccessException or InvalidDataException or JsonException or ArgumentException;

    // A nonblocking per-game file lease also serializes distinct publisher instances
    // and is released by Windows on process exit. Never truncate or delete the lock.
    private FileStream Acquire()
    {
        var path = Path.Combine(owned, GameName + ".publish.lock");
        LocalFiles.Validate(path);
        Directory.CreateDirectory(owned);
        return new FileStream(path, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
    }

    public Task<PublishResult> PublishAsync(GenerationPlan plan, CancellationToken ct) => PublishAsync(plan, null, ct);

    internal async Task<PublishResult> PublishAsync(GenerationPlan plan, Func<Task<string?>>? arm, CancellationToken ct)
    {
        var warnings = new List<string>();
        try
        {
            ct.ThrowIfCancellationRequested();
            using var lease = Acquire();
            LocalFiles.Validate(destination);
            if (plan.Game != game || plan.Generation == Guid.Empty ||
                !destination.EndsWith(".filter", StringComparison.OrdinalIgnoreCase) ||
                string.Equals(original, destination, StringComparison.OrdinalIgnoreCase) ||
                (original != null && !string.Equals(Path.GetDirectoryName(original), Path.GetDirectoryName(destination), StringComparison.OrdinalIgnoreCase)))
                throw new InvalidDataException();

            var root = SoundDirectory(plan.Generation);
            var backup = BackupDirectory(plan.Generation);
            LocalFiles.Validate(root);
            LocalFiles.Validate(backup);
            Directory.CreateDirectory(root);
            Directory.CreateDirectory(backup);
            WriteNew(Path.Combine(backup, ".reserved"), []);
            var hashes = new Dictionary<string, Asset>(StringComparer.OrdinalIgnoreCase);
            foreach (var item in plan.Sounds)
            {
                ct.ThrowIfCancellationRequested();
                ValidateName(item.EventName);
                var file = item.EventName + ".wav";
                var path = Path.Combine(root, file);
                if (path != item.OwnedWavPath || plan.FilterBytes.AsSpan().IndexOf(Encoding.UTF8.GetBytes(path)) < 0)
                    throw new InvalidDataException();
                var audio = await importer.ImportAsync(item.Input, ct).ConfigureAwait(false);
                if (audio.Warning != null) warnings.Add(item.EventName);
                var hash = Digest(audio.Wave);
                var spare = Path.Combine(backup, file);
                WriteNew(spare, audio.Wave);
                WriteNew(path, audio.Wave);
                verifyPlaceholder?.Invoke(path, item.EventName);
                if (DigestFile(spare) != hash || DigestFile(path) != hash) throw new InvalidDataException();
                hashes.Add(item.EventName, new(hash, Stamp.Read(path) ?? throw new InvalidDataException()));
            }

            // The relay stays muted until the host accepts this generation. Arm only verified
            // files and leave the old copy intact if the detector cannot watch the new files.
            if (arm is not null && await arm().ConfigureAwait(false) is { } fault) return new(fault, warnings);
            // The filter's own hash selects the manifest on restart, even across a crash at rename.
            using var source = original == null ? null : LocalFiles.Read(original);
            var sourceHash = source == null ? null : Convert.ToHexString(SHA256.HashData(source));
            if (!string.Equals(sourceHash, plan.SourceSha256, StringComparison.OrdinalIgnoreCase))
                throw new InvalidDataException();
            bool overwrite = File.Exists(destination);
            var prior = PreviousPublisher;
            if (prior != null && (prior.game != game || prior.destination != destination))
                throw new InvalidDataException("Mismatched publication destination.");
            using var priorLease = overwrite ? prior?.Acquire() : null;
            var owner = prior ?? this;
            Guid? previous = overwrite ? owner.ReadCandidate(owner.Journal(DigestFile(destination))).Generation : null;
            var journal = Journal(Digest(plan.FilterBytes));
            var bytes = JsonSerializer.SerializeToUtf8Bytes(new Manifest(plan.Generation, sourceHash, hashes, previous, verifyPlaceholder != null, Path.GetFileName(journal)));
            WriteNew(Path.Combine(backup, ".manifest"), SHA256.HashData(bytes));
            Replace(journal, bytes, true, ct);
            observed.Clear();
            if (original is not null) observed[original] = Stamp.Read(original);
            foreach (var item in plan.Sounds) observed[item.OwnedWavPath] = hashes[item.EventName].Stamp;
            observed[destination] = Replace(destination, plan.FilterBytes, overwrite, ct);
            return new(null, warnings);
        }
        catch (InvalidAudioException) { return new("sound.invalid_audio", []); }
        catch (Exception ex) when (Recoverable(ex)) { return new("filter.publish_failed", []); }
    }

    public Task<IntegrityReport> CheckAsync(GameId game, CancellationToken ct) =>
        Task.Run(() => Check(game, ct), ct);

    public Task<bool> UsesCloudFilesAsync(CancellationToken ct) => Task.Run(() =>
    {
        using var lease = Acquire();
        return ReadCandidate(Journal(DigestFile(destination))).Cloud;
    }, ct);

    public Task<EventCheck> RestoreSoundAsync(string eventName, CancellationToken ct) => Task.Run(() =>
    {
        using var lease = Acquire();
        ValidateName(eventName);
        var manifest = ReadCandidate(Journal(DigestFile(destination)));
        if (manifest.Cloud != (verifyPlaceholder != null) || !manifest.Assets.ContainsKey(eventName))
            return new EventCheck(eventName, Integrity.Failed);
        return CheckCurrent(manifest, ct, eventName).Sounds.Single();
    }, ct);

    // The verified backup is outside both detector roots. Reading the active
    // WAV for a preview could otherwise break its oplock and look like a drop.
    public Task<byte[]> ReadSoundBackupAsync(string eventName, CancellationToken ct) => Task.Run(() =>
    {
        using var lease = Acquire();
        ct.ThrowIfCancellationRequested();
        ValidateName(eventName);
        var manifest = ReadCandidate(Journal(DigestFile(destination)));
        if (!manifest.Assets.TryGetValue(eventName, out var asset)) throw new InvalidDataException("Unknown owned sound.");
        using var input = LocalFiles.Read(Path.Combine(BackupDirectory(manifest.Generation), eventName + ".wav"));
        if (input.Length is <= 0 or > AudioImporter.Limit) throw new InvalidDataException("Invalid owned sound.");
        var wave = new byte[input.Length];
        input.ReadExactly(wave);
        if (!Digest(wave).Equals(asset.Hash, StringComparison.Ordinal)) throw new InvalidDataException("Invalid owned sound.");
        return wave;
    }, ct);

    /// <summary>Verifies the published journal and its owned sounds before arming a source.</summary>
    public Task<ActiveFilterGeneration?> ReadActiveGenerationAsync(CancellationToken ct) => Task.Run(() =>
    {
        using var lease = Acquire();
        if (!File.Exists(destination)) return null;
        observed.Clear();
        observed[destination] = Stamp.Read(destination);
        if (original is not null) observed[original] = Stamp.Read(original);
        var manifest = ReadCandidate(Journal(DigestFile(destination)));
        if (manifest.Cloud != (verifyPlaceholder != null)) throw new InvalidDataException("The active detector mode changed.");
        foreach (var name in manifest.Assets.Keys) ValidateName(name);
        var integrity = CheckCurrent(manifest, ct);
        if (integrity.Sounds.Any(check => check.State is Integrity.Failed or Integrity.Busy))
            throw new InvalidDataException("The active sound generation could not be verified.");
        foreach (var name in manifest.Assets.Keys)
        {
            var path = Path.Combine(SoundDirectory(manifest.Generation), name + ".wav");
            observed[path] = checkedStamps.GetValueOrDefault(name, manifest.Assets[name].Stamp);
        }
        return new ActiveFilterGeneration(manifest.Generation, [.. manifest.Assets.Keys], manifest.Cloud, integrity.FilterCurrent);
    }, ct);

    private IntegrityReport Check(GameId requested, CancellationToken ct)
    {
        if (game != requested) throw new ArgumentOutOfRangeException(nameof(requested));
        try
        {
            using var lease = Acquire();
            return CheckCurrent(Current(), ct);
        }
        catch (Exception ex) when (Recoverable(ex)) { return new(false, []); }
    }

    private IntegrityReport CheckCurrent(Manifest manifest, CancellationToken ct, string? eventName = null)
    {
        bool current;
        try { current = (original == null ? null : DigestFile(original)) == manifest.SourceHash; }
        catch (Exception ex) when (Recoverable(ex)) { current = false; }

        List<EventCheck> checks = [];
        if (checkedGeneration != manifest.Generation)
        {
            checkedStamps.Clear();
            checkedGeneration = manifest.Generation;
        }
        foreach (var (name, asset) in manifest.Assets)
        {
            if (eventName is not null && !name.Equals(eventName, StringComparison.OrdinalIgnoreCase)) continue;
            ct.ThrowIfCancellationRequested();
            try
            {
                var path = Path.Combine(SoundDirectory(manifest.Generation), name + ".wav");
                if (asset?.Stamp == null || string.IsNullOrEmpty(asset.Hash)) throw new InvalidDataException();
                var hash = asset.Hash;
                var state = Integrity.Healthy;
                // Opening an unchanged plain WAV would itself break the detector's oplock.
                var stamp = Stamp.Read(path);
                if (verifyPlaceholder == null && stamp == checkedStamps.GetValueOrDefault(name, asset.Stamp))
                {
                    checks.Add(new(name, state));
                    continue;
                }
                LocalFiles.Validate(path);
                if (stamp == null || (stamp != checkedStamps.GetValueOrDefault(name, asset.Stamp) && DigestFile(path) != hash))
                {
                    if (eventName is null && RepairAllowed?.Invoke(name) == false)
                    {
                        checks.Add(new(name, Integrity.Failed));
                        continue;
                    }
                    using var backup = LocalFiles.Read(Path.Combine(BackupDirectory(manifest.Generation), name + ".wav"));
                    if (backup.Length > AudioImporter.Limit) throw new InvalidDataException();
                    var bytes = new byte[backup.Length];
                    backup.ReadExactly(bytes);
                    if (Digest(bytes) != hash) throw new InvalidDataException();
                    Replace(path, bytes, File.Exists(path), ct, repair: true);
                    state = Integrity.Restored;
                }
                verifyPlaceholder?.Invoke(path, name);
                checkedStamps[name] = state == Integrity.Restored
                    ? Stamp.Read(path) ?? throw new InvalidDataException()
                    : stamp ?? throw new InvalidDataException();
                checks.Add(new(name, state));
            }
            catch (IOException ex) when ((ex.HResult & 0xffff) is 32 or 33) { checks.Add(new(name, Integrity.Busy)); }
            catch (Exception ex) when (Recoverable(ex)) { checks.Add(new(name, Integrity.Failed)); }
        }
        return new(current, checks);
    }
}
