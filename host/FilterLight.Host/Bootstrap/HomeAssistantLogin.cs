using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using System.Web;
using FilterLight.Platform.Storage;

namespace FilterLight.Host.Bootstrap;

// Only the browser sees the sign-in form. The dashboard receives a versioned reference.
internal sealed class HomeAssistantLogin(ISecretStore secrets, Action<Uri>? open = null, TimeProvider? clock = null)
{
    internal const string Prefix = "secret://targets/ha-oauth/";
    private readonly TimeProvider time = clock ?? TimeProvider.System;
    private readonly Dictionary<string, (byte[] Token, DateTimeOffset Expires)> cache = new(StringComparer.Ordinal);

    private sealed record Grant(string Server, string Client, string Refresh);
    private sealed record Tokens(string Access, int Lifetime, string? Refresh);

    private static string Key(string address) =>
        "targets/ha-oauth/" + Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(address)));

    internal static bool ValidAddress(string address) =>
        address.Length is > 0 and <= 2048 &&
        (address.StartsWith("https://", StringComparison.Ordinal) || address.StartsWith("http://", StringComparison.Ordinal)) &&
        !address.Any(c => char.IsControl(c) || char.IsWhiteSpace(c) || c is '@' or '\\' or '?' or '#' or '"') &&
        Uri.TryCreate(address, UriKind.Absolute, out var uri) && uri.Port > 0 &&
        uri.Host.Length > 0 && uri.UserInfo.Length == 0 && uri.IsWellFormedOriginalString();

    private static string RandomValue() => System.Buffers.Text.Base64Url.EncodeToString(RandomNumberGenerator.GetBytes(32));

    internal async Task<object> LoginAsync(string address, CancellationToken ct)
    {
        if (!ValidAddress(address)) return new { error = "unsupported" };
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromMinutes(2));
        try
        {
            var token = timeout.Token;
            using var listener = new TcpListener(IPAddress.Loopback, 0) { ExclusiveAddressUse = true };
            listener.Start(4);
            var client = FormattableString.Invariant($"http://127.0.0.1:{((IPEndPoint)listener.LocalEndpoint).Port}/");
            var state = RandomValue();
            var verifier = RandomValue();
            var challenge = System.Buffers.Text.Base64Url.EncodeToString(SHA256.HashData(Encoding.ASCII.GetBytes(verifier)));
            var authorize = new Uri(address.TrimEnd('/') + "/auth/authorize?response_type=code&client_id=" +
                Uri.EscapeDataString(client) + "&redirect_uri=" + Uri.EscapeDataString(client + "callback") +
                "&state=" + state + "&code_challenge_method=S256&code_challenge=" + challenge);
            token.ThrowIfCancellationRequested();
            if (open != null) open(authorize);
            else
            {
                using var process = Process.Start(new ProcessStartInfo(authorize.AbsoluteUri) { UseShellExecute = true });
            }
            var code = await CallbackAsync(listener, new Uri(client), state, token).ConfigureAwait(false);
            listener.Stop();
            if (code == null) return new { error = "cancelled" };
            var grant = new Grant(address, client, "");
            var result = await ExchangeAsync(grant, code, verifier, token).ConfigureAwait(false);
            if (result?.Refresh is not { Length: > 0 } refresh) return new { error = "failed" };
            var bytes = JsonSerializer.SerializeToUtf8Bytes(grant with { Refresh = refresh });
            try
            {
                var reference = await secrets.SetAsync(SecretId.Parse(Key(address)), bytes, token).ConfigureAwait(false);
                Remember(reference.Value, result);
                return new { reference = reference.Value };
            }
            finally { CryptographicOperations.ZeroMemory(bytes); }
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested) { return new { error = "timeout" }; }
        catch (Exception e) when (e is SocketException or HttpRequestException or Win32Exception or IOException or InvalidOperationException)
        { return new { error = "unavailable" }; }
        catch (Exception e) when (e is FormatException or JsonException or ArgumentException)
        { return new { error = "failed" }; }
    }

    private static async Task<string?> CallbackAsync(TcpListener listener, Uri origin, string state, CancellationToken ct)
    {
        // A single, short-lived, loopback-only GET. Ignore stale callbacks and speculative connections.
        while (true)
        {
            using var peer = await listener.AcceptTcpClientAsync(ct).ConfigureAwait(false);
            using var attempt = CancellationTokenSource.CreateLinkedTokenSource(ct);
            attempt.CancelAfter(TimeSpan.FromSeconds(2));
            try
            {
                var stream = peer.GetStream();
                var bytes = new byte[8192];
                int used = 0;
                while (used < bytes.Length)
                {
                    int n = await stream.ReadAsync(bytes.AsMemory(used), attempt.Token).ConfigureAwait(false);
                    if (n == 0) break;
                    used += n;
                    if (bytes.AsSpan(0, used).IndexOf("\r\n\r\n"u8) >= 0) break;
                }
                var headerEnd = bytes.AsSpan(0, used).IndexOf("\r\n\r\n"u8);
                if (headerEnd < 0) continue;
                var lines = Encoding.ASCII.GetString(bytes, 0, headerEnd).Split("\r\n");
                var request = lines[0].Split(' ');
                if (request is not ["GET", _, "HTTP/1.1"] || !request[1].StartsWith("/callback?", StringComparison.Ordinal)
                    || !lines.Skip(1).Where(x => x.StartsWith("Host:", StringComparison.OrdinalIgnoreCase))
                        .Select(x => x[5..].Trim()).SequenceEqual([origin.Authority])) continue;
                var query = HttpUtility.ParseQueryString(request[1]["/callback?".Length..]);
                if (query["state"] != state) continue;
                var code = query["code"];
                if (query["error"] != null) code = null;
                else if (string.IsNullOrEmpty(code) || code.Length > 2048 || code.Contains(',')) continue;
                // The authorization has arrived even if the user closed the tab already.
                try { await FinishBrowserAsync(stream, code == null, attempt.Token).ConfigureAwait(false); }
                catch (IOException) { /* Disconnected after submitting a valid response. */ }
                catch (OperationCanceledException) when (!ct.IsCancellationRequested) { /* Reply deadline only. */ }
                return code;
            }
            catch (OperationCanceledException) when (!ct.IsCancellationRequested) { /* Abandoned preconnect. */ }
            catch (IOException) { /* Browser closed the connection before sending a complete callback. */ }
        }
    }

    private static async Task FinishBrowserAsync(NetworkStream stream, bool denied, CancellationToken ct)
    {
        // Never echo callback parameters or claim success before the token exchange.
        var nonce = RandomValue();
        var title = denied ? "Sign-in cancelled" : "Finishing sign-in in FilterLight";
        var reply = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n" +
            "Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n" +
            $"Content-Security-Policy: default-src 'none'; frame-ancestors 'none'; base-uri 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'\r\n" +
            "Connection: close\r\n\r\n" + $$"""
            <!doctype html><html lang="en"><meta charset="utf-8"><title>FilterLight</title>
            <script nonce="{{nonce}}">history.replaceState(null, "", "/callback"); window.close();</script>
            <style nonce="{{nonce}}">
            body { background:#151b18; color:#e4eee8; font:1rem/1.6 system-ui; margin:15vh auto; max-width:32rem; padding:1rem }
            h1 { font-size:1.5rem; color:#79eabd }
            </style>
            <h1>{{title}}</h1>
            <p>Press <kbd>Ctrl + W</kbd> to close this tab and return to FilterLight.</p></html>
            """;
        await stream.WriteAsync(Encoding.UTF8.GetBytes(reply), ct).ConfigureAwait(false);
    }

    private static async Task<Tokens?> ExchangeAsync(Grant grant, string? code, string? verifier, CancellationToken ct)
    {
        using var client = new HttpClient(new HttpClientHandler
        {
            AllowAutoRedirect = false,
            UseCookies = false,
            UseProxy = false,
        })
        { MaxResponseContentBufferSize = 32768, Timeout = TimeSpan.FromSeconds(8) };
        var body = new Dictionary<string, string> { ["client_id"] = grant.Client };
        if (code != null && verifier != null)
        {
            body["grant_type"] = "authorization_code";
            body["code"] = code;
            body["code_verifier"] = verifier;
        }
        else
        {
            body["grant_type"] = "refresh_token";
            body["refresh_token"] = grant.Refresh;
        }
        using var content = new FormUrlEncodedContent(body);
        using var response = await client.PostAsync(new Uri(grant.Server.TrimEnd('/') + "/auth/token"), content, ct).ConfigureAwait(false);
        if (response.StatusCode is HttpStatusCode.BadRequest or HttpStatusCode.Forbidden or HttpStatusCode.Unauthorized)
            return null;
        response.EnsureSuccessStatusCode();
        using var json = JsonDocument.Parse(await response.Content.ReadAsByteArrayAsync(ct).ConfigureAwait(false));
        var root = json.RootElement;
        if (root.ValueKind != JsonValueKind.Object || !root.TryGetProperty("access_token"u8, out var access) ||
            access.GetString() is not { Length: > 0 and <= 8192 } value ||
            !root.TryGetProperty("expires_in"u8, out var lifetime) || !lifetime.TryGetInt32(out int seconds) || seconds <= 0)
            throw new JsonException();
        return new Tokens(value, seconds, root.TryGetProperty("refresh_token"u8, out var refresh) ? refresh.GetString() : null);
    }

    internal readonly record struct AccessResult(byte[]? Value, bool Unavailable = false);

    internal async Task<AccessResult> AccessAsync(string reference, SecretLease lease, CancellationToken ct)
    {
        lock (cache)
        {
            if (cache.TryGetValue(reference, out var item) && time.GetUtcNow() < item.Expires) return new(item.Token.ToArray());
        }
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(ct);
        timeout.CancelAfter(TimeSpan.FromSeconds(3));
        try
        {
            var grant = JsonSerializer.Deserialize<Grant>(lease.AsSpan());
            if (grant == null || string.IsNullOrEmpty(grant.Server) || !ValidAddress(grant.Server) ||
                string.IsNullOrEmpty(grant.Refresh) || !reference.StartsWith("secret://" + Key(grant.Server) + "/", StringComparison.Ordinal))
                return default;
            var result = await ExchangeAsync(grant, null, null, timeout.Token).ConfigureAwait(false);
            if (result == null) return default;
            Remember(reference, result);
            return new(Encoding.UTF8.GetBytes(result.Access));
        }
        catch (OperationCanceledException) when (!ct.IsCancellationRequested) { return new(null, true); }
        catch (Exception e) when (e is HttpRequestException or JsonException or FormatException or InvalidOperationException or IOException or ArgumentException)
        { return new(null, true); }
    }

    private void Remember(string reference, Tokens tokens)
    {
        lock (cache)
        {
            Forget(reference);
            if (cache.Count >= 64) Forget(cache.Keys.First());
            cache[reference] = (Encoding.UTF8.GetBytes(tokens.Access), time.GetUtcNow().AddSeconds(Math.Min(tokens.Lifetime, 86400) - 60));
        }
    }

    internal void Forget(string reference)
    {
        lock (cache)
        {
            if (cache.Remove(reference, out var item)) CryptographicOperations.ZeroMemory(item.Token);
        }
    }
}
