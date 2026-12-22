using System.Diagnostics;
using System.Text.Json;
using FilterLight.Host.Bootstrap;
using FilterLight.Interop;
using FilterLight.Platform.Audio;
using FilterLight.Platform.Filters;
using FilterLight.Platform.Probes;
using FilterLight.Platform.Storage;

namespace FilterLight.Smoke;

internal static class Program
{
    // See docs/testing/m1-smoke.md for the late thread/event allocations.
    private const int MinimumWarmupCycles = 16;
    private static readonly TimeSpan MinimumWarmup = TimeSpan.FromSeconds(45);
    private const int MeasuredCycles = 16;
    private const int HandleAllowance = 3;
    private const int SampleWorkers = 6;
    private const int FixtureRevision = 1;

    private sealed class TimedProbe : IEnvironmentProbe
    {
        private readonly EnvironmentProbe probe = new();

        public async Task<EnvironmentFacts> InspectAsync(GamePaths paths, CancellationToken ct)
        {
            var start = Stopwatch.GetTimestamp();
            var facts = await probe.InspectAsync(paths, ct);
            Console.WriteLine($"Environment {Stopwatch.GetElapsedTime(start).TotalMilliseconds:F0} ms {facts}");
            return facts;
        }

        public async Task<ProbeResult> ProbeOpenAsync(DetectorKind kind, OwnedSound sound, CancellationToken ct)
        {
            var start = Stopwatch.GetTimestamp();
            var result = await probe.ProbeOpenAsync(kind, sound, ct);
            Console.WriteLine($"Probe {kind} {result.Outcome} {Stopwatch.GetElapsedTime(start).TotalMilliseconds:F0} ms");
            return result;
        }

        public Task<IntegrityReport> CheckFilterAsync(IFilterPublisher publisher, GameId game, CancellationToken ct) =>
            probe.CheckFilterAsync(publisher, game, ct);
    }

    // Normal startup only reopens an existing generation. Explicitly publish
    // the disposable fixture's first copy through the production adapter.
    private sealed class FirstPublication(WindowsGameSources sources) : IGameSources
    {
        public Task<SourceStart> StartAsync(GameSettings game, ulong generation, HostRpc rpc, CancellationToken ct) =>
            sources.ReplaceAsync(game, generation, FixtureRevision, publish: true, rpc, ct);
    }

    private static Task<int> Main(string[] args) =>
        args is ["--reader", var root, var token, var game] ? Task.FromResult(ReadOwnedSound(root, token, game)) : RunFixtureAsync(args);

