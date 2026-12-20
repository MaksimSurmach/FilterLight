using System;
using System.IO;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Context;
using Xunit;

namespace FilterLight.Tests.Context;

public sealed class ObservationTests : IDisposable
{
    private readonly string root = Directory.CreateTempSubdirectory().FullName;
    private static CancellationToken Token => TestContext.Current.CancellationToken;
    private string Log => Path.Combine(root, "Client.txt");
    public void Dispose() => Directory.Delete(root, true);

    [Fact]
    public async Task MissingLogRecoversWithoutHistoricalLines()
    {
        var tail = new ClientLogTail(root);
        var absent = await tail.PollAsync(1, Token);
        Assert.Contains("source.clientlog.missing", absent.Warnings);
        Assert.Equal(TimeSpan.FromSeconds(10), absent.NextPoll);
        File.WriteAllText(Log, "prior\npartial");
        Assert.Empty((await tail.PollAsync(1, Token)).Lines);
        File.AppendAllText(Log, "end\nnew\n");
        var fresh = await tail.PollAsync(1, Token);
        Assert.Equal(["new"], fresh.Lines);
        Assert.Equal(TimeSpan.FromMilliseconds(250), fresh.NextPoll);
        File.AppendAllText(Log, "old session\n");
        var next = await tail.PollAsync(2, Token);
        Assert.True(next.Reset);
        Assert.Empty(next.Lines);
    }

    [Fact]
    public async Task SameLengthReplacementAndTruncationReset()
    {
        var tail = new ClientLogTail(root);
        File.WriteAllText(Log, "old\n");
        await tail.PollAsync(1, Token);
        File.Move(Log, Log + ".old");
        File.WriteAllText(Log, "new\n");
        var replaced = await tail.PollAsync(1, Token);
        Assert.True(replaced.Reset);
        Assert.Equal(["new"], replaced.Lines);
        File.WriteAllText(Log, "a\n");
        var shorter = await tail.PollAsync(1, Token);
        Assert.True(shorter.Reset);
        Assert.Equal(["a"], shorter.Lines);
    }

    [Fact]
    public async Task SplitUtf8AndInvalidLinesStayIsolated()
    {
        File.WriteAllText(Log, "");
        var tail = new ClientLogTail(root);
        await tail.PollAsync(1, Token);
        File.WriteAllBytes(Log, [0xe2, 0x82]);
        Assert.Empty((await tail.PollAsync(1, Token)).Lines);
        using (var stream = File.Open(Log, FileMode.Append))
            stream.Write([0xac, 13, 10, 0xff, 10, 0xff, 10, 65, 10]);
        var batch = await tail.PollAsync(1, Token);
        Assert.Equal(["€", "A"], batch.Lines);
        Assert.Contains("source.clientlog.invalid_line", batch.Warnings);
        Assert.DoesNotContain("€", batch.ToString(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task ExactLimitWithCrLfAndSingleInvalidLine()
    {
        File.WriteAllText(Log, "");
        var tail = new ClientLogTail(root);
        await tail.PollAsync(1, Token);
        var exact = new string('a', 65536);
        File.AppendAllText(Log, exact + "\r\n");
        using (var stream = File.Open(Log, FileMode.Append))
            stream.Write([0xff, 10, 65, 10]);
        await tail.PollAsync(1, Token);
        await tail.PollAsync(1, Token);
        var result = await tail.PollAsync(1, Token);
        Assert.Empty(result.Warnings);
        Assert.Equal([exact, "A"], result.Lines);
    }

    [Fact]
    public async Task OversizeSkipsUntilNextDelimiterWithBoundedReads()
    {
        File.WriteAllText(Log, "");
        var tail = new ClientLogTail(root);
        await tail.PollAsync(1, Token);
        using (var file = File.OpenWrite(Log))
        {
            file.Position = 20 * 1024 * 1024;
            file.Write("\nnext\n"u8);
        }
        int warnings = 0;
        for (int i = 0; i < 640; i++)
        {
            var batch = await tail.PollAsync(1, Token);
            Assert.Empty(batch.Lines);
            Assert.Equal(TimeSpan.Zero, batch.NextPoll);
            if (batch.Warnings.Contains("source.clientlog.line_too_long")) warnings++;
        }
        Assert.Equal(1, warnings);
        Assert.Equal(["next"], (await tail.PollAsync(1, Token)).Lines);
    }

    [Fact]
    public async Task IniExposesOnlyApprovedValuesAndRejectsAmbiguity()
    {
        var dir = Directory.CreateDirectory(Path.Combine(root, "My Games", "Path of Exile"));
        var path = Path.Combine(dir.FullName, "production_Config.ini");
        var reader = new UserIniReader(root);
        File.WriteAllText(path, "");
        Assert.Null((await reader.ReadApprovedKeysAsync(ContextGame.Poe1, Token)).Selected);
        File.WriteAllText(path, "private=hidden\nitem_filter=first.filter\r\nitem_filter_loaded_successfully=second.filter", Encoding.UTF8);
        var facts = await reader.ReadApprovedKeysAsync(ContextGame.Poe1, Token);
        Assert.Equal("first.filter", facts.Selected);
        Assert.Equal("second.filter", facts.Loaded);
        Assert.Null((await reader.ReadApprovedKeysAsync(ContextGame.Poe2, Token)).Selected);
        File.AppendAllText(path, "\nitem_filter=x");
        Assert.Null((await reader.ReadApprovedKeysAsync(ContextGame.Poe1, Token)).Selected);
    }
}
