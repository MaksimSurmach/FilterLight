using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Lifecycle;
using FilterLight.Interop;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;

namespace FilterLight.Tests.DesktopSmoke;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        if (args is not ([] or ["--force-browser"]))
        {
            Console.Error.WriteLine("The desktop smoke fixture accepts only --force-browser.");
            return 2;
        }

        return Desktop.Run(instance => RunAsync(instance, args.Length != 0), applicationId: "FilterLight.DesktopSmoke");
    }

    private static async Task<int> RunAsync(SingleInstance instance, bool forceBrowser)
    {
        var profile = Directory.CreateTempSubdirectory("FilterLight-DesktopSmoke-");
        try
        {
            if (forceBrowser)
            {
                // A file at the profile path makes embedded initialization fail before WebView2 starts.
                File.WriteAllText(Path.Combine(profile.FullName, "WebView2"), string.Empty);
            }

            await using var app = new HostApplication(
                callback => new CoreClient(callback), new Config(), new Secrets(), new GameSources(),
                Path.Combine(profile.FullName, "sounds"), _ => new Processes());
            using var desktop = new Desktop(app, profile.FullName, CancellationToken.None);
            // Share the actual menu for accessible testing when the Windows shell
            // hides its notification area. No commands are replayed or simulated.
            using var controls = new Form
            {
                Text = "FilterLight fixture controls", Width = 320, Height = 110,
                StartPosition = FormStartPosition.Manual, Left = 25, Top = 60,
            };
            using var button = new Button { Dock = DockStyle.Fill, Text = "Show tray menu" };
            button.Click += (_, _) => desktop.TrayMenu.Show(button, 0, button.Height);
            controls.Controls.Add(button);
            controls.Show();
            return await desktop.RunAsync(instance).ConfigureAwait(true);
        }
        finally
        {
            try { profile.Delete(recursive: true); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                Console.Error.WriteLine("The disposable desktop smoke profile could not be removed.");
            }
        }
    }

    private sealed class Config : IConfigStore
    {
        private static readonly byte[] Document = """
            {
              "schemaVersion": 1,
              "revision": 0,
              "commitId": "fixture-desktop",
              "app": { "executionMode": "logOnly" },
              "games": {},
              "targets": [],
              "pipelines": [],
              "ui": { "wizardCompleted": true }
            }
            """u8.ToArray();

        public Task<ReadResult> ReadAsync(ConfigSlot slot, CancellationToken ct)
        {
            ct.ThrowIfCancellationRequested();
            return Task.FromResult(slot == ConfigSlot.Primary
                ? new ReadResult(ReadStatus.Found, Document, null)
                : new ReadResult(ReadStatus.Missing, default, null));
        }

        public Task<WriteResult> WriteAsync(CommitRequest request, CancellationToken ct)
        {
            ct.ThrowIfCancellationRequested();
            return Task.FromResult(new WriteResult(WriteStatus.Rejected, StorageFault.Write(StorageFailure.ReadOnly)));
        }
    }

    private sealed class Secrets : ISecretStore
    {
        public Task<SecretRef> SetAsync(SecretId id, ReadOnlyMemory<byte> value, CancellationToken ct) =>
            Task.FromException<SecretRef>(new SecretStoreException(StorageFailure.SecretUnavailable));

        public Task<SecretLease> GetAsync(SecretRef reference, CancellationToken ct) =>
            Task.FromException<SecretLease>(new SecretStoreException(StorageFailure.SecretUnavailable));

        public Task DeleteAsync(SecretRef reference, CancellationToken ct) =>
            Task.FromException(new SecretStoreException(StorageFailure.SecretUnavailable));
    }

    private sealed class GameSources : IGameSources
    {
        public Task<SourceStart> StartAsync(GameSettings game, ulong generation, HostRpc rpc, CancellationToken ct) =>
            Task.FromResult(new SourceStart("off", []));
    }

    private sealed class Processes : IProcessFacts
    {
        public Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken) =>
            Task.FromResult(new ProcessSnapshot(DateTimeOffset.UtcNow, [], []));

        public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken) =>
            Task.FromResult<ProcessFact?>(null);
    }
}
