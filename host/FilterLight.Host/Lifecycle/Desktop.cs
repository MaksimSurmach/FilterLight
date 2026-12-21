using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using FilterLight.Contracts.Generated;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Messages;
using FilterLight.Host.Notifications;
using FilterLight.Host.Tray;
using FilterLight.Host.Windows;
using FilterLight.Interop;
using FilterLight.Platform.Diagnostics;
using FilterLight.Platform.Foreground;

namespace FilterLight.Host.Lifecycle;

internal sealed class Desktop : IDisposable
{
    private const int Restart = 10;
    private readonly HostApplication app;
    private readonly string profile;
    private readonly CancellationTokenSource lifetime;
    private readonly NotifyIconTray tray = new();
    internal ContextMenuStrip TrayMenu => tray.Menu;
    private readonly NotificationRouter notifications;
    private readonly DiagnosticHistory history;
    private bool historyFailed;
    private readonly FocusGuard focus = new(TimeProvider.System);
    private DashboardWindowHost? window;
    private string report = "FilterLight — Starting";
    private bool open = true;
    private bool browser;
    private bool test;
    private bool toggle;
    private bool webviewFailed;
    private bool webviewReported;
    private HostProblem? bindFailure;
    private bool retryFailed;

    internal Desktop(HostApplication app, string profile, CancellationToken stop, bool minimized = false)
    {
        open = !minimized;
        this.app = app;
        this.profile = profile;
        history = new DiagnosticHistory(Path.Combine(profile, "history"), TimeProvider.System);
        lifetime = CancellationTokenSource.CreateLinkedTokenSource(stop);
        notifications = app.CreateNotificationRouter(new WindowsForegroundWindow(), new WindowsEventSink(), new MessageCatalog());
        tray.ExitRequested += lifetime.Cancel;
        tray.DiagnosticsRequested += () => Emergency.Copy(report);
        tray.OpenRequested += () => open = true;
        tray.BrowserRequested += () => browser = true;
        tray.TestDropRequested += () => test = true;
        tray.TogglePauseRequested += () => toggle = true;
    }

