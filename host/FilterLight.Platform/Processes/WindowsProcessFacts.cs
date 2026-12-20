using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Platform.Processes;

/// <summary>Reads OS metadata for candidate process names and requested PIDs.</summary>
public sealed class WindowsProcessFacts : IProcessFacts
{
    private readonly HashSet<string> candidateNames;

    public WindowsProcessFacts(IEnumerable<string> executablePaths)
    {
        ArgumentNullException.ThrowIfNull(executablePaths);
        candidateNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var path in executablePaths)
        {
            var name = Path.GetFileNameWithoutExtension(path);
            if (string.IsNullOrEmpty(name))
            {
                throw new ArgumentException("Candidate executable names must be nonempty.", nameof(executablePaths));
            }

            // A basename only narrows enumeration. The core verifies the full image path.
            candidateNames.Add(name);
        }
    }

    public Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken) =>
        Task.Run(() => Snapshot(cancellationToken), cancellationToken);

    public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken)
    {
        ArgumentOutOfRangeException.ThrowIfZero(pid);
        return Task.Run(() => WindowsProcessQuery.Lookup(pid, cancellationToken), cancellationToken);
    }

    private ProcessSnapshot Snapshot(CancellationToken cancellationToken)
    {
        // A process begun during enumeration must not be declared absent by this snapshot.
        var startedAt = DateTimeOffset.UtcNow;
        var processes = new List<ProcessFact>();
        var inspected = new HashSet<uint>();
        var uninspected = new List<uint>();

        foreach (var name in candidateNames)
        {
            cancellationToken.ThrowIfCancellationRequested();
            var candidates = Enumerate(name);
            try
            {
                foreach (var candidate in candidates)
                {
                    cancellationToken.ThrowIfCancellationRequested();
                    if (candidate.Id <= 0 || !inspected.Add((uint)candidate.Id))
                    {
                        continue;
                    }

                    var pid = (uint)candidate.Id;
                    try
                    {
                        var process = WindowsProcessQuery.Lookup(pid, cancellationToken);
                        if (process is not null)
                        {
                            processes.Add(process);
                        }
                    }
                    catch (ProcessFactsException)
                    {
                        uninspected.Add(pid);
                    }
                }
            }
            finally
            {
                foreach (var candidate in candidates)
                {
                    candidate.Dispose();
                }
            }
        }

        cancellationToken.ThrowIfCancellationRequested();
        return new ProcessSnapshot(startedAt, processes.AsReadOnly(), uninspected.AsReadOnly());
    }

    private static Process[] Enumerate(string name)
    {
        try
        {
            return Process.GetProcessesByName(name);
        }
        catch (Win32Exception error)
        {
            throw new ProcessFactsException(error.NativeErrorCode == 5
                ? ProcessFactsFault.AccessDenied
                : ProcessFactsFault.Unavailable);
        }
        catch (InvalidOperationException)
        {
            throw new ProcessFactsException(ProcessFactsFault.Unavailable);
        }
    }
}