    private static async Task<int> RunFixtureAsync(string[] args)
    {
        if (args is not (["cloudfiles" or "oplock"] or ["cloudfiles" or "oplock", "poe1" or "poe2"]))
        {
            Console.Error.WriteLine("Specify cloudfiles or oplock and optionally poe1 or poe2.");
            return 2;
        }
        try
        {
            // Fix concurrency only in this disposable smoke process. Leave I/O
            // completion settings, the real app and all reader processes alone.
            ThreadPool.GetMinThreads(out _, out int minIo);
            ThreadPool.GetMaxThreads(out _, out int maxIo);
            Require(ThreadPool.SetMinThreads(SampleWorkers, minIo) && ThreadPool.SetMaxThreads(SampleWorkers, maxIo),
                "fixture worker bounds");
            using var profile = new SmokeProfile(args.Length == 2 ? args[1] : "poe1");
            using var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(4));
            return await RunAsync(profile, args[0], timeout.Token);
        }
        catch (Exception ex) when (ex is IOException or InvalidOperationException or InvalidDataException or OperationCanceledException or
            BootstrapException or CoreException or JsonException or KeyNotFoundException or TimeoutException or System.ComponentModel.Win32Exception)
        {
            Console.Error.WriteLine($"FAIL {ex.GetType().Name} in {ex.TargetSite?.Name}");
            return 1;
        }
    }

    // Measure with the same worker demand at every boundary. An idle CLR
    // worker retiring just before the baseline can otherwise look like a
    // native leak when that worker returns. Never subtract thread handles.
    private static async Task WarmWorkersAsync(CancellationToken ct)
    {
        using var barrier = new Barrier(SampleWorkers);
        await Task.WhenAll(Enumerable.Range(0, SampleWorkers).Select(_ => Task.Run(() =>
        {
            Require(barrier.SignalAndWait(TimeSpan.FromSeconds(5), ct), "worker rendezvous");
        }, ct)));
    }

    private static int ReadOwnedSound(string root, string token, string game)
    {
        try
        {
            if (Environment.ProcessPath is not { } executable ||
                (!executable.Equals(Path.Combine(root, "fixture", "PathOfExile.exe"), StringComparison.OrdinalIgnoreCase) &&
                 !executable.Equals(Path.Combine(root, "unregistered", "FixtureReader.exe"), StringComparison.OrdinalIgnoreCase))) return 2;
            var path = Console.ReadLine();
            if (path is null) return 2;
            while (Console.ReadLine() == "open")
            {
                var owned = SmokeProfile.ValidateSound(root, token, path, game);
                using (var file = File.Open(owned, FileMode.Open, FileAccess.Read, FileShare.Read))
                    if (file.ReadByte() != 'R') return 3;
                Console.WriteLine("read");
            }
            return 0;
        }
        catch (Exception ex) when (ex is IOException or InvalidDataException or ArgumentException or UnauthorizedAccessException) { return 2; }
    }

    private static Process StartReader(SmokeProfile profile, string directory, string executableName)
    {
        Directory.CreateDirectory(directory);
        foreach (var name in new[] { "FilterLight.Tests.dll", "FilterLight.Tests.runtimeconfig.json", "FilterLight.Tests.deps.json" })
            File.Copy(Path.Combine(AppContext.BaseDirectory, name), Path.Combine(directory, name));
        // A test-only apphost name inside the disposable fixture, never a game path.
        var executable = Path.Combine(directory, executableName);
        File.Copy(Path.Combine(AppContext.BaseDirectory, "FilterLight.Tests.exe"), executable);
        return Process.Start(new ProcessStartInfo(executable)
        {
            ArgumentList = { "--reader", profile.Root, profile.Token, profile.Game },
            CreateNoWindow = true,
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
        }) ?? throw new InvalidOperationException();
    }

    private static async Task<int> RunAsync(SmokeProfile profile, string mode, CancellationToken ct)
    {
        var game = profile.Game;
        var root = profile.Root;
        var install = Path.Combine(root, "fixture");
        using var reader = StartReader(profile, install, "PathOfExile.exe");
        Process? foreign = null;
        try
        {
            foreign = StartReader(profile, Path.Combine(root, "unregistered"), "FixtureReader.exe");
            var facts = new ReaderFacts(reader);
            var games = Directory.CreateDirectory(Path.Combine(root, "settings")).FullName;
            var original = Path.Combine(games, "original.filter");
            var originalBytes = "Show\n"u8.ToArray();
            await File.WriteAllBytesAsync(original, originalBytes, ct);
            var sounds = Path.Combine(root, "sounds");
            using var recorder = new Recorder(game);
            var config = JsonSerializer.SerializeToUtf8Bytes(new
            {
                schemaVersion = 1,
                revision = FixtureRevision,
                commitId = "fixture",
                games = new Dictionary<string, object> { [game] = new { enabled = true, installPath = install, myGamesPath = games } },
                sources = new Dictionary<string, object> { [game] = new { filterSound = new { mode }, soundsDir = sounds, clientLog = new { enabled = false }, checkGameSettings = false } },
                filters = new Dictionary<string, object>
                {
                    [game] = new
                    {
                        source = new { kind = "local", path = original },
                        generatedName = "test.filter",
                        bindings = new[] { new { blockId = "block-v1-6v4Q-7x05K_KqW_0d6HA3ewqaXWzIwUtppHkLQ_L7D8", eventName = "currency" } }
                    }
                },
                targets = new[] { new { id = "local", name = "Recorder", plugin = "webhook", config = new { url = recorder.Endpoint } } },
                pipelines = new[]{new{id="drops",name="Fixture",trigger=new{type="drop",game},stages=new object[]{
                    new{stageId="game",use="require_game_session"},new{stageId="batch",use="coalesce",windowMs=750,edge="trailing",groupBy="name"}
                },actions=new[]{new {target="local",action="post",@params=new{}}}}}
            });
            var store = new FixtureStore(config);
            using var secrets = WindowsSecretStore.ForProfile(root);
            using var current = Process.GetCurrentProcess();
            int baselineHandles = 0;
            int finalHandles = 0;
            string? activeSound = null;
            var expected = (await new AudioImporter().ImportAsync(new ApprovedAudioInput(), ct)).Wave;
            int warmupCycles = 0;
            var elapsed = Stopwatch.StartNew();
            for (int cycle = 0; warmupCycles == 0 || cycle < warmupCycles + MeasuredCycles; cycle++)
            {
                var phase = warmupCycles == 0 ? "warm-up" : "measured";
                Console.WriteLine($"Starting {mode} {phase} cycle {cycle + 1}");
                var adapter = new WindowsGameSources(new TimedProbe(), new AudioImporter(), root);
                IGameSources sources = cycle == 0 ? new FirstPublication(adapter) : adapter;
                CoreClient? core = null;
                await using (var host = new HostApplication(callback => core = new CoreClient(callback), store, secrets, sources, root, _ => facts))
                {
                    await host.StartAsync(ct);
                    using var rpc = new HostRpc(core!);
                    var view = await rpc.CallAsync("status.snapshot", [], ct);
                    var problems = view.GetProperty("bootstrapProblems"u8).EnumerateArray().Select(p => p.GetString()).ToArray();
                    Console.WriteLine($"Startup problems [{string.Join(",", problems)}]");
                    if (problems.Contains("source.no_detector", StringComparer.Ordinal))
                    {
                        Console.WriteLine($"UNVERIFIED {mode} environment cannot arm requested detector");
                        return 3;
                    }
                    Require(view.GetProperty("sources"u8).EnumerateArray().Any(s => s.GetProperty("game"u8).GetString() == game && s.GetProperty("detector"u8).GetString() == mode), "detector activation");
                    var sound = Directory.EnumerateFiles(sounds, "currency.wav", SearchOption.AllDirectories).Single(p => Path.GetFileName(Path.GetDirectoryName(p)) == (mode == "oplock" ? "plain" : "cloudfiles"));
                    activeSound ??= sound;
                    Require(sound.Equals(activeSound, StringComparison.OrdinalIgnoreCase), "active generation changed on restart");
                    if (cycle == 0)
                    {
                        await reader.StandardInput.WriteLineAsync(sound);
                        await foreign.StandardInput.WriteLineAsync(sound);
                        await ExerciseAsync(reader, foreign, facts, rpc, recorder, mode, game, ct);
                    }
                    await host.StopAsync(TimeSpan.FromSeconds(8));
                    Require(core!.FinalHealth == CoreStatus.Ok, "core shutdown");
                    Require((await File.ReadAllBytesAsync(original, ct)).AsSpan().SequenceEqual(originalBytes), "source filter immutability");
                    var bytes = await File.ReadAllBytesAsync(sound, ct);
                    Require(bytes.SequenceEqual(expected), "owned whistle integrity");
                }
                // Measure retained handles at the same finalization boundary each cycle.
                await WarmWorkersAsync(ct);
                GC.Collect();
                GC.WaitForPendingFinalizers();
                GC.Collect();
                current.Refresh();
                finalHandles = current.HandleCount;
                if (warmupCycles == 0 && cycle + 1 >= MinimumWarmupCycles && elapsed.Elapsed >= MinimumWarmup)
                {
                    baselineHandles = finalHandles;
                    warmupCycles = cycle + 1;
                    Console.WriteLine($"Baseline cycle {warmupCycles} after {elapsed.ElapsedMilliseconds} ms, handles {baselineHandles}");
                }
                Console.WriteLine($"Stopped cleanly, handles {finalHandles}, threads {current.Threads.Count}, managed pool {ThreadPool.ThreadCount}");
            }
            Require(recorder.Requests == 4 && !recorder.Pending, "unexpected webhook request");
            Console.WriteLine($"Verified {mode} game={game} warmupCycles={warmupCycles} measuredCycles={MeasuredCycles} webhookRequests={recorder.Requests} originalUnchanged=true audioIntact=true");
            Require(finalHandles <= baselineHandles + HandleAllowance, $"retained handles (baseline {baselineHandles}, final {finalHandles}, allowance {HandleAllowance})");
            Console.WriteLine($"PASS {mode}");
            return 0;
        }
        finally
        {
            try { await Task.WhenAll(StopReaderAsync(reader), foreign is null ? Task.CompletedTask : StopReaderAsync(foreign)); }
            finally { foreign?.Dispose(); }
        }
    }

    private static async Task StopReaderAsync(Process reader)
    {
        reader.StandardInput.Close();
        try { await reader.WaitForExitAsync(CancellationToken.None).WaitAsync(TimeSpan.FromSeconds(5), CancellationToken.None); }
        catch (TimeoutException)
        {
            if (!reader.HasExited) reader.Kill();
            await reader.WaitForExitAsync(CancellationToken.None);
            throw;
        }
        finally { reader.StandardOutput.Dispose(); }
    }

    private static void Require(bool ok, string component)
    {
        if (ok) return;
        Console.Error.WriteLine("Failed component " + component);
        throw new InvalidOperationException(component);
    }

    private static async Task ExerciseAsync(Process reader, Process foreign, ReaderFacts facts, HostRpc rpc, Recorder recorder, string mode, string game, CancellationToken ct)
    {
        async Task<JsonElement> UntilAsync(string step, Func<JsonElement, bool> predicate)
        {
            using var budget = CancellationTokenSource.CreateLinkedTokenSource(ct);
            budget.CancelAfter(TimeSpan.FromSeconds(10));
            using var poll = new PeriodicTimer(TimeSpan.FromMilliseconds(20));
            JsonElement view = default;
            try
            {
                do
                {
                    view = await rpc.CallAsync("status.snapshot", [], budget.Token);
                    if (predicate(view)) return view;
                } while (await poll.WaitForNextTickAsync(budget.Token));
            }
            catch (OperationCanceledException)
            {
                Console.Error.WriteLine($"Timeout at {step}");
                if (view.ValueKind == JsonValueKind.Object)
                    Console.Error.WriteLine($"metrics={view.GetProperty("metrics"u8)} rejected={view.GetProperty("rejectedOpens"u8)} lastOrigin={view.GetProperty("lastOrigin"u8)}");
                throw;
            }
            throw new InvalidOperationException(step);
        }
        static int Accepted(JsonElement v) => v.GetProperty("metrics"u8).GetProperty("verifiedObservations"u8).GetInt32();
        static int Terminal(JsonElement v, string state) => v.GetProperty("runTraces"u8).EnumerateArray().Count(run => run.GetProperty("intents"u8).EnumerateArray().Any(i => i.GetProperty("state"u8).GetString() == state));
        async Task OpenAsync(int count)
        {
            await reader.StandardInput.WriteLineAsync("open");
            Require(await reader.StandardOutput.ReadLineAsync(ct) == "read", "reader");
            var view = await UntilAsync("accepted open", v => Accepted(v) >= count);
            Require(Accepted(view) == count, "one event per open");
            Require(view.GetProperty("lastOrigin"u8).GetString() == (mode == "oplock" ? "low" : "high"), "attribution");
        }
        var initial = await UntilAsync("webhook setup", v => v.GetProperty("targets"u8)[0].GetProperty("health"u8).GetProperty("state"u8).GetString() == "Unknown");
        Require(Accepted(initial) == 0 && !recorder.Pending, "probe isolation");
        async Task VerifyRejectedAsync(JsonElement before, string expected)
        {
            var rejected = before.GetProperty("rejectedOpens"u8).GetInt32();
            await foreign.StandardInput.WriteLineAsync("open");
            Require(await foreign.StandardOutput.ReadLineAsync(ct) == "read", "unregistered reader");
            var after = await UntilAsync("unregistered open rejected", v => v.GetProperty("rejectedOpens"u8).GetInt32() > rejected);
            Require(after.GetProperty("lastOrigin"u8).GetString() == expected && Accepted(after) == 0 && !recorder.Pending, "unregistered open attribution");
            Console.WriteLine($"Unregistered reader rejected ({expected})");
        }

        // Oplock has no PID. With no verified session the native open must be rejected.
        if (mode == "oplock") await VerifyRejectedAsync(initial, "game_not_running");
        facts.Enabled = true;
        var running = await UntilAsync("registered session", v => v.GetProperty("games"u8).EnumerateArray().Single(row => row.GetProperty("game"u8).GetString() == game).GetProperty("sessions"u8).GetArrayLength() == 1);
        if (mode == "cloudfiles") await VerifyRejectedAsync(running, "foreign_process");
        var started = Stopwatch.GetTimestamp();
        await OpenAsync(1);
        await recorder.ReceiveAsync(1, ct).WaitAsync(TimeSpan.FromSeconds(8), ct);
        await UntilAsync("single run", v => Terminal(v, "Done") == 1);
        Console.WriteLine($"Single latency including 750ms coalescing {Stopwatch.GetElapsedTime(started).TotalMilliseconds:F0} ms");
        for (int i = 2; i <= 4; i++)
        {
            // Pace real reader input at the shortest C12 interval. Acceptance
            // and coalescing are still verified independently through RPC.
            if (i > 2) await Task.Delay(TimeSpan.FromMilliseconds(50), ct);
            await OpenAsync(i);
        }
        await recorder.ReceiveAsync(3, ct).WaitAsync(TimeSpan.FromSeconds(8), ct);
        await UntilAsync("burst", v => Terminal(v, "Done") == 2);
        Require(!recorder.Pending, "duplicate webhook");
        await OpenAsync(5);
        await recorder.ReceiveAsync(1, ct, Response.Unavailable).WaitAsync(TimeSpan.FromSeconds(8), ct);
        await UntilAsync("endpoint loss", v => Terminal(v, "Failed") >= 1);
        await OpenAsync(6);
        await recorder.ReceiveAsync(1, ct, Response.Disconnect).WaitAsync(TimeSpan.FromSeconds(8), ct);
        var final = await UntilAsync("continued detection", v => Terminal(v, "Failed") == 2);
        Require(Accepted(final) == 6 && Terminal(final, "Done") == 2 && Terminal(final, "Skipped") == 0, "terminal event totals");
        Console.WriteLine($"Events={Accepted(final)} successfulRuns={Terminal(final, "Done")} failedRuns={Terminal(final, "Failed")} skippedRuns={Terminal(final, "Skipped")} origin={final.GetProperty("lastOrigin"u8)}");
    }
}
