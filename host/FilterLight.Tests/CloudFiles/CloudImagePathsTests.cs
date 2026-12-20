using FilterLight.Platform.Detectors.CloudFiles;
using Xunit;

namespace FilterLight.Tests.CloudFiles;

public sealed class CloudImagePathsTests
{
    private static readonly (string, string)[] Mappings = [("C:", @"\Device\HarddiskVolume3"), ("D:", @"\Device\HarddiskVolume30")];

    [Theory]
    [InlineData(@"\Device\HarddiskVolume3\Fixture\Reader.exe", @"C:\Fixture\Reader.exe")]
    [InlineData(@"\device\harddiskvolume30\Fixture\Reader.exe", @"D:\Fixture\Reader.exe")]
    [InlineData(@"\Device\HarddiskVolume31\Fixture\Reader.exe", @"\Device\HarddiskVolume31\Fixture\Reader.exe")]
    [InlineData(@"\Device\HarddiskVolume3", @"\Device\HarddiskVolume3")]
    [InlineData("UNKNOWN", "UNKNOWN")]
    public void NormalizesAnExactVolumeAndPreservesUnresolvedEvidence(string image, string expected) =>
        Assert.Equal(expected, CloudImagePaths.Project(image, Mappings));

    [Fact]
    public void AnAmbiguousDeviceMappingDoesNotGuessAnExecutablePath()
    {
        const string image = @"\Device\HarddiskVolume3\Fixture\Reader.exe";
        Assert.Equal(image, CloudImagePaths.Project(image, [Mappings[0], ("Z:", Mappings[0].Item2)]));
    }
}
