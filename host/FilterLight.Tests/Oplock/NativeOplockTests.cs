using System;
using System.Collections.Concurrent;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Detectors.Oplock;
using Xunit;

namespace FilterLight.Tests.Oplock;

public sealed class NativeOplockTests(ITestOutputHelper log)
{
    private const string Helper = """
        const fs = require('node:fs');
        const lines = require('node:readline').createInterface({ input: process.stdin });
        lines.on('line', () => {
          const start = process.hrtime.bigint();
          const fd = fs.openSync(process.argv[1], 'r');
          const duration = process.hrtime.bigint() - start;
          fs.closeSync(fd);
          console.log(String(duration));
        });
        console.log('ready');
        """;

    [Fact]
    public async Task SeparateProcessCanOpenDuringBreakAndCancellation()
    {
        var token = TestContext.Current.CancellationToken;
        var folder = Directory.CreateTempSubdirectory("FilterLight-oplock-");
        var path = Path.Combine(folder.FullName, "probe.wav");
        var start = new ProcessStartInfo("node") { RedirectStandardInput = true, RedirectStandardOutput = true, UseShellExecute = false, CreateNoWindow = true };
        start.ArgumentList.Add("-e");
        start.ArgumentList.Add(Helper);
        start.ArgumentList.Add(path);
        using var helper = new Process { StartInfo = start };
        await File.WriteAllBytesAsync(path, new byte[4096], token);
        try
        {
            Assert.True(helper.Start());
            Assert.Equal("ready", await ReadAsync(helper, token));
            using var self = Process.GetCurrentProcess();
            var issues = new ConcurrentQueue<OplockIssue>();
            long maximum = 0;
            int baseline = 0;
            for (int i = 0; i < 136; i++)
            {
                var opened = new TaskCompletionSource<OpenCandidate>(TaskCreationOptions.RunContinuationsAsynchronously);
                await using (var watch = new OplockWatch(folder.FullName, "probe.wav", "probe", 1, fact => opened.TrySetResult(fact), issues.Enqueue))
                {
                    Assert.True(SpinWait.SpinUntil(() => watch.Armed || watch.Completion.IsCompleted, TimeSpan.FromSeconds(4)));
                    Assert.True(watch.Armed);
                    await helper.StandardInput.WriteLineAsync("open");
                    if (i % 2 == 1) Assert.True(await watch.StopAsync(TimeSpan.FromSeconds(3)));
                    long elapsed = long.Parse(await ReadAsync(helper, token) ?? throw new EndOfStreamException(), CultureInfo.InvariantCulture);
                    maximum = Math.Max(maximum, elapsed);
                    if (i % 2 == 0)
                    {
                        var fact = await opened.Task.WaitAsync(TimeSpan.FromSeconds(3), token);
                        Assert.Equal("probe", fact.FileId);
                        Assert.True(await watch.StopAsync(TimeSpan.FromSeconds(3)));
                    }
                }
                if (i % 32 == 7)
                {
                    GC.Collect();
                    GC.WaitForPendingFinalizers();
                    self.Refresh();
                    if (i == 7) baseline = self.HandleCount;
                    log.WriteLine($"After {i + 1} cycles and finalization: {self.HandleCount} handles.");
                }
            }
            self.Refresh();
            log.WriteLine($"136 opens, 68 cancellation races, maximum open delay {maximum / 1000000.0:F3} ms. Handles after warmup {baseline}, final {self.HandleCount}.");
            Assert.Empty(issues);
        }
        finally
        {
            helper.StandardInput.Close();
            if (!helper.HasExited && !helper.WaitForExit(3000)) helper.Kill();
            File.Delete(path);
            folder.Delete();
        }
    }

    private static Task<string?> ReadAsync(Process process, CancellationToken token) =>
        process.StandardOutput.ReadLineAsync(token).AsTask().WaitAsync(TimeSpan.FromSeconds(5), token);
}
