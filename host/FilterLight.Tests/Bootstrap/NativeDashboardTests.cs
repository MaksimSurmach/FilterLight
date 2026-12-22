using System;
using System.Collections.Concurrent;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.Http.Json;
using System.Net.Sockets;
using System.Net.WebSockets;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Contracts;
using FilterLight.Host.Bootstrap;
using FilterLight.Interop;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Discovery;
using FilterLight.Platform.Probes;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;
using Xunit;

namespace FilterLight.Tests.Bootstrap;

public sealed class NativeDashboardTests
{
    private const int MaxMessageBytes = 64 * 1024;
    private const int FixtureRevision = 3;
    private static readonly string[] ExpectedPlugins = ["home-assistant", "mqtt", "obs", "webhook", "wled"];
    private const string FixturePage = "<!doctype html><title>FilterLight native dashboard fixture</title>";

    [Theory]
    [InlineData(false, "ui.setup_unavailable")]
    [InlineData(true, "ui.bind_failed")]
    public async Task MissingDashboardIsIsolatedFromAutomation(bool setupComplete, string code)
    {
        var ct = TestContext.Current.CancellationToken;
        using var profile = new TestProfile();
        var store = new TestConfig(new ConcurrentQueue<string>()) { Primary = Configuration(profile, setupComplete) };
        var sources = new WindowsGameSources(new EnvironmentProbe(), new AudioImporter(), profile.Root);
        CoreClient? client = null;
        await using var application = new HostApplication(
            callback => client = new CoreClient(callback), store, new TestSecrets(),
            sources, profile.Root, _ => new NoProcesses());
        await application.StartAsync(ct);
        Assert.Equal(code, await application.StartDashboardAsync(ct, Path.Combine(profile.Root, "absent")));
        Assert.Null(application.Interface);
        using var rpc = new HostRpc(client!);
        var snapshot = await rpc.CallAsync("status.snapshot", [], ct);
        Assert.Equal(FixtureRevision, snapshot.GetProperty("configRevision"u8).GetInt32());
        await application.StopAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(CoreStatus.Ok, client!.FinalHealth);
    }

    [Fact]
    public async Task DashboardAuthenticatesAndInspectsCommittedTemplateThroughNativeHost()
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        timeout.CancelAfter(TimeSpan.FromSeconds(20));
        var ct = timeout.Token;
        using var profile = new TestProfile();
        await File.WriteAllTextAsync(Path.Combine(profile.Root, "index.html"), FixturePage, ct);

        var store = new TestConfig(new ConcurrentQueue<string>()) { Primary = Configuration(profile) };
        var sources = new WindowsGameSources(new EnvironmentProbe(), new AudioImporter(), profile.Root);
        CoreClient? client = null;
        await using var application = new HostApplication(
            callback => client = new CoreClient(callback), store, new TestSecrets(),
            sources, profile.Root, _ => new NoProcesses(),
            findGames: _ => Task.FromResult(new GameDiscoveryFacts([
                new GameFacts("poe1", [profile.Root], profile.MyGames, true,
                    [new FilterFact("Loot.filter", false)], new System.Collections.Generic.Dictionary<string, string>
                    { ["itemFilter"] = "Loot.filter" })])));
        await application.StartAsync(ct);

        Assert.NotNull(client);
        Assert.Equal(CoreStatus.Ok, client.Status);
        using var rpc = new HostRpc(client);
        Assert.Null(await application.StartDashboardAsync(ct, profile.Root));
        var dashboard = Assert.IsType<Dashboard>(application.Interface);
        using var socket = new ClientWebSocket();
        await AuthenticateAsync(dashboard, socket, ct);

        var validator = new ContractValidation();
        var hello = await CallAsync(socket, 1, "core.hello", new { }, ct);
        AssertValid(validator, "rpc/hello", hello);
        Assert.Contains(hello.GetProperty("capabilities"u8).EnumerateArray(), method => method.ValueEquals("filters.inspect"u8));

        var native = await rpc.CallAsync("status.snapshot", [], ct);
        var view = await CallAsync(socket, 2, "status.subscribe", new { }, ct);
        AssertValid(validator, "domain/app-view", view);
        Assert.Equal(FixtureRevision, view.GetProperty("configRevision"u8).GetInt32());
        Assert.Equal(native.GetProperty("configRevision"u8).GetInt32(), view.GetProperty("configRevision"u8).GetInt32());

