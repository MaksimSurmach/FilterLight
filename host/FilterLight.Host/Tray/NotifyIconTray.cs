using System;
using System.Drawing;
using System.Diagnostics;
using System.Net.Http;
using System.Text.Json;
using System.Threading;
using System.Globalization;
using System.Linq;
using System.Windows.Forms;
using FilterLight.Contracts.Generated;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Messages;
using FilterLight.Interop;

namespace FilterLight.Host.Tray;

/// <summary>Owns the notification-area icon and menu on the WinForms thread.</summary>
internal sealed class NotifyIconTray : ITray, IDisposable
{
    private readonly NotifyIcon icon;
    private readonly Icon starting = Load("Starting");
    private readonly Icon ready = Load("Ready");
    private readonly Icon degraded = Load("Degraded");
    private readonly Icon failed = Load("Failed");

    internal static Icon Load(string name)
    {
        using var resource = typeof(NotifyIconTray).Assembly.GetManifestResourceStream($"FilterLight.Tray.{name}.ico")
            ?? throw new InvalidOperationException("Missing tray resource.");
        using var loaded = new Icon(resource);
        return (Icon)loaded.Clone();
    }
    private readonly ContextMenuStrip menu;
    internal ContextMenuStrip Menu => menu;
    private readonly ToolStripMenuItem pollIssue = IssueItem();
    private readonly ToolStripMenuItem historyIssue = IssueItem();
    private readonly ToolStripMenuItem open;
    private readonly ToolStripMenuItem browser;
    private readonly ToolStripMenuItem toggle;
    private readonly ToolStripMenuItem test;
    private readonly ToolStripMenuItem updates;
    private readonly CancellationTokenSource lifetime = new();
    private readonly HttpClient github = new(new HttpClientHandler { AllowAutoRedirect = false, UseCookies = false })
    {
        Timeout = TimeSpan.FromSeconds(12),
        MaxResponseContentBufferSize = 1024 * 1024,
    };
    private string status = "FilterLight";
    private string games = string.Empty;
    private string latestEvent = string.Empty;
    private Messages.AppLanguage language = new("en", new Messages.MessageCatalog());
    private bool disposed;

    internal void SetLanguage(Messages.AppLanguage next)
    {
        if (language.Code == next.Code) return;
        language = next;
        foreach (ToolStripItem item in menu.Items)
        {
            if (item.Tag is string source) item.Text = language.Text(source);
        }
    }

    internal event Action? OpenRequested;
    internal event Action? BrowserRequested;
    internal event Action? TogglePauseRequested;
    internal event Action? TestDropRequested;
    internal event Action? ExitRequested;

    internal NotifyIconTray()
    {
        open = Item("Open", () => OpenRequested?.Invoke());
        browser = Item("Open in browser", () => BrowserRequested?.Invoke());
        toggle = Item("Pause", () => TogglePauseRequested?.Invoke());
        test = Item("Test Drop", () => TestDropRequested?.Invoke());
        updates = Item("Check for updates", CheckUpdates);
        var executableFolder = System.IO.Path.GetDirectoryName(Platform.HostExecutable.PathName)!;
        updates.Available = !System.IO.File.Exists(System.IO.Path.Combine(executableFolder, "AppxManifest.xml"));
        var exit = Item("Exit", () => ExitRequested?.Invoke());
        var separator = new ToolStripSeparator();
        menu = new ContextMenuStrip();
        menu.Items.AddRange([pollIssue, historyIssue, open, browser, toggle, test, separator, updates, SignIn.Menu(updates.Available, source => language.Text(source)), exit]);
        toggle.Enabled = false;
        test.Enabled = false;
        icon = new NotifyIcon
        {
            Icon = starting,
            Text = "FilterLight",
            ContextMenuStrip = menu,
            Visible = true,
        };
        icon.MouseDoubleClick += OpenOnDoubleClick;
    }

