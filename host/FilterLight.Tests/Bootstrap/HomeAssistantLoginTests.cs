using System;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Web;
using FilterLight.Host.Bootstrap;
using FilterLight.Platform.Storage;
using FilterLight.Tests.Storage;
using Xunit;

namespace FilterLight.Tests.Bootstrap;

public sealed class HomeAssistantLoginTests
{
    [Theory]
    [InlineData("file:///local")]
    [InlineData("https://user:password@home.local")]
    [InlineData("http://home.local?auth=1")]
    [InlineData("https://home.local/#token")]
    [InlineData("https://home.local\\other")]
    public void UnsafeAddressCannotOpenBrowser(string url) => Assert.False(HomeAssistantLogin.ValidAddress(url));

    [Fact]
    public async Task ForeignStateDoesNotCompleteSignInAndDenialWritesNothing()
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsSecretStore(root.Path);
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        limit.CancelAfter(TimeSpan.FromSeconds(10));
        var ct = limit.Token;
        var browser = new TaskCompletionSource<Uri>(TaskCreationOptions.RunContinuationsAsynchronously);
        var login = new HomeAssistantLogin(store, uri => browser.TrySetResult(uri));
        var pending = login.LoginAsync("https://home.example.invalid/proxy", ct);
        var uri = await browser.Task.WaitAsync(ct);
        Assert.Equal("/proxy/auth/authorize", uri.AbsolutePath);
        var query = HttpUtility.ParseQueryString(uri.Query);
        var target = new Uri(query["redirect_uri"]!);
        Assert.True(target.IsLoopback);
        using var client = new HttpClient(new HttpClientHandler { UseProxy = false });
        try
        {
            using var invalid = await client.GetAsync(new Uri(target, "?code=wrong&state=foreign"), ct);
            Assert.False(invalid.IsSuccessStatusCode);
        }
        catch (HttpRequestException) { /* Untrusted callbacks are closed without an HTTP response. */ }
        Assert.False(pending.IsCompleted);
        using var denied = await client.GetAsync(new Uri(target, "?error=access_denied&state=" + query["state"]), ct);
        denied.EnsureSuccessStatusCode();
        var page = await denied.Content.ReadAsStringAsync(ct);
        Assert.Contains("Sign-in cancelled", page);
        Assert.DoesNotContain(query["state"]!, page);
        Assert.DoesNotContain("access_denied", page);
        Assert.True(denied.Headers.CacheControl?.NoStore);
        Assert.Equal("no-referrer", Assert.Single(denied.Headers.GetValues("Referrer-Policy")));
        Assert.Equal("cancelled", JsonSerializer.SerializeToElement(await pending).GetProperty("error"u8).GetString());
        Assert.Empty(Directory.GetFiles(root.Path));
    }

    [Theory]
    [InlineData(400, false)]
    [InlineData(401, false)]
    [InlineData(403, false)]
    [InlineData(302, true)]
    [InlineData(429, true)]
    [InlineData(503, true)]
    [InlineData(200, true)]
    public async Task TemporaryFailuresCanRecoverWhileRevocationRequiresNewLogin(int status, bool retry)
    {
        using var root = new StorageTestDirectory();
        using var store = new WindowsSecretStore(root.Path);
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        limit.CancelAfter(TimeSpan.FromSeconds(10));
        var ct = limit.Token;
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        var address = $"http://{listener.LocalEndpoint}";
        string hash = Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(address)));
        var grant = new { Server = address, Client = "http://127.0.0.1:1234/", Refresh = "test-only" };
        var id = await store.SetAsync(SecretId.Parse("targets/ha-oauth/" + hash), JsonSerializer.SerializeToUtf8Bytes(grant), ct);
        using var lease = await store.GetAsync(id, ct);
        var login = new HomeAssistantLogin(store);
        async Task<HomeAssistantLogin.AccessResult> Read(int code, string content)
        {
            var pending = login.AccessAsync(id.Value, lease, ct);
            using var peer = await listener.AcceptTcpClientAsync(ct);
            using var stream = peer.GetStream();
            using var reader = new StreamReader(stream, Encoding.ASCII);
            Assert.Equal("POST /auth/token HTTP/1.1", await reader.ReadLineAsync(ct));
            while (await reader.ReadLineAsync(ct) is { Length: > 0 }) { }
            var headers = $"HTTP/1.1 {code} Test\r\nLocation: /wrong\r\nContent-Length: {content.Length}\r\nConnection: close\r\n\r\n";
            await stream.WriteAsync(Encoding.ASCII.GetBytes(headers + content), ct);
            return await pending;
        }
        var result = await Read(status, status == 200 ? new string('x', 33000) : "{}");
        Assert.Null(result.Value);
        Assert.Equal(retry, result.Unavailable);
        if (!retry) return;
        var recovered = await Read(200, """{"access_token":"restored","expires_in":900}""");
        Assert.False(recovered.Unavailable);
        Assert.Equal("restored"u8.ToArray(), recovered.Value);
        Assert.False(listener.Pending());
    }
}
