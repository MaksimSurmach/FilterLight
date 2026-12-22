using System;
using System.IO;
using System.Threading.Tasks;
using FilterLight.Platform.Probes;
using FilterLight.Platform.Detectors.CloudFiles;
using FilterLight.Tests.CloudFiles;
using Xunit;

namespace FilterLight.Tests.Probes;

[Collection<NativeDetectorGroup>]
public sealed class EnvironmentTests(ITestOutputHelper log)
{
    [Fact]
    public void OneDriveParentIsDetected()
    {
        var dir = Directory.CreateTempSubdirectory("FilterLight-fake-parent-");
        try
        {
            Assert.False(EnvironmentProbe.OutsideRoots(dir.FullName,
                path => path == dir.Parent!.FullName ? RootState.Foreign : RootState.Missing));
        }
        finally { dir.Delete(); }
    }

    [Fact]
    public void HelperRejectsUnownedFiles()
    {
        var dir = Directory.CreateTempSubdirectory("FilterLight-unowned-");
        try
        {
            var plain = dir.CreateSubdirectory("plain");
            var path = Path.Combine(plain.FullName, "_probe.wav");
            File.WriteAllText(path, "unowned");
            Assert.NotEqual(0, Host.Probe.Reader.Open(path));
            Assert.NotEqual(0, Host.Probe.Reader.Open(Path.Combine(plain.FullName, "other.wav")));
        }
        finally { dir.Delete(true); }
    }

    [Theory]
    [InlineData(DetectorKind.CloudFiles)]
    [InlineData(DetectorKind.Oplock)]
    public async Task IsolatedProbeUsesFilterLightExecutable(DetectorKind kind)
    {
        var folder = Directory.CreateTempSubdirectory("FilterLight-test-open-");
        var token = TestContext.Current.CancellationToken;
        try
        {
            var probe = new EnvironmentProbe();
            var facts = await probe.InspectAsync(new(folder.FullName, folder.FullName), token);
            log.WriteLine(facts.ToString());
            Assert.True(facts.SoundAccess && facts.GameAccess);
            var outcome = await probe.ProbeOpenAsync(kind, new(folder.FullName, "poe1"), token);
            log.WriteLine(outcome.ToString());
            Assert.Equal(ProbeOutcome.Detected, outcome.Outcome);
            Assert.NotEqual(Environment.ProcessId, outcome.Helper);
            Assert.NotNull(outcome.Helper);
            if (kind == DetectorKind.CloudFiles) Assert.Equal((uint?)outcome.Helper, outcome.Reader);
            else Assert.Null(outcome.Reader);
        }
        finally
        {
            if (kind == DetectorKind.CloudFiles)
            {
                var root = CloudRoot.Open(folder.FullName, "poe1");
                if (new WindowsCloudApi().Inspect(root) == RootState.Owned)
                    WindowsCloudApi.Check(NativeCloud.CfUnregisterSyncRoot(root.DirectoryPath));
            }
            folder.Delete(true);
        }
    }
}
