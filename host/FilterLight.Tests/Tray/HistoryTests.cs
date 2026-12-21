using System;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Host.Messages;
using FilterLight.Host.Notifications;
using Xunit;

namespace FilterLight.Tests.Tray;

public sealed class HistoryTests
{
    [Fact]
    public async Task HistoryFiltersBySeverityAvoidsPrivateLabelsAndExpiresOnlyOwnedFiles()
    {
        var root = Directory.CreateTempSubdirectory("FilterLight-History-");
        try
        {
            var foreign = Path.Combine(root.FullName, "personal.flhistory");
            var expired = Path.Combine(root.FullName, $"{Guid.NewGuid():N}.flhistory");
            File.WriteAllText(foreign, "keep");
            File.WriteAllText(expired, "expire");
            File.SetLastWriteTimeUtc(expired, DateTime.UtcNow.AddDays(-3));
            var history = new DiagnosticHistory(root.FullName, TimeProvider.System);
            var view = new NotificationTray(1, Severity.Warning, "Live", ["private name"], null, "private chat");
            Assert.True(await history.RecordAsync(view, new HistoryOptions("error", 2, 10), CancellationToken.None));
            Assert.False(File.Exists(expired));
            Assert.Equal("keep", File.ReadAllText(foreign));
            Assert.Single(root.GetFiles());
            var options = new HistoryOptions("warn", 2, 10);
            Assert.True(await history.RecordAsync(view, options, CancellationToken.None));
            Assert.True(await history.RecordAsync(view, options, CancellationToken.None));
            var log = root.GetFiles().Single(file => file.FullName != foreign);
            var line = Assert.Single(File.ReadAllLines(log.FullName));
            Assert.Contains("Warning", line, StringComparison.Ordinal);
            Assert.DoesNotContain("private", line, StringComparison.Ordinal);
        }
        finally { root.Delete(true); }
    }
}