        var configuration = await CallAsync(socket, 3, "config.get", new { }, ct);
        AssertValid(validator, "config/config-document", configuration);
        Assert.Equal(FixtureRevision, configuration.GetProperty("revision"u8).GetInt32());
        Assert.Equal("fixture-dashboard", configuration.GetProperty("commitId"u8).GetString());
        Assert.Empty(configuration.GetProperty("targets"u8).EnumerateArray());

        var plugins = await CallAsync(socket, 4, "plugins.list", new { }, ct);
        Assert.Equal(ExpectedPlugins, plugins.EnumerateArray()
            .Select(plugin => plugin.GetProperty("id"u8).GetString())
            .Order(StringComparer.Ordinal));
        foreach (var manifest in plugins.EnumerateArray())
            AssertValid(validator, "plugins/plugin-manifest", manifest);

        var receipt = await CallAsync(socket, 5, "filters.inspect", new { game = "poe1", path = "template", kind = "item", query = "Divine" }, ct);
        AssertValid(validator, "rpc/operation", receipt);
        var inspection = await WaitForOperationAsync(socket, receipt.GetProperty("operationId"u8).GetString()!, ct);
        Assert.Contains(inspection.GetProperty("blocks"u8).EnumerateArray(), block =>
            block.GetProperty("kind"u8).ValueEquals("Show"u8) &&
            block.GetProperty("bindable"u8).GetBoolean() &&
            block.GetProperty("line"u8).GetInt32() > 0);
        AssertValid(validator, "rpc/filter-inspection", inspection);
        var suggestion = Assert.Single(inspection.GetProperty("suggestions"u8).EnumerateArray());
        Assert.Equal("Divine Orb", suggestion.GetProperty("value"u8).GetString());
        Assert.True(suggestion.TryGetProperty("specificBlockId"u8, out _));
        var detailed = await CallAsync(socket, 7, "filters.inspect", new
        {
            game = "poe1",
            path = "template",
            kind = "item",
            query = "Divine Orb",
            coverage = true,
            coverageOffset = 0,
            includeAppearance = true,
        }, ct);
        var page = await WaitForOperationAsync(socket, detailed.GetProperty("operationId"u8).GetString()!, ct);
        AssertValid(validator, "rpc/filter-inspection", page);
        Assert.Equal(64, page.GetProperty("sourceSha256"u8).GetString()!.Length);
        var branch = Assert.Single(page.GetProperty("coverage"u8).EnumerateArray());
        var member = Assert.Single(branch.GetProperty("members"u8).EnumerateArray());
        Assert.Equal("Divine Orb", member.GetProperty("name"u8).GetString());
        Assert.Equal(suggestion.GetProperty("specificBlockId"u8).GetString(), member.GetProperty("blockId"u8).GetString());

        var scan = await CallAsync(socket, 6, "games.discover", new { }, ct);
        var discovery = await WaitForOperationAsync(socket, scan.GetProperty("operationId"u8).GetString()!, ct);
        AssertValid(validator, "rpc/game-discovery", discovery);
        var game = Assert.Single(discovery.GetProperty("games"u8).EnumerateArray());
        Assert.Equal(Path.Combine(profile.MyGames, "Loot.filter"), game.GetProperty("filterPath"u8).GetString());
        Assert.Empty(inspection.GetProperty("importLines"u8).EnumerateArray());
        Assert.False(File.Exists(Path.Combine(profile.MyGames, "fixture.filter")));

        var change = await CallAsync(socket, 8, "config.patch", new
        {
            revision = FixtureRevision,
            patch = new[] { new { op = "add", path = "/app", value = new { language = "zh-TW" } } },
        }, ct);
        await WaitForOperationAsync(socket, change.GetProperty("operationId"u8).GetString()!, ct);
        var saved = await CallAsync(socket, 9, "config.get", new { }, ct);
        Assert.Equal("zh-TW", saved.GetProperty("app"u8).GetProperty("language"u8).GetString());
        var notification = await rpc.CallAsync("notifications.poll", new() { ["allowModal"] = false }, ct);
        Assert.Equal("zh-TW", notification.GetProperty("language"u8).GetString());

