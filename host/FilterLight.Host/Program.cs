using System;
using System.IO;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Lifecycle;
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
    private static int Main(string[] args)
    {
        if (args is [SyncRootQuery.Argument]) return SyncRootQuery.RunHelperAsync().GetAwaiter().GetResult();
        if (args is [CloudProviderProcess.Argument]) return CloudProviderProcess.RunHelperAsync().GetAwaiter().GetResult();
        if (args is ["--probe", var path]) return Probe.Reader.Open(path);
        if (args is ["--tray"]) return Desktop.Run(instance => RunAsync(args, instance));
        if (args is not ([] or ["--headless"] or ["--headless", "--profile", _])) return 2;

        if (args.Length != 0) return RunAsync(args, null).GetAwaiter().GetResult();
        return Desktop.Run(instance => RunAsync(args, instance));
    }

    private static async Task<int> RunAsync(string[] args, SingleInstance? instance)
    {
        using var stop = new CancellationTokenSource();
        ConsoleCancelEventHandler handler = (_, signal) =>
        {
            signal.Cancel = true;
            _ = stop.CancelAsync();
        };
        Console.CancelKeyPress += handler;
        try
        {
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

            if (instance is not null)
            {
                using var desktop = new Desktop(application, local, stop.Token, args is ["--tray"]);
                return await desktop.RunAsync(instance).ConfigureAwait(true);
            }
            await application.StartAsync(stop.Token).ConfigureAwait(false);
            Console.WriteLine("FilterLight ready.");
            var completion = application.WaitForCompletionAsync(stop.Token);
            if (Console.IsInputRedirected)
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
            if (instance is not null) throw;
            Console.Error.WriteLine(Emergency.Describe(ex).Text);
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
