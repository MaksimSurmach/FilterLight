using System;
using System.Net;
using System.Net.Http;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Tray;
using Xunit;

namespace FilterLight.Tests;

public sealed class ReleaseCheckTests
{
    [Fact]
    public void ChildProcessesUseTheRunningBundleEvenWhenRenamed()
    {
        const string app = @"C:\Downloads\FilterLight-0.2.0-preview.1-win-x64.exe";
        const string extracted = @"C:\Temp\bundle";
        Assert.Equal(app, Platform.HostExecutable.Resolve("FilterLight", app, extracted));
        Assert.Equal(@"C:\Temp\bundle\FilterLight.exe",
            Platform.HostExecutable.Resolve("testhost", @"C:\Tests\testhost.exe", extracted));
        Assert.Equal(@"C:\Temp\bundle\FilterLight.exe",
            Platform.HostExecutable.Resolve("FilterLight", @"C:\dotnet.exe", extracted));
    }

    private sealed class Feed(string content) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Assert.Equal("https://api.github.com/repos/MaksimSurmach/FilterLight/releases?per_page=30", request.RequestUri?.AbsoluteUri);
            Assert.Null(request.Headers.Authorization);
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
            {
                Content = new StringContent(content, Encoding.UTF8, "application/json"),
            });
        }
    }

    [Theory]
    [InlineData("0.2.0-preview.1", "v0.3.0-preview.10")]
    [InlineData("0.2.0", "v0.2.1")]
    [InlineData("0.2.1", null)]
    [InlineData("0.3.0-preview.10", null)]
    public async Task RespectsChannelAndOnlyOffersMatchingWindowsReleases(string installed, string? expected)
    {
        using var client = new HttpClient(new Feed("""
        [
          {"tag_name":"v9.0.0","draft":true,"prerelease":false,"assets":[{"name":"FilterLight-9.0.0-win-x64.exe"}]},
          {"tag_name":"v8.0.0","draft":false,"prerelease":false,"assets":[{"name":"FilterLight-8.0.0-linux"}]},
          {"tag_name":"v7.0.0/evil","draft":false,"prerelease":false,"assets":[{"name":"FilterLight-7.0.0/evil-win-x64.exe"}]},
          {"tag_name":"v0.3.0-preview.10","draft":false,"prerelease":true,"assets":[{"name":"FilterLight-0.3.0-preview.10-win-x64.exe"}]},
          {"tag_name":"v0.3.0-preview.2","draft":false,"prerelease":true,"assets":[{"name":"FilterLight-0.3.0-preview.2-win-x64.exe"}]},
          {"tag_name":"v0.2.1","draft":false,"prerelease":false,"assets":[{"name":"FilterLight-0.2.1-win-x64.exe"}]}
        ]
        """));
        Assert.Equal(expected, await ReleaseCheck.FindAsync(client, installed, TestContext.Current.CancellationToken));
    }

    [Fact]
    public async Task MalformedResponseDoesNotClaimCurrentVersion()
    {
        using var client = new HttpClient(new Feed("{}"));
        await Assert.ThrowsAsync<System.Text.Json.JsonException>(() =>
            ReleaseCheck.FindAsync(client, "0.2.0", TestContext.Current.CancellationToken));
        Assert.Equal("Unable to check GitHub Releases. Check your connection and try again later.", ReleaseCheck.Unavailable);
    }
}
