using System;
using System.Collections.Generic;
using System.Text.Json;
using System.Windows.Forms;
using FilterLight.Host.Bootstrap;
using FilterLight.Host.Messages;
using FilterLight.Interop;

namespace FilterLight.Host.Lifecycle;

internal static class Emergency
{
    internal static RenderedMessage Describe(Exception ex)
    {
        var parameters = new Dictionary<string, JsonElement>();
        if (ex is CoreException { ActualAbiVersion: uint actual })
        {
            parameters["expectedAbiVersion"] = JsonSerializer.SerializeToElement(CoreClient.Abi);
            parameters["actualAbiVersion"] = JsonSerializer.SerializeToElement(actual);
        }
        var code = ex switch
        {
            CoreException core => core.Code,
            BootstrapException bootstrap => bootstrap.Code,
            _ => "core.startup_failed",
        };
        return new MessageCatalog().Render(code, Severity.Critical, parameters);
    }

    internal static bool Show(string text, string action)
    {
        var retry = new TaskDialogButton(action);
        var exit = new TaskDialogButton("Exit");
        var page = new TaskDialogPage
        {
            Caption = "FilterLight",
            Heading = "FilterLight needs attention",
            Text = text,
            Icon = TaskDialogIcon.Error,
            Buttons = { retry, exit },
            DefaultButton = exit,
            AllowCancel = true,
        };
        return TaskDialog.ShowDialog(page) == retry;
    }

    internal static Drop? ConfirmDrop(Drop[] options)
    {
        using var dialog = new Form
        {
            Text = "FilterLight — Test Drop",
            Width = 470,
            Height = 216,
            StartPosition = FormStartPosition.CenterScreen,
            FormBorderStyle = FormBorderStyle.FixedDialog,
            MaximizeBox = false,
            MinimizeBox = false,
            AutoScaleMode = AutoScaleMode.Dpi,
        };
        var label = new Label
        {
            Left = 18,
            Top = 18,
            Width = 410,
            Height = 45,
            Text = "Choose a saved drop event. Matching pipelines may send real actions to your configured targets."
        };
        var events = new ComboBox { Left = 18, Top = 68, Width = 410, DropDownStyle = ComboBoxStyle.DropDownList, DataSource = options };
        var send = new Button { Left = 182, Top = 120, Width = 126, Height = 32, Text = "Send Test Drop", DialogResult = DialogResult.OK };
        var cancel = new Button { Left = 318, Top = 120, Width = 110, Height = 32, Text = "Cancel", DialogResult = DialogResult.Cancel };
        dialog.Controls.AddRange([label, events, send, cancel]);
        dialog.CancelButton = cancel;
        dialog.AcceptButton = cancel;
        return dialog.ShowDialog() == DialogResult.OK ? events.SelectedItem as Drop : null;
    }
}
