using FilterLight.Contracts.Generated;

namespace FilterLight.Host.Tray;

internal interface ITray
{
    void Apply(TrayView view);
}
