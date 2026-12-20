using System;
using System.Collections.Generic;
using System.IO;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Messages;
using FilterLight.Host.SystemEvents;
using FilterLight.Interop;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Detectors.CloudFiles;
using FilterLight.Platform.Probes;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;

namespace FilterLight.Host;

internal static class Program
{
    [STAThread]
    private static async Task<int> Main(string[] args)
    {
        if (args is [SyncRootQuery.Argument]) return await SyncRootQuery.RunHelperAsync().ConfigureAwait(false);
        if (args is [CloudProviderProcess.Argument]) return await CloudProviderProcess.RunHelperAsync().ConfigureAwait(false);
        if (args is ["--probe", var path]) return Probe.Reader.Open(path);
        if (args is not ([] or ["--headless"] or ["--headless", "--profile", _])) return 2;

        using var stop = new CancellationTokenSource();
        ConsoleCancelEventHandler handler = (_, signal) =>
        {
            signal.Cancel = true;
            _ = stop.CancelAsync();
        };
        Console.CancelKeyPress += handler;
        try
        {
            bool headless = args.Length > 0;
            string? isolated = args is ["--headless", "--profile", var profile] ? GameSettings.LocalPath(profile) : null;
            var local = isolated ?? DefaultLocalProfile();
            if (isolated is not null) GameSettings.CreateDirectory(isolated);
            using var config = isolated is null ? new WindowsConfigStore() : WindowsConfigStore.ForProfile(isolated);
            using var secrets = isolated is null ? new WindowsSecretStore() : WindowsSecretStore.ForProfile(isolated);
            var assets = GameSettings.LocalPath(Path.Combine(local, "sounds"));
            var uploads = GameSettings.LocalPath(Path.Combine(local, "uploads"));
            var sources = new WindowsGameSources(new EnvironmentProbe(), new AudioImporter(), uploads);
            await using var application = new HostApplication(callback => new CoreClient(callback), config, secrets,
                sources, assets, paths => new WindowsProcessFacts(paths), WindowsSystemEventThread.RunAsync);

            await application.StartAsync(stop.Token).ConfigureAwait(false);
            if (!headless && await application.StartDashboardAsync(stop.Token).ConfigureAwait(false) is { } problem)
            {
                var severity = application.NeedsSetup ? Severity.Critical : Severity.Error;
                var message = new MessageCatalog().Render(problem, severity, new Dictionary<string, JsonElement>());
                Console.Error.WriteLine(message.Text);
            }
            if (headless) Console.WriteLine("FilterLight ready.");
            var completion = application.WaitForCompletionAsync(stop.Token);
            if (headless && Console.IsInputRedirected)
            {
                var input = WaitForInputCloseAsync(stop.Token);
                await Task.WhenAny(completion, input).ConfigureAwait(false);
                if (completion.IsCompleted) await completion.ConfigureAwait(false);
            }
            else await completion.ConfigureAwait(false);
            return 0;
        }
        catch (OperationCanceledException) when (stop.IsCancellationRequested) { return 0; }
        catch (Exception ex) when (ex is BootstrapException or CoreException or IOException or InvalidDataException or UnauthorizedAccessException or
            ArgumentException or BadImageFormatException or DllNotFoundException or EntryPointNotFoundException or TimeoutException or JsonException)
        {
            var code = ex switch
            {
                BootstrapException bootstrap => bootstrap.Code,
                CoreException native => native.Code,
                _ => "core.startup_failed",
            };
            var message = new MessageCatalog().Render(code, Severity.Critical, new Dictionary<string, JsonElement>());
            Console.Error.WriteLine(message.Text);
            return 1;
        }
        finally
        {
            Console.CancelKeyPress -= handler;
            await stop.CancelAsync().ConfigureAwait(false);
        }
    }

    private static string DefaultLocalProfile()
    {
        var folder = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData, Environment.SpecialFolderOption.DoNotVerify);
        if (folder.Length == 0) throw new BootstrapException("core.startup_failed");
        return GameSettings.LocalPath(Path.Combine(folder, "FilterLight"));
    }

    private static async Task WaitForInputCloseAsync(CancellationToken ct)
    {
        while (await Console.In.ReadLineAsync(ct).ConfigureAwait(false) is not null) { }
    }
}
