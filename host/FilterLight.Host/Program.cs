using System;

namespace FilterLight.Host;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args) => args switch
    {
        ["--probe", var path] => Probe.Reader.Open(path),
        [] => 0,
        _ => 2
    };
}
