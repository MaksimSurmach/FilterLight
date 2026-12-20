using System.Threading;
using System.Threading.Tasks;

namespace FilterLight.Host.Windows;

internal interface IWindowHost
{
    Task OpenAsync(CancellationToken ct);
    Task OpenInBrowserAsync(CancellationToken ct);
    bool TryShowModal(string title, string text);
}