    private async void CheckUpdates()
    {
        if (disposed || !updates.Enabled) return;
        updates.Enabled = false;
        try
        {
            var tag = await ReleaseCheck.FindAsync(github, ReleaseCheck.Installed, lifetime.Token).ConfigureAwait(true);
            if (disposed) return;
            if (tag is null)
            {
                MessageBox.Show($"No newer Windows build found for {ReleaseCheck.Installed}.", "FilterLight");
                return;
            }
            if (MessageBox.Show($"FilterLight {tag} is available. Open GitHub Releases in your browser?",
                "FilterLight", MessageBoxButtons.YesNo, MessageBoxIcon.Information) == DialogResult.Yes)
            {
                using var browserProcess = Process.Start(new ProcessStartInfo(ReleaseCheck.Releases + "/tag/" + tag)
                {
                    UseShellExecute = true,
                });
            }
        }
        catch (Exception ex) when (ex is HttpRequestException or JsonException or OperationCanceledException
            or System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            if (!disposed) MessageBox.Show(ReleaseCheck.Unavailable, "FilterLight", MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }
        finally { if (!disposed) updates.Enabled = true; }
    }

    /// <summary>Keep the tray and Exit accessible even if the loopback dashboard is unavailable.</summary>
    internal void SetDashboardAvailable(bool available)
    {
        open.Enabled = available;
        browser.Enabled = available;
    }

    // Keep details accessible on demand, even during fullscreen play.
    // Repeated polls update the same menu entries without raising dialogs.
    private static ToolStripMenuItem IssueItem()
    {
        var item = new ToolStripMenuItem { Available = false };
        item.Click += (_, _) =>
        {
            if (item.Tag is RenderedMessage issue)
                MessageBox.Show(issue.Text, item.Text, MessageBoxButtons.OK,
                    issue.Severity == Severity.Warning ? MessageBoxIcon.Warning : MessageBoxIcon.Error);
        };
        return item;
    }

    private void SetIssue(ToolStripMenuItem item, RenderedMessage? issue)
    {
        if (Equals(item.Tag, issue)) return;
        item.Tag = issue;
        item.Available = issue != null;
        if (issue == null) return;
        item.Text = $"{language.Text(issue.Severity.ToString())} · {issue.Code}…";
        item.ToolTipText = issue.Text;
    }

    internal static RenderedMessage DescribeFailure(IMessageCatalog catalog, Exception error)
    {
        string code = error switch
        {
            TimeoutException or OperationCanceledException => "rpc.timeout",
            BootstrapException bootstrap => bootstrap.Code,
            CoreException core => core.Code,
            _ => "rpc.internal",
        };
        return catalog.Render(code, Severity.Error, new System.Collections.Generic.Dictionary<string, JsonElement>());
    }

    internal void ReportFailure(Exception error)
    {
        SetIssue(pollIssue, DescribeFailure(language.Messages, error));
        Apply(new TrayView
        {
            ActiveProblems = historyIssue.Available ? 2 : 1,
            Severity = ProblemSeverity.Error,
            Mode = ModeEnum.Paused,
            AvailableCommands = [],
        });
    }

    internal static RenderedMessage? IncludeHistory(TrayView view, IMessageCatalog catalog, bool failed)
    {
        if (!failed) return null;
        view.ActiveProblems++;
        view.Severity ??= ProblemSeverity.Warning;
        return catalog.Render("host.history_unavailable", Severity.Warning, new System.Collections.Generic.Dictionary<string, JsonElement>());
    }

    internal void ApplyStatus(TrayView view, bool historyFailed)
    {
        SetIssue(pollIssue, null);
        SetIssue(historyIssue, IncludeHistory(view, language.Messages, historyFailed));
        Apply(view);
    }

    public void Apply(TrayView view)
    {
        ArgumentNullException.ThrowIfNull(view);
        bool paused = view.Mode == ModeEnum.Paused;
        toggle.Text = language.Text(paused ? "Resume" : "Pause");
        toggle.Enabled = Allowed(view, paused ? "app.resume" : "app.pause");
        test.Enabled = view.Mode == ModeEnum.Live && Allowed(view, "pipeline.testEvent");
        status = StatusText(view, language);
        UpdateTooltip();
        icon.Icon = view.Severity switch
        {
            ProblemSeverity.Warning => degraded,
            ProblemSeverity.Error or ProblemSeverity.Critical => failed,
            _ => ready,
        };
    }

    internal void ShowBalloon(string title, string text, ToolTipIcon kind) =>
        icon.ShowBalloonTip(5000, title, text, kind);

    internal void SetContext(string games, string latestEvent)
    {
        this.games = games;
        this.latestEvent = latestEvent;
        UpdateTooltip();
    }

    private void UpdateTooltip() => icon.Text = Tooltip(status, games, latestEvent);

    internal static string Tooltip(string status, string games, string latestEvent)
    {
        const int maxTooltipLength = 127;
        string text = string.Join(" · ", new[] { status, games, latestEvent }
            .Select(part => string.Concat(part.Where(character => !char.IsControl(character))).Trim())
            .Where(part => part.Length != 0));
        if (text.Length <= maxTooltipLength) return text;

        int end = maxTooltipLength - 1;
        if (char.IsHighSurrogate(text[end - 1])) end--;
        return string.Concat(text.AsSpan(0, end), "…");
    }

    internal static string StatusText(TrayView view, Messages.AppLanguage? language = null)
    {
        string mode = view.Mode switch
        {
            ModeEnum.Live => "Live",
            ModeEnum.Paused => "Paused",
            ModeEnum.LogOnly => "Log only",
            ModeEnum.DryRun => "Dry run",
            ModeEnum.TestEvent => "Test event",
            _ => "Unknown",
        };
        string value = "FilterLight — " + (language?.Text(mode) ?? mode);
        if (view.ActiveProblems > 0)
        {
            string count = view.ActiveProblems.ToString(CultureInfo.InvariantCulture);
            string label = view.ActiveProblems == 1 ? "problem" : "problems";
            label = language?.Text(label) ?? label;
            value += view.Severity is { } level
                ? $" · {count} {label} · {language?.Text(level.ToString()) ?? level.ToString()}"
                : $" · {count} {label}";
        }
        return value;
    }

    private static bool Allowed(TrayView view, string method) => view.AvailableCommands.Contains(method, StringComparer.Ordinal);

    private static ToolStripMenuItem Item(string title, Action run)
    {
        var item = new ToolStripMenuItem(title) { Tag = title };
        item.Click += (_, _) => run();
        return item;
    }

    private void OpenOnDoubleClick(object? sender, MouseEventArgs e)
    {
        if (e.Button == MouseButtons.Left && open.Enabled) OpenRequested?.Invoke();
    }

    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        lifetime.Cancel();
        github.Dispose();
        lifetime.Dispose();
        icon.Visible = false;
        icon.MouseDoubleClick -= OpenOnDoubleClick;
        icon.Dispose();
        starting.Dispose();
        ready.Dispose();
        degraded.Dispose();
        failed.Dispose();
        menu.Dispose();
    }
}
