using System;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;
using FilterLight.Host.Bootstrap;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

namespace FilterLight.Host.Windows;

internal sealed class WebViewDashboard(Form window, WebView2 browser) : IEmbeddedDashboard
{
    private bool failed;

    public bool IsClosed => failed || window.IsDisposed;

    internal static async Task<IEmbeddedDashboard> CreateAsync(DashboardAddress address, string userDataDirectory, CancellationToken ct)
    {
        Form? window = null;
        try
        {
            ct.ThrowIfCancellationRequested();
            GameSettings.CreateDirectory(userDataDirectory);
            var options = new CoreWebView2EnvironmentOptions { ReleaseChannels = CoreWebView2ReleaseChannels.Stable };
            var environment = await CoreWebView2Environment.CreateAsync(userDataFolder: userDataDirectory, options: options)
                .WaitAsync(ct).ConfigureAwait(true);

            window = new Form
            {
                Text = "FilterLight",
                ClientSize = new Size(1080, 750),
                MinimumSize = new Size(420, 400),
                StartPosition = FormStartPosition.CenterScreen,
                AutoScaleMode = AutoScaleMode.Dpi,
            };
            var browser = new WebView2 { Dock = DockStyle.Fill };
            window.Controls.Add(browser);
            // Give the SDK native handles on this STA before initialization,
            // while keeping the window hidden until the page has loaded.
            _ = window.Handle;
            _ = browser.Handle;
            await browser.EnsureCoreWebView2Async(environment).WaitAsync(ct).ConfigureAwait(true);
            var dashboard = new WebViewDashboard(window, browser);
            dashboard.Configure(address);
            window = null;
            return dashboard;
        }
        catch (Exception ex) when (ex is WebView2RuntimeNotFoundException or COMException or InvalidOperationException or
            IOException or UnauthorizedAccessException or NotSupportedException or BadImageFormatException or
            DllNotFoundException or EntryPointNotFoundException)
        {
            // The profile path and vendor exception are intentionally omitted.
            throw new EmbeddedDashboardUnavailableException();
        }
        finally { window?.Dispose(); }
    }

    private void Configure(DashboardAddress address)
    {
        var core = browser.CoreWebView2;
        var settings = core.Settings;
        settings.AreHostObjectsAllowed = false;
        settings.IsWebMessageEnabled = false;
        settings.AreDevToolsEnabled = false;
        settings.AreDefaultContextMenusEnabled = false;
        settings.AreBrowserAcceleratorKeysEnabled = false;
        settings.IsPasswordAutosaveEnabled = false;
        settings.IsGeneralAutofillEnabled = false;
        settings.IsStatusBarEnabled = false;
        core.NavigationStarting += (_, navigation) => navigation.Cancel = !address.IsLocal(navigation.Uri);
        core.FrameNavigationStarting += (_, navigation) => navigation.Cancel = true;
        core.NewWindowRequested += (_, request) => request.Handled = true;
        core.LaunchingExternalUriScheme += (_, request) => request.Cancel = true;
        core.DownloadStarting += (_, download) => { download.Cancel = true; download.Handled = true; };
        core.PermissionRequested += (_, permission) => permission.State = CoreWebView2PermissionState.Deny;
        core.ProcessFailed += (_, _) => failed = true;
    }

    public async Task NavigateAsync(Uri ticket, CancellationToken ct)
    {
        var core = browser.CoreWebView2;
        var finished = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        ulong? navigationId = null;
        void Started(object? _, CoreWebView2NavigationStartingEventArgs e)
        {
            if (e.Uri.Equals(ticket.AbsoluteUri, StringComparison.Ordinal)) navigationId = e.NavigationId;
        }
        void Completed(object? _, CoreWebView2NavigationCompletedEventArgs e)
        {
            if (e.NavigationId == navigationId) finished.TrySetResult(e.IsSuccess && e.HttpStatusCode == 200);
        }
        void Failed(object? _, CoreWebView2ProcessFailedEventArgs e) => finished.TrySetResult(false);

        core.NavigationStarting += Started;
        core.NavigationCompleted += Completed;
        core.ProcessFailed += Failed;
        try
        {
            ct.ThrowIfCancellationRequested();
            core.Navigate(ticket.AbsoluteUri);
            if (!await finished.Task.WaitAsync(ct).ConfigureAwait(true))
                throw new EmbeddedDashboardUnavailableException();
        }
        catch (Exception ex) when (ex is COMException or InvalidOperationException or ArgumentException)
        {
            throw new EmbeddedDashboardUnavailableException();
        }
        finally
        {
            core.NavigationStarting -= Started;
            core.NavigationCompleted -= Completed;
            core.ProcessFailed -= Failed;
        }
    }

    public void Activate()
    {
        if (window.WindowState == FormWindowState.Minimized) window.WindowState = FormWindowState.Normal;
        if (!window.Visible) window.Show();
        window.Activate();
    }

    public bool TryShowModal(string title, string text)
    {
        if (!window.Visible || window.WindowState == FormWindowState.Minimized) return false;
        MessageBox.Show(window, text, title, MessageBoxButtons.OK, MessageBoxIcon.Error);
        return true;
    }

    public void Dispose() => window.Dispose();
}
