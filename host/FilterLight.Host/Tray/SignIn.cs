using System;
using System.Diagnostics;
using System.IO;
using System.Security;
using System.Windows.Forms;
using Microsoft.Win32;

namespace FilterLight.Host.Tray;

internal enum Registration { Missing, Current, Moved, Conflict }

internal sealed class SignIn(string executable, Func<string?> read, Action<string?> write)
{
    internal static string Failure => new Messages.MessageCatalog().Render("host.startup_setting_unavailable", Messages.Severity.Warning,
        new System.Collections.Generic.Dictionary<string, System.Text.Json.JsonElement>()).Text;
    private const string Key = @"Software\Microsoft\Windows\CurrentVersion\Run";
    private const string Name = "FilterLight";
    private string Command => $"\"{executable}\" --tray";

    internal Registration Inspect()
    {
        var entry = read();
        if (entry is null) return Registration.Missing;
        if (string.Equals(Command, entry, StringComparison.OrdinalIgnoreCase)) return Registration.Current;
        if (entry.StartsWith('"') && entry.EndsWith("\" --tray", StringComparison.Ordinal) && entry.Length > 9 &&
            !entry[1..^8].Contains('"') && Path.IsPathFullyQualified(entry[1..^8])) return Registration.Moved;
        return Registration.Conflict;
    }

    internal bool Change(Registration expected, bool enable)
    {
        if (expected == Registration.Conflict || Inspect() != expected || enable && Command.Length > 260) return false;
        write(enable ? Command : null);
        return Inspect() == (enable ? Registration.Current : Registration.Missing);
    }

    internal static ToolStripMenuItem Menu(bool portable, Func<string, string> translate)
    {
        var menu = new ToolStripMenuItem("Start with Windows") { Tag = "Start with Windows" };
        var registration = new SignIn(Platform.HostExecutable.PathName, () =>
        {
            using var key = Registry.CurrentUser.OpenSubKey(Key);
            return key?.GetValue(Name, null, RegistryValueOptions.DoNotExpandEnvironmentNames)?.ToString();
        }, value =>
        {
            using var key = Registry.CurrentUser.CreateSubKey(Key);
            if (value is null) key.DeleteValue(Name, false);
            else key.SetValue(Name, value, RegistryValueKind.String);
        });
        static void Attempt(Action edit)
        {
            try { edit(); }
            catch (Exception ex) when (ex is UnauthorizedAccessException or IOException or SecurityException or
                System.ComponentModel.Win32Exception or InvalidOperationException or ArgumentException)
            {
                MessageBox.Show(Failure, "FilterLight", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            }
        }
        var toggle = new ToolStripMenuItem("Register this EXE to start in the tray");
        Registration state = Registration.Conflict;
        if (portable)
        {
            menu.DropDownItems.Add(toggle);
            menu.DropDownOpening += (_, _) =>
            {
                toggle.Enabled = false;
                Attempt(() =>
                {
                    state = registration.Inspect();
                    toggle.Text = translate(state switch
                    {
                        Registration.Current => "Remove this EXE from startup",
                        Registration.Moved => "Replace the old startup path with this EXE",
                        Registration.Missing => "Register this EXE to start in the tray",
                        _ => "Another app owns this startup entry",
                    });
                    toggle.Enabled = state != Registration.Conflict;
                });
            };
            toggle.Click += (_, _) => Attempt(() =>
            {
                if (!registration.Change(state, state != Registration.Current)) throw new InvalidOperationException();
            });
        }
        else toggle.Dispose();
        const string startupLabel = "Check or change Startup apps in Windows";
        var settingsItem = menu.DropDownItems.Add(startupLabel, null, (_, _) => Attempt(() =>
        {
            using var settings = Process.Start(new ProcessStartInfo("ms-settings:startupapps") { UseShellExecute = true });
        }));
        menu.DropDownOpening += (_, _) => settingsItem.Text = translate(startupLabel);
        return menu;
    }
}
