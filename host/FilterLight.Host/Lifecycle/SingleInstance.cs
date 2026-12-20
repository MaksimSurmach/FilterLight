using System;
using System.ComponentModel;
using System.Linq;
using System.Security.Principal;
using System.Threading;

namespace FilterLight.Host.Lifecycle;

/// <summary>One desktop host per Windows user. The activation object carries only a signal.</summary>
internal sealed class SingleInstance(Mutex? presence, EventWaitHandle activation) : IDisposable
{
    private readonly Lock gate = new();
    private RegisteredWaitHandle? registration;
    private int queued;
    private int disposed;

    internal bool IsPrimary => presence is not null;

    internal static string UserName(string applicationId, SecurityIdentifier user) =>
        string.Concat(applicationId, ".", user.Value);

    internal static SingleInstance Acquire(string applicationId)
    {
        ArgumentNullException.ThrowIfNull(applicationId);
        if (applicationId.Length is < 1 or > 96 ||
            !applicationId.All(character => char.IsAsciiLetterOrDigit(character) || character is '.' or '-' or '_'))
            throw new ArgumentException("Expected a simple application identifier.", nameof(applicationId));

        // Use the OS access control for the current user, including their other
        // sessions, which share the same local FilterLight configuration.
        using var identity = WindowsIdentity.GetCurrent();
        applicationId = UserName(applicationId, identity.User ?? throw new UnauthorizedAccessException());
        NamedWaitHandleOptions scope = new() { CurrentUserOnly = true, CurrentSessionOnly = false };
        var signal = new EventWaitHandle(false, EventResetMode.AutoReset, applicationId + ".Activate", scope);
        try
        {
            // Keep the named object alive instead of taking thread-affine
            // mutex ownership across the asynchronous application lifecycle.
            var mutex = new Mutex(false, applicationId + ".Primary", scope, out bool created);
            if (created) return new(mutex, signal);
            mutex.Dispose();
            return new(null, signal);
        }
        catch
        {
            signal.Dispose();
            throw;
        }
    }

    internal bool ActivatePrimary()
    {
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(disposed != 0, this);
            return !IsPrimary && activation.Set();
        }
    }

    internal void Listen(SynchronizationContext ui, Action activate)
    {
        ArgumentNullException.ThrowIfNull(ui);
        ArgumentNullException.ThrowIfNull(activate);
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(disposed != 0, this);
            if (!IsPrimary || registration is not null)
                throw new InvalidOperationException("Only the primary instance can register one activation handler.");
            registration = ThreadPool.RegisterWaitForSingleObject(activation, (_, _) =>
            {
                if (Volatile.Read(ref disposed) != 0 || Interlocked.Exchange(ref queued, 1) != 0) return;
                try
                {
                    ui.Post(_ =>
                    {
                        Interlocked.Exchange(ref queued, 0);
                        if (Volatile.Read(ref disposed) == 0) activate();
                    }, null);
                }
                catch (Exception ex) when (ex is InvalidAsynchronousStateException or InvalidOperationException)
                {
                    // The Windows message loop is already ending.
                    Interlocked.Exchange(ref queued, 0);
                }
            }, null, Timeout.Infinite, executeOnlyOnce: false);
        }
    }

    public void Dispose()
    {
        lock (gate)
        {
            if (Interlocked.Exchange(ref disposed, 1) != 0) return;
            registration?.Unregister(null);
            activation.Dispose();
            presence?.Dispose();
        }
    }
}