    internal static int Run(Func<SingleInstance, Task<int>> start, string applicationId = "FilterLight")
    {
        ApplicationConfiguration.Initialize();
        int result = 1;
        try
        {
            using var instance = SingleInstance.Acquire(applicationId);
            if (!instance.IsPrimary) return instance.ActivatePrimary() ? 0 : 1;
            using var context = new ApplicationContext();
            async void Begin(object? sender, EventArgs args)
            {
                Application.Idle -= Begin;
                try { result = await start(instance).ConfigureAwait(true); }
                catch (Exception ex)
                {
                    if (await FailureAsync(ex).ConfigureAwait(true)) result = Restart;
                }
                finally { context.ExitThread(); }
            }
            Application.Idle += Begin;
            Application.Run(context);
        }
        catch (Exception ex)
        {
            var failure = Emergency.Describe(ex is UnauthorizedAccessException or WaitHandleCannotBeOpenedException
                ? new BootstrapException("host.capability_missing") : ex);
            result = Emergency.Show($"{failure.Code}\n{failure.Text}", "Restart") ? Restart : 1;
        }
        if (result != Restart) return result;
        try
        {
            using var replacement = Process.Start(new ProcessStartInfo(Application.ExecutablePath) { UseShellExecute = false });
            return replacement is null ? 1 : 0;
        }
        catch (System.ComponentModel.Win32Exception)
        {
            MessageBox.Show(Emergency.Describe(new IOException()).Text, "FilterLight", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        }
    }

    private static async Task<bool> FailureAsync(Exception error)
    {
        var message = Emergency.Describe(error);
        using var limit = new CancellationTokenSource(TimeSpan.FromSeconds(2));
        var events = new WindowsEventSink();
        var result = EventWriteResult.Unavailable;
        try
        {
            result = await events.WriteAsync(new ProblemEpisode("startup", message.Code, EventSeverity.Critical, message.Text),
            limit.Token).WaitAsync(limit.Token).ConfigureAwait(true);
        }
        catch (OperationCanceledException) when (limit.IsCancellationRequested)
        {
            // Diagnostics must not block the emergency dialog.
        }
        var text = $"{message.Code}\n{message.Text}";
        if (result == EventWriteResult.Unavailable) text += "\n" + new MessageCatalog().Render("host.event_log_unavailable", Severity.Warning, new System.Collections.Generic.Dictionary<string, System.Text.Json.JsonElement>()).Text;
        await WaitForDesktopAsync(CancellationToken.None).ConfigureAwait(true);
        return Emergency.Show(text, "Restart");
    }

    private static async Task WaitForDesktopAsync(CancellationToken ct)
    {
        var guard = new FocusGuard(TimeProvider.System);
        var foreground = new WindowsForegroundWindow();
        while (guard.Defer(foreground.Read(ct)?.Fullscreen == true))
            await Task.Delay(TimeSpan.FromMilliseconds(250), ct).ConfigureAwait(true);
    }

    internal async Task<int> RunAsync(SingleInstance instance)
    {
        var ct = lifetime.Token;
        instance.Listen(SynchronizationContext.Current!, () => open = true);
        try
        {
            await app.StartAsync(ct).ConfigureAwait(true);
            var completion = app.WaitForCompletionAsync(ct);
            var stopping = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            var monitor = Task.Run(() => new Watchdog(TimeProvider.System).MonitorAsync(
                app.HeartbeatAsync, async () =>
                {
                    stopping.TrySetResult();
                    await app.EmergencyStopAsync().ConfigureAwait(false);
                }, () => { }, ct), ct);
            using var commands = CancellationTokenSource.CreateLinkedTokenSource(ct);
            var loop = RunCommandsAsync(commands.Token);
            var first = await Task.WhenAny(loop, monitor, completion).ConfigureAwait(true);
            if (stopping.Task.IsCompleted) await monitor.ConfigureAwait(true);
            await commands.CancelAsync().ConfigureAwait(true);
            if (first != loop)
            {
                try { await loop.WaitAsync(TimeSpan.FromSeconds(2)).ConfigureAwait(true); }
                catch (OperationCanceledException) when (commands.IsCancellationRequested) { }
                catch (TimeoutException) { /* Emergency handling must survive a stalled UI operation. */ }
            }
            if (monitor.IsCompletedSuccessfully)
            {
                tray.Apply(new TrayView { ActiveProblems = 1, Severity = ProblemSeverity.Critical, Mode = ModeEnum.Paused, AvailableCommands = [] });
                return await FailureAsync(new BootstrapException("core.unresponsive")).ConfigureAwait(true) ? Restart : 1;
            }
            await first.ConfigureAwait(true);
            if (first == completion && !ct.IsCancellationRequested) throw new BootstrapException("core.faulted");
            return 0;
        }
        catch (OperationCanceledException) when (ct.IsCancellationRequested) { return 0; }
        finally { await lifetime.CancelAsync().ConfigureAwait(true); }
    }

    private async Task RunCommandsAsync(CancellationToken ct)
    {
        while (!ct.IsCancellationRequested)
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
            timeout.CancelAfter(TimeSpan.FromSeconds(12));
            try
            {
                await UpdateAsync(timeout.Token).ConfigureAwait(true);
            }
            catch (Exception ex) when (ex is BootstrapException or CoreException or TimeoutException or OperationCanceledException or IOException)
            {
                ct.ThrowIfCancellationRequested();
                var message = Emergency.Describe(ex is OperationCanceledException or TimeoutException ? new BootstrapException("rpc.timeout") : ex);
                report = $"{message.Code}\n{message.Text}";
                tray.Apply(new TrayView { ActiveProblems = 1, Severity = ProblemSeverity.Error, Mode = ModeEnum.Paused, AvailableCommands = [] });
            }
            await Task.Delay(TimeSpan.FromMilliseconds(350), ct).ConfigureAwait(true);
        }
    }

