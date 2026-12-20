using System;
using System.Windows.Forms;
using FilterLight.Platform.SystemEvents;

namespace FilterLight.Host.SystemEvents;

/// <summary>Owns a hidden power-notification window on the interactive host thread.</summary>
/// <remarks>Create and dispose on the thread that runs the WinForms message pump.</remarks>
public sealed class WindowsSystemEvents : IDisposable
{
    private readonly PowerWindow window = new();

    public WindowsSystemEvents()
    {
        window.CreateHandle(new CreateParams { Caption = "FilterLight system events" });
        Watch = new SystemEventWatch(window);
    }

    public SystemEventWatch Watch { get; }

    public void Dispose() => window.DestroyHandle();

    internal static PowerTransition? DecodePowerMessage(int message, nint parameter) =>
        (message, (int)parameter) switch
        {
            (0x218, 0x4) => PowerTransition.Suspend,
            // The automatic broadcast arrives for both unattended and user-initiated wake.
            (0x218, 0x12) => PowerTransition.Resume,
            _ => null,
        };

    private sealed class PowerWindow : NativeWindow, IPowerSignals
    {
        private event Action<PowerTransition>? Changed;

        public IDisposable Subscribe(Action<PowerTransition> handler)
        {
            Changed += handler;
            return new Subscription(this, handler);
        }

        protected override void WndProc(ref Message message)
        {
            if (DecodePowerMessage(message.Msg, message.WParam) is { } transition)
            {
                Changed?.Invoke(transition);
                message.Result = 1;
            }
            else
            {
                base.WndProc(ref message);
            }
        }

        private sealed class Subscription(PowerWindow owner, Action<PowerTransition> handler) : IDisposable
        {
            public void Dispose() => owner.Changed -= handler;
        }
    }
}
