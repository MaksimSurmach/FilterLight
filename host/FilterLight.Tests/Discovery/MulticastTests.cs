using System;
using System.Collections.Generic;
using System.Net;
using System.Text;
using System.Text.Json;
using System.Threading.Tasks;
using FilterLight.Platform.Discovery;
using Xunit;

namespace FilterLight.Tests.Discovery;

public sealed class MulticastTests
{
    private static Link Local => new(4, Guid.Empty, Guid.Empty, IPAddress.Parse("192.168.3.8"u8), 24);
    private const string Uuid = "0123456789abcdef0123456789abcdef";

    private static byte[] Reply(string service, byte subnet = 3)
    {
        var bytes = new List<byte>(WindowsDnsSd.Question(service, 123));
        bytes[2] = 0x84;
        bytes[7] = 1;
        bytes[11] = 3;
        void Record(byte[] name, byte type, byte[] payload)
        {
            bytes.AddRange(name);
            bytes.AddRange([0, type, 0, 1, 0, 0, 0, 10, 0, (byte)payload.Length]);
            bytes.AddRange(payload);
        }

        byte[] instance = [4, .. "Desk"u8, 0xc0, 12];
        byte[] host = [3, .. "hub"u8, 5, .. "local"u8, 0];
        Record([0xc0, 12], 12, instance);
        Record(instance, 33, [0, 0, 0, 0, 31, 187, .. host]);
        Record(host, 1, [192, 168, subnet, 9]);
        var uuid = Encoding.ASCII.GetBytes("uuid=" + Uuid);
        var url = "internal_url=https://example.invalid/path"u8;
        Record(instance, 16, [(byte)uuid.Length, .. uuid, (byte)url.Length, .. url]);
        return bytes.ToArray();
    }

    [Fact]
    public async Task CorrelatesCompressedRecordsAndOnlyUsesTheSchemeFromTxt()
    {
        const string service = WindowsDnsSd.Service;
        var discovery = new HomeAssistantDiscovery(() => [Local],
            (_, _, _) => Task.FromResult(WindowsDnsSd.Extract(Reply(service), Local, service, 123)),
            (_, _) => true);
        var scan = await discovery.ScanAsync(TestContext.Current.CancellationToken);
        var json = JsonSerializer.SerializeToElement(scan);
        Assert.Equal("ok", json.GetProperty("status"u8).GetString());
        var server = json.GetProperty("servers"u8)[0];
        Assert.Equal("Desk", server.GetProperty("name"u8).GetString());
        Assert.Equal(Uuid, server.GetProperty("uuid"u8).GetString());
        Assert.Equal("https://192.168.3.9:8123", server.GetProperty("url"u8).GetString());
        Assert.Equal(server.GetProperty("url"u8).GetString(), json.GetProperty("urls"u8)[0].GetString());
    }

    [Theory]
    [InlineData(WindowsDnsSd.HueService)]
    [InlineData(WindowsDnsSd.WledService)]
    public void LightingIgnoresHomeAssistantMetadata(string service)
    {
        var record = Assert.Single(WindowsDnsSd.Extract(Reply(service), Local, service, 123));
        Assert.False(record.Https);
        Assert.Null(record.Uuid);
    }

    [Fact]
    public void RejectsWrongNetworkQueryServiceAndMalformedResponses()
    {
        const string service = WindowsDnsSd.Service;
        Assert.Empty(WindowsDnsSd.Extract(Reply(service, 4), Local, service, 123));
        Assert.Empty(WindowsDnsSd.Extract(Reply(service), Local, service, 124));
        Assert.Empty(WindowsDnsSd.Extract(Reply(WindowsDnsSd.HueService), Local, service, 123));
        Assert.Empty(WindowsDnsSd.Extract(Reply(service)[..20], Local, service, 123));
        var oversized = Reply(service);
        oversized[7] = 65;
        Assert.Empty(WindowsDnsSd.Extract(oversized, Local, service, 123));
    }

    [Fact]
    public async Task DistinguishesMissingNetworkEmptyScanAndProfileFailure()
    {
        var token = TestContext.Current.CancellationToken;
        static HomeAssistantDiscovery Scanner(Func<Link[]> links) =>
            new(links, (_, _, _) => Task.FromResult<Announcement[]>([]), (_, _) => true);
        Assert.Equal("empty", (await Scanner(() => [Local]).ScanAsync(token)).Status);
        Assert.Equal("noNetwork", (await Scanner(() => []).ScanAsync(token)).Status);
        Assert.Equal("unavailable", (await Scanner(() => throw new UnauthorizedAccessException()).ScanAsync(token)).Status);
    }
}