    private async Task UpdateAsync(CancellationToken ct)
    {
        if (webviewFailed != webviewReported)
        {
            await notifications.ReportAsync(HostProblem.WebviewUnavailable, webviewFailed, ct).ConfigureAwait(true);
            webviewReported = webviewFailed;
        }
        var view = await notifications.PollAsync(!focus.Waiting, ct).ConfigureAwait(true);
        tray.SetLanguage(view.Language);
        var status = view.Tray;
        historyFailed = !await history.RecordAsync(status, view.History, ct).ConfigureAwait(true);
        if (!Enum.TryParse<ModeEnum>(status.Mode, true, out var mode)) mode = ModeEnum.Paused;
        var model = new TrayView
        {
            Mode = mode,
            ActiveProblems = status.Count,
            Severity = Enum.TryParse<ProblemSeverity>(status.Severity.ToString(), out var severity) ? severity : null,
            AvailableCommands = mode == ModeEnum.Live ? ["app.pause", "pipeline.testEvent"] :
                mode == ModeEnum.Paused ? ["app.resume"] : ["app.pause"],
        };
        tray.SetContext(string.Join(", ", status.Games), status.LatestEventName ?? string.Empty);
        tray.Apply(model);
        report = $"FilterLight {Application.ProductVersion}\n{NotifyIconTray.StatusText(model)}\n{bindFailure}";
        if (historyFailed) report += "\n" + new Messages.MessageCatalog().Render("host.history_unavailable", Messages.Severity.Warning,
        new System.Collections.Generic.Dictionary<string, System.Text.Json.JsonElement>()).Text;
        if (focus.Defer(view.GameFullscreen)) return;
        if (retryFailed && bindFailure == HostProblem.UiSetupUnavailable && view.Critical.Count == 0)
        {
            retryFailed = false;
            var failure = Emergency.Describe(new BootstrapException("ui.setup_unavailable"));
            if (Emergency.Show($"{failure.Code}\n{failure.Text}", "Retry setup")) open = true;
            else lifetime.Cancel();
            return;
        }
        if (view.Critical.Count != 0)
        {
            var text = string.Join("\n\n", view.Critical.Select(e => $"{e.Message.Code}\n{e.Message.Text}"));
            report += "\n" + text;
            if (bindFailure == HostProblem.UiSetupUnavailable)
            {
                retryFailed = false;
                if (Emergency.Show(text, "Retry setup")) open = true;
                else lifetime.Cancel();
            }
            else if (window?.TryShowModal("FilterLight", text) != true)
                MessageBox.Show(text, "FilterLight", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return;
        }
        if (open || browser)
        {
            var external = browser;
            open = browser = false;
            try { await OpenAsync(external, ct).ConfigureAwait(true); }
            catch (BootstrapException ex) when (ex.Code == "host.capability_missing" && app.NeedsSetup)
            {
                await ReportBindFailureAsync(ct).ConfigureAwait(true);
            }
            return;
        }
        if (toggle)
        {
            toggle = false;
            await app.SetPausedAsync(mode != ModeEnum.Paused, ct).ConfigureAwait(true);
        }
        if (test)
        {
            test = false;
            if (mode != ModeEnum.Live) return;
            var options = await app.DropsAsync(ct).ConfigureAwait(true);
            if (options.Length == 0) { open = true; return; }
            if (Emergency.ConfirmDrop(options) is { } choice)
            {
                lifetime.Token.ThrowIfCancellationRequested();
                using var send = CancellationTokenSource.CreateLinkedTokenSource(lifetime.Token);
                send.CancelAfter(TimeSpan.FromSeconds(10));
                var traces = await app.TestDropAsync(choice, send.Token).ConfigureAwait(true);
                MessageBox.Show(traces.GetArrayLength() > 0 ? "Test submitted. Review the results in Runs." : "No pipelines matched this event.",
                    "FilterLight — Test Drop", MessageBoxButtons.OK, MessageBoxIcon.Information);
            }
        }
    }

    private async Task ReportBindFailureAsync(CancellationToken ct)
    {
        retryFailed = bindFailure == HostProblem.UiSetupUnavailable;
        bindFailure = app.NeedsSetup ? HostProblem.UiSetupUnavailable : HostProblem.UiBindFailed;
        await notifications.ReportAsync(bindFailure.Value, true, ct).ConfigureAwait(true);
    }

    private async Task OpenAsync(bool external, CancellationToken ct)
    {
        if (window is null)
        {
            if (await app.StartDashboardAsync(ct).ConfigureAwait(true) is not null)
            {
                await ReportBindFailureAsync(ct).ConfigureAwait(true);
                return;
            }
            var dashboard = app.Interface!;
            window = new DashboardWindowHost(dashboard.Origin, Path.Combine(profile, "WebView2"),
                dashboard.IssueLaunchAsync, _ => webviewFailed = true);
        }
        if (external) await window.OpenInBrowserAsync(ct).ConfigureAwait(true);
        else
        {
            webviewFailed = false;
            await window.OpenAsync(ct).ConfigureAwait(true);
        }
        if (bindFailure is { } problem)
        {
            await notifications.ReportAsync(problem, false, ct).ConfigureAwait(true);
            bindFailure = null;
        }
    }

    public void Dispose()
    {
        lifetime.Dispose();
        window?.Dispose();
        tray.Dispose();
    }
}