        await socket.CloseAsync(WebSocketCloseStatus.NormalClosure, null, ct);
        await application.StopAsync(TimeSpan.FromSeconds(5));
        Assert.Equal(CoreStatus.Ok, client.FinalHealth);
    }

    [Theory]
    [InlineData("poe1", true)]
    [InlineData("poe2", true)]
    [InlineData("poe1", false)]
    [InlineData("poe2", false)]
    public async Task OriginalWavSurvivesDashboardGeneration(string game, bool absolute)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        timeout.CancelAfter(TimeSpan.FromSeconds(30));
        var ct = timeout.Token;
        var root = Directory.CreateTempSubdirectory("FilterLight-Wave-");
        try
        {
            var folder = root.CreateSubdirectory("My Games").FullName;
            var audio = Directory.CreateDirectory(Path.Combine(folder, "Custom audio")).FullName;
            var wave = Path.Combine(audio, "Alert.wav");
            var bytes = await File.ReadAllBytesAsync(Path.Combine(AppContext.BaseDirectory, "default-whistle.wav"), ct);
            bytes[^2] ^= 0x37; // Distinguish the original from a fallback to the bundled sound.
            await File.WriteAllBytesAsync(wave, bytes, ct);
            string reference = absolute ? wave : "Custom audio/Alert.wav";
            var original = $"Show\r\n    Class \"Currency\"\r\n    CustomAlertSound \"{reference}\" 37 # keep\r\n";
            var path = Path.Combine(folder, "Original.filter");
            await File.WriteAllTextAsync(path, original, ct);
            await File.WriteAllTextAsync(Path.Combine(root.FullName, "index.html"), FixturePage, ct);
            using var store = WindowsConfigStore.ForProfile(root.FullName);
            await using var application = new HostApplication(callback => new CoreClient(callback), store, new TestSecrets(),
                new WindowsGameSources(new EnvironmentProbe(), new AudioImporter(), root.FullName), root.FullName, _ => new NoProcesses());
            await application.StartAsync(ct);
            Assert.Null(await application.StartDashboardAsync(ct, root.FullName));
            using var socket = new ClientWebSocket();
            await AuthenticateAsync(Assert.IsType<Dashboard>(application.Interface), socket, ct);
            int id = 0;
            async Task<JsonElement> Run(string method, object args)
            {
                var receipt = await CallAsync(socket, ++id, method, args, ct);
                return await WaitForOperationAsync(socket, receipt.GetProperty("operationId"u8).GetString()!, ct);
            }

            var config = await CallAsync(socket, ++id, "config.get", new { }, ct);
            object PerGame(object value) => new System.Collections.Generic.Dictionary<string, object> { [game] = value };
            var saved = await Run("config.patch", new
            {
                revision = config.GetProperty("revision"u8).GetInt64(),
                patch = new object[]
                {
                    new { op = "add", path = "/games", value = PerGame(new { enabled = true, installPath = Path.Combine(root.FullName, "install"), myGamesPath = folder }) },
                    new { op = "add", path = "/sources", value = PerGame(new { filterSound = new { mode = "off" }, clientLog = new { enabled = false }, checkGameSettings = false }) },
                    new { op = "add", path = "/filters", value = PerGame(new { source = new { kind = "local", path }, generatedName = "Test.filter", bindings = Array.Empty<object>() }) }
                }
            });
            var options = await Run("sounds.folders", new { game });
            Assert.Equal(Path.Combine(root.FullName, game), options.GetProperty("folders"u8)[0].GetProperty("path"u8).GetString());
            var invalid = await Run("sounds.folders", new { game, path = Path.Combine(root.FullName, "install", "sounds") });
            Assert.Equal("unavailable", invalid.GetProperty("folders"u8)[0].GetProperty("status"u8).GetString());
            Assert.False(Directory.Exists(Path.Combine(root.FullName, "install", "sounds")));
            var inspected = await Run("filters.inspect", new { game, path });
            var blockId = inspected.GetProperty("blocks"u8)[0].GetProperty("blockId"u8).GetString();
            await Run("config.patch", new
            {
                revision = saved.GetProperty("revision"u8).GetInt64(),
                patch = new[] { new { op = "replace", path = $"/filters/{game}/bindings", value = new[] { new { blockId, eventName = "currency" } } } }
            });
            if (absolute)
            {
                // A local preview reads only an explicitly selected sibling, while generation
                // remains bound to the committed source until a separate config change.
                var strict = Path.Combine(folder, "Very Strict.filter");
                await File.WriteAllTextAsync(strict, "Hide\n    BaseType == \"Chaos Orb\"\n    SetBorderColor 255 0 0\n", ct);
                var preview = await Run("filters.inspect", new { game, path = strict, coverage = true, includeAppearance = true });
                Assert.Equal("-/-/#FF0000FF", preview.GetProperty("coverage"u8)[0].GetProperty("appearance"u8).GetString());
                Assert.Equal("hidden", preview.GetProperty("coverage"u8)[0].GetProperty("reason"u8).GetString());
            }
            await Run("filters.generate", new { game });
            string copy = Path.Combine(folder, "Test.filter");
            string generated = await File.ReadAllTextAsync(copy, ct);
            var owned = generated.Split('"')[3];
            Assert.True(GameSettings.Contains(root.FullName, owned));
            Assert.False(GameSettings.Contains(folder, owned));
            Assert.Equal(original.Replace(reference, owned, StringComparison.Ordinal), generated);
            Assert.Equal(bytes, await File.ReadAllBytesAsync(owned, ct));
            Assert.Equal(bytes, await File.ReadAllBytesAsync(wave, ct));
            Assert.Equal(original, await File.ReadAllTextAsync(path, ct));

            File.Delete(wave);
            var retry = await CallAsync(socket, ++id, "filters.generate", new { game }, ct);
            var completed = await WaitForCompletionAsync(socket, retry.GetProperty("operationId"u8).GetString()!, ct);
            Assert.Equal("sound.invalid_audio", completed.GetProperty("error"u8).GetProperty("data"u8).GetProperty("code"u8).GetString());
            Assert.DoesNotContain("Alert.wav", completed.ToString(), StringComparison.Ordinal);
            Assert.Equal(generated, await File.ReadAllTextAsync(copy, ct));
            Assert.Equal(bytes, await File.ReadAllBytesAsync(owned, ct));
            await socket.CloseAsync(WebSocketCloseStatus.NormalClosure, null, ct);
            await application.StopAsync(TimeSpan.FromSeconds(5));
        }
        finally { root.Delete(recursive: true); }
    }

    private static async Task AuthenticateAsync(Dashboard dashboard, ClientWebSocket socket, CancellationToken ct)
    {
        var originAddress = dashboard.Origin;
        var origin = originAddress.GetLeftPart(UriPartial.Authority);
        Assert.Equal("127.0.0.1", originAddress.Host);

        using var handler = new SocketsHttpHandler { UseProxy = false, UseCookies = false, AllowAutoRedirect = false };
        using var web = new HttpClient(handler, disposeHandler: false);
        using var page = await web.GetAsync(originAddress, ct);
        Assert.Equal(HttpStatusCode.OK, page.StatusCode);
        Assert.Equal(FixturePage, await page.Content.ReadAsStringAsync(ct));

        var launch = await dashboard.IssueLaunchAsync(ct);
        var launchCode = ReadLaunchCode(launch, origin);
        var sessionToken = await ExchangeAsync(web, originAddress, origin, launchCode, ct);
        socket.Options.SetRequestHeader("Origin", origin);
        using var upgrade = new HttpMessageInvoker(handler, disposeHandler: false);
        var websocket = new UriBuilder(originAddress) { Scheme = "ws", Path = "/ws" }.Uri;
        await socket.ConnectAsync(websocket, upgrade, ct);
        await SendAsync(socket, new { type = "authenticate", sessionToken }, ct);
        var acknowledgment = await ReceiveAsync(socket, ct);
        Assert.True(acknowledgment.GetProperty("type"u8).ValueEquals("authenticated"u8));
    }

    [Theory]
    [InlineData("miboxer_scene", "scene.desk_strip_flash", false)]
    [InlineData("miboxer_flash", "light.desk_strip", true)]
    [InlineData("miboxer_flash", "light.desk_strip", false)]
    public async Task MiBoxerThroughNativeDashboard(string action, string entityId, bool supportsFlash)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(TestContext.Current.CancellationToken);
        timeout.CancelAfter(TimeSpan.FromSeconds(20));
        var ct = timeout.Token;
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        using var profile = new TestProfile();
        await File.WriteAllTextAsync(Path.Combine(profile.Root, "index.html"), FixturePage, ct);
        var target = new
        {
            id = "ha",
            name = "Simulated MiBoxer",
            plugin = "home-assistant",
            healthIntervalSec = 0,
            config = new { url = $"http://{listener.LocalEndpoint}" },
            secrets = new { token = "secret://targets/ha/synthetic" }
        };
        using var store = WindowsConfigStore.ForProfile(profile.Root);
        using var secretDirectory = new FilterLight.Tests.Storage.StorageTestDirectory();
        using var vault = new WindowsSecretStore(secretDirectory.Path);
        var browser = new TaskCompletionSource<Uri>(TaskCreationOptions.RunContinuationsAsynchronously);
        var sources = new WindowsGameSources(new EnvironmentProbe(), new AudioImporter(), profile.Root);
        await using var application = new HostApplication(
            callback => new CoreClient(callback), store, supportsFlash ? vault : new TestSecrets("fixture"u8.ToArray()),
            sources, profile.Root, _ => new NoProcesses(),
            findHomeAssistant: _ => Task.FromResult(new[] { target.config.url }), authorize: uri => browser.TrySetResult(uri));
        var requests = new ConcurrentQueue<(string Route, string Body)>();
        var server = ServeHomeAssistantAsync(listener, supportsFlash, requests, ct);
        try
        {
            await application.StartAsync(ct);
            Assert.Null(await application.StartDashboardAsync(ct, profile.Root));
            using var socket = new ClientWebSocket();
            await AuthenticateAsync(Assert.IsType<Dashboard>(application.Interface), socket, ct);
            int id = 0;
            Task<JsonElement> Call(string method, object parameters) =>
                CallAsync(socket, ++id, method, parameters, ct);

            async Task<JsonElement> Complete(string method, object parameters)
            {
                var receipt = await Call(method, parameters);
                return await WaitForOperationAsync(socket, receipt.GetProperty("operationId"u8).GetString()!, ct);
            }

            var scan = await Complete("discovery.scan", new { });
            Assert.Equal(target.config.url, Assert.Single(scan.GetProperty("urls"u8).EnumerateArray()).GetString());
            Assert.Empty(requests);
            if (supportsFlash)
            {
                var signIn = Complete("ha.login", new { target.config.url });
                var prompt = await browser.Task.WaitAsync(ct);
                Assert.Equal("/auth/authorize", prompt.AbsolutePath);
                Assert.Equal(listener.LocalEndpoint.ToString(), prompt.Authority);
                var auth = System.Web.HttpUtility.ParseQueryString(prompt.Query);
                Assert.Equal("S256", auth["code_challenge_method"]);
                Assert.NotNull(auth["state"]);
                using var callback = new HttpClient(new HttpClientHandler { UseProxy = false });
                var location = new Uri(auth["redirect_uri"] + "?code=fixture-code&state=" + auth["state"]);
                Assert.True(location.IsLoopback);
                using var confirmation = await callback.GetAsync(location, ct);
                confirmation.EnsureSuccessStatusCode();
                var page = await confirmation.Content.ReadAsStringAsync(ct);
                Assert.Contains("history.replaceState", page);
                Assert.Contains("window.close()", page);
                Assert.Contains("Ctrl + W", page);
                Assert.DoesNotContain("fixture-code", page);
                Assert.DoesNotContain(auth["state"]!, page);
                var policy = Assert.Single(confirmation.Headers.GetValues("Content-Security-Policy"));
                var nonce = policy.Split("script-src 'nonce-", StringSplitOptions.None)[1].Split('\'')[0];
                Assert.NotEmpty(nonce);
                Assert.Contains($"<script nonce=\"{nonce}\">", page);
                var signedIn = await signIn;
                var reference = signedIn.GetProperty("reference"u8).GetString()!;
                Assert.StartsWith("secret://targets/ha-oauth/", reference, StringComparison.Ordinal);
                Assert.Single(signedIn.EnumerateObject());
                target = target with { secrets = new { token = reference } };
            }
            var first = await Call("config.get", new { });
            Assert.Empty(first.GetProperty("targets"u8).EnumerateArray());
            var commit = await Complete("config.patch", new
            {
                revision = first.GetProperty("revision"u8).GetInt64(),
                patch = new[] { new { op = "replace", path = "/targets", value = new[] { target } } }
            });
            var revision = commit.GetProperty("revision"u8).GetInt64();
            var result = await Complete("plugins.discover", new { targetId = target.id, revision });
            AssertValid(new ContractValidation(), "rpc/light-inventory", result);
            var entities = result.GetProperty("entities"u8).EnumerateArray().ToArray();
            Assert.Equal(2, entities.Length);
            var desk = Assert.Single(entities, row => row.GetProperty("entityId"u8).ValueEquals("light.desk_strip"u8));
            Assert.True(desk.GetProperty("color"u8).GetBoolean());
            Assert.True(desk.GetProperty("restore"u8).GetBoolean());
            Assert.Equal(supportsFlash, desk.GetProperty("flash"u8).GetBoolean());
            Assert.Contains(entities, row => row.GetProperty("entityId"u8).ValueEquals("scene.desk_strip_flash"u8));
            Assert.Collection(requests,
                read => Assert.Equal(("GET /api/services HTTP/1.1", ""), read),
                read => Assert.Equal(("GET /api/states HTTP/1.1", ""), read));
            requests.Clear();

            var trace = await Call("plugins.testAction", new { targetId = target.id, revision, action, @params = new { entityId }, confirmed = true });
            var runId = trace.GetProperty("summary"u8).GetProperty("runId"u8).GetString();
            var intent = Assert.Single(trace.GetProperty("intents"u8).EnumerateArray());
            while (intent.GetProperty("state"u8).GetString() is "Queued" or "Running")
            {
                await Task.Delay(50, ct);
                trace = await Call("runs.get", new { runId });
                intent = Assert.Single(trace.GetProperty("intents"u8).EnumerateArray());
            }
            bool scene = action == "miboxer_scene";
            bool accepted = scene || supportsFlash;
            Assert.Equal(accepted ? "Done" : "Failed", intent.GetProperty("state"u8).GetString());
            Assert.Equal(accepted ? "Accepted" : "NotSent", intent.GetProperty("result"u8).GetProperty("delivery"u8).GetString());
            if (!scene)
            {
                Assert.True(requests.TryDequeue(out var read));
                Assert.Equal(("GET /api/states/light.desk_strip HTTP/1.1", ""), read);
            }
            if (accepted)
            {
                var post = Assert.Single(requests);
                Assert.Equal(scene ? "POST /api/services/scene/turn_on HTTP/1.1" : "POST /api/services/light/turn_on HTTP/1.1", post.Route);
                var expected = scene ? JsonSerializer.SerializeToElement(new { entity_id = entityId })
                    : JsonSerializer.SerializeToElement(new { entity_id = entityId, flash = "short" });
                Assert.True(JsonElement.DeepEquals(expected, JsonSerializer.Deserialize<JsonElement>(post.Body)));
            }
            else
            {
                Assert.Empty(requests);
                var outcome = intent.GetProperty("result"u8).GetProperty("outcome"u8);
                Assert.Equal("ha.flash_unsupported", outcome.GetProperty("fault"u8).GetProperty("code"u8).GetString());
            }
            await socket.CloseAsync(WebSocketCloseStatus.NormalClosure, null, ct);
            await application.StopAsync(TimeSpan.FromSeconds(5));
        }
        finally
        {
            await timeout.CancelAsync();
            try { await server; }
            catch (OperationCanceledException) when (ct.IsCancellationRequested) { }
        }
    }

    private static async Task ServeHomeAssistantAsync(TcpListener listener, bool supportsFlash,
        ConcurrentQueue<(string Route, string Body)> requests, CancellationToken ct)
    {
        while (true)
        {
            using var connection = await listener.AcceptTcpClientAsync(ct);
            using var stream = connection.GetStream();
            using var input = new StreamReader(stream, Encoding.ASCII);
            var route = await input.ReadLineAsync(ct);
            Assert.NotNull(route);
            int length = 0;
            bool authorized = false;
            while (await input.ReadLineAsync(ct) is { Length: > 0 } header)
            {
                if (header.StartsWith("Content-Length:", StringComparison.OrdinalIgnoreCase))
                    length = int.Parse(header.AsSpan("Content-Length:".Length), System.Globalization.CultureInfo.InvariantCulture);
                if (header.StartsWith("Authorization:", StringComparison.OrdinalIgnoreCase))
                    authorized = header["Authorization:".Length..].Trim() == "Bearer fixture";
            }
            if (route == "GET /api/websocket HTTP/1.1")
            {
                await stream.WriteAsync("HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"u8.ToArray(), ct);
                continue;
            }
            Assert.InRange(length, 0, 4096);
            char[] body = new char[length];
            if (length > 0) Assert.Equal(length, await input.ReadBlockAsync(body, ct));
            if (route == "POST /auth/token HTTP/1.1")
            {
                Assert.False(authorized);
                var form = System.Web.HttpUtility.ParseQueryString(new string(body));
                string tokens;
                if (form["grant_type"] == "authorization_code")
                {
                    Assert.Equal("fixture-code", form["code"]);
                    Assert.Equal(43, form["code_verifier"]?.Length);
                    tokens = """{"access_token":"expiring","expires_in":1,"refresh_token":"fake-refresh"}""";
                }
                else
                {
                    Assert.Equal("refresh_token", form["grant_type"]);
                    Assert.Equal("fake-refresh", form["refresh_token"]);
                    tokens = """{"access_token":"fixture","expires_in":1800}""";
                }
                await stream.WriteAsync(Encoding.ASCII.GetBytes($"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {tokens.Length}\r\n\r\n{tokens}"), ct);
                continue;
            }
            Assert.True(authorized);
            if (route != "GET /api/ HTTP/1.1") requests.Enqueue((route, new string(body)));
            string json = route switch
            {
                "GET /api/ HTTP/1.1" => "{\"message\":\"API running.\"}",
                "GET /api/services HTTP/1.1" => """
                    [{"domain":"light","services":{"turn_on":{},"turn_off":{}}},{"domain":"scene","services":{"turn_on":{}}}]
                    """,
                "GET /api/states HTTP/1.1" => $$$"""
                    [{"entity_id":"light.desk_strip","state":"off","attributes":{"friendly_name":"MiBoxer Desk","supported_color_modes":["rgb"],"supported_features":{{{(supportsFlash ? 8 : 0)}}}}},
                     {"entity_id":"scene.desk_strip_flash","state":"unknown","attributes":{}},
                     {"entity_id":"sensor.private","state":"excluded"}]
                    """,
                "GET /api/states/light.desk_strip HTTP/1.1" => JsonSerializer.Serialize(new
                {
                    entity_id = "light.desk_strip",
                    state = "on",
                    attributes = new { supported_features = supportsFlash ? 8 : 0 }
                }),
                _ => "[]"
            };
            var reply = $"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {json.Length}\r\n\r\n{json}";
            await stream.WriteAsync(Encoding.ASCII.GetBytes(reply), ct);
        }
    }

    private static byte[] Configuration(TestProfile profile, bool setupComplete = false) => JsonSerializer.SerializeToUtf8Bytes(new
    {
        ui = new { wizardCompleted = setupComplete },
        schemaVersion = 1,
        revision = FixtureRevision,
        commitId = "fixture-dashboard",
        app = new { executionMode = "logOnly" },
        games = new { poe1 = new { enabled = true, installPath = profile.Install, myGamesPath = profile.MyGames } },
        sources = new
        {
            poe1 = new { filterSound = new { mode = "off" }, clientLog = new { enabled = false }, checkGameSettings = false },
        },
        filters = new
        {
            poe1 = new { source = new { kind = "template" }, generatedName = "fixture.filter", bindings = Array.Empty<object>() },
        },
        targets = Array.Empty<object>(),
        pipelines = Array.Empty<object>(),
    });

    private static string ReadLaunchCode(Uri address, string origin)
    {
        const string prefix = "#launch=";
        Assert.Equal(origin, address.GetLeftPart(UriPartial.Authority));
        Assert.Equal("/", address.AbsolutePath);
        Assert.True(address.Query.Length == 0, "Launch credentials must never be in the query.");
        Assert.True(address.Fragment.StartsWith(prefix, StringComparison.Ordinal) && address.Fragment.Length > prefix.Length,
            "The native launch URL must contain a launch code in its fragment.");
        return address.Fragment[prefix.Length..];
    }

    private static async Task<string> ExchangeAsync(HttpClient client, Uri address, string origin, string launchCode, CancellationToken ct)
    {
        using var request = new HttpRequestMessage(HttpMethod.Post, new Uri(address, "/api/session"))
        {
            Content = JsonContent.Create(new { launchCode }),
        };
        request.Headers.Add("Origin", origin);
        using var response = await client.SendAsync(request, ct);
        Assert.Equal(HttpStatusCode.OK, response.StatusCode);
        Assert.True(response.Headers.CacheControl?.NoStore == true);
        Assert.False(response.Headers.Contains("Set-Cookie"));
        var session = await response.Content.ReadFromJsonAsync<JsonElement>(cancellationToken: ct);
        var token = session.GetProperty("sessionToken"u8).GetString();
        Assert.False(string.IsNullOrEmpty(token));
        return token!;
    }

    private static void AssertValid(ContractValidation validator, string schema, JsonElement value) =>
        Assert.True(validator.Validate($"https://filterlight.local/schemas/{schema}.schema.json", value).IsValid,
            $"Invalid {schema} response from the loopback server.");

    private static ValueTask SendAsync(ClientWebSocket socket, object value, CancellationToken ct) =>
        socket.SendAsync(JsonSerializer.SerializeToUtf8Bytes(value).AsMemory(), WebSocketMessageType.Text, true, ct);

    private static async Task<JsonElement> ReceiveAsync(ClientWebSocket socket, CancellationToken ct)
    {
        var buffer = new byte[MaxMessageBytes];
        int length = 0;
        while (true)
        {
            var frame = await socket.ReceiveAsync(buffer.AsMemory(length), ct);
            Assert.Equal(WebSocketMessageType.Text, frame.MessageType);
            length += frame.Count;
            if (frame.EndOfMessage)
            {
                using var document = JsonDocument.Parse(buffer.AsMemory(0, length));
                return document.RootElement.Clone();
            }
            Assert.True(length < buffer.Length, "The loopback frame exceeded the message limit.");
        }
    }

    private static async Task<JsonElement> CallAsync(ClientWebSocket socket, int id, string method, object parameters, CancellationToken ct)
    {
        await SendAsync(socket, new { jsonrpc = "2.0", id, method, @params = parameters }, ct);
        while (true)
        {
            var message = await ReceiveAsync(socket, ct);
            if (!message.TryGetProperty("id"u8, out var received)) continue;
            Assert.Equal(id, received.GetInt32());
            Assert.False(message.TryGetProperty("error"u8, out _), $"The loopback call to {method} failed.");
            return message.GetProperty("result"u8);
        }
    }

    private static async Task<JsonElement> WaitForOperationAsync(ClientWebSocket socket, string operationId, CancellationToken ct)
    {
        var parameters = await WaitForCompletionAsync(socket, operationId, ct);
        Assert.False(parameters.TryGetProperty("error"u8, out _), "The dashboard operation failed.");
        return parameters.GetProperty("result"u8);
    }

    private static async Task<JsonElement> WaitForCompletionAsync(ClientWebSocket socket, string operationId, CancellationToken ct)
    {
        while (true)
        {
            var message = await ReceiveAsync(socket, ct);
            if (!message.TryGetProperty("method"u8, out var method) || !method.ValueEquals("operation.completed"u8)) continue;
            var parameters = message.GetProperty("params"u8);
            Assert.Equal(operationId, parameters.GetProperty("operationId"u8).GetString());
            return parameters;
        }
    }

    private sealed class NoProcesses : IProcessFacts
    {
        public Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken) =>
            Task.FromResult(new ProcessSnapshot(DateTimeOffset.UtcNow, [], []));

        public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken) =>
            Task.FromResult<ProcessFact?>(null);
    }
}
