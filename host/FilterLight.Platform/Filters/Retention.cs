using System;
using System.Collections.Generic;
using System.IO;
using System.Security.Cryptography;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Detectors.CloudFiles;

namespace FilterLight.Platform.Filters;

public readonly record struct CleanupReport(int Removed, bool Deferred);

public sealed partial class FilterPublisher
{
    // Unknown or partially inspected sessions must return false.
    public Task<CleanupReport> CleanupAsync(Func<bool> confirmedIdle, CancellationToken ct) =>
        Task.Run(() => Cleanup(confirmedIdle, ct), ct);

    private CleanupReport Cleanup(Func<bool> confirmedIdle, CancellationToken ct)
    {
        int removed = 0;
        bool deferred = false;
        try
        {
            if (!confirmedIdle()) return new(0, true);
            using var lease = Acquire();
            var active = ReadCandidate(Journal(DigestFile(destination)));
            if (active.Previous == null) return new(0, false);
            var pattern = Path.GetFileName(Journal(new string('?', 64)));
            foreach (var journal in Directory.EnumerateFiles(owned, pattern))
            {
                ct.ThrowIfCancellationRequested();
                try
                {
                    if (!confirmedIdle() || ReadCandidate(Journal(DigestFile(destination))).Generation != active.Generation) return new(removed, true);
                    var candidate = ReadCandidate(journal);
                    if (candidate.Generation == active.Generation || candidate.Generation == active.Previous) continue;
                    if (RemoveVerified(candidate, journal, confirmedIdle)) removed++;
                    else deferred = true;
                }
                catch (Exception ex) when (Recoverable(ex) || ex is DllNotFoundException or EntryPointNotFoundException)
                {
                    deferred = true;
                }
            }
        }
        catch (Exception ex) when (Recoverable(ex)) { deferred = true; }
        return new(removed, deferred);
    }

    private Manifest ReadCandidate(string journal)
    {
        using var stream = LocalFiles.Read(journal);
        if (stream.Length > 4 * 1024 * 1024) throw new InvalidDataException();
        var bytes = new byte[stream.Length];
        stream.ReadExactly(bytes);
        var candidate = JsonSerializer.Deserialize<Manifest>(bytes);
        if (candidate?.Assets == null || candidate.Generation == Guid.Empty || candidate.JournalName != Path.GetFileName(journal)) throw new InvalidDataException();
        using var marker = LocalFiles.Read(Path.Combine(BackupDirectory(candidate.Generation), ".manifest"));
        Span<byte> expected = stackalloc byte[32];
        if (marker.Length != expected.Length) throw new InvalidDataException();
        marker.ReadExactly(expected);
        if (!expected.SequenceEqual(SHA256.HashData(bytes))) throw new InvalidDataException();
        return candidate;
    }

    private bool RemoveVerified(Manifest candidate, string journal, Func<bool> confirmedIdle)
    {
        var generation = Path.Combine(owned, candidate.Generation.ToString("N"));
        var gameFolder = Path.Combine(generation, GameName);
        var plain = Path.Combine(gameFolder, candidate.Cloud ? "cloudfiles" : "plain");
        var backup = BackupDirectory(candidate.Generation);
        var expected = new HashSet<string>(StringComparer.Ordinal);
        foreach (var (name, asset) in candidate.Assets)
        {
            ValidateName(name);
            foreach (var folder in new[] { plain, backup })
            {
                var path = Path.Combine(folder, name + ".wav");
                if (!expected.Add(path) || asset == null || DigestFile(path) != asset.Hash) return false;
            }
        }
        var reservation = Path.Combine(backup, ".reserved");
        LocalFiles.Validate(reservation);
        if (new FileInfo(reservation).Length != 0) return false;
        expected.Add(reservation);
        expected.Add(Path.Combine(backup, ".manifest"));
        var owner = Path.Combine(plain, ".filterlight-owner");
        if (candidate.Cloud) expected.Add(owner);
        if (!expected.SetEquals(EnumerateFiles(plain, backup))) return false;
        if (!confirmedIdle()) return false;
        if (candidate.Cloud)
        {
            var root = CloudRoot.Open(generation, GameName);
            var state = new WindowsCloudApi().Inspect(root);
            if (state == RootState.Foreign) return false;
            if (state == RootState.Owned)
                WindowsCloudApi.Check(NativeCloud.CfUnregisterSyncRoot(root.DirectoryPath));
        }
        // Never recurse, and never delete a file obtained only from directory enumeration.
        foreach (var file in expected) File.Delete(file);
        Directory.Delete(plain);
        Directory.Delete(backup);
        File.Delete(journal);
        if (!HasEntries(gameFolder)) Directory.Delete(gameFolder);
        if (!HasEntries(generation)) Directory.Delete(generation);
        return true;
    }

    private static bool HasEntries(string path)
    {
        using var entries = Directory.EnumerateFileSystemEntries(path).GetEnumerator();
        return entries.MoveNext();
    }

    private static IEnumerable<string> EnumerateFiles(string first, string second)
    {
        foreach (var folder in new[] { first, second })
        {
            CloudRoot.EnsureLocal(folder);
            foreach (var path in Directory.EnumerateFileSystemEntries(folder)) yield return path;
        }
    }
}
