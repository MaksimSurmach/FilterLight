using System;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using FilterLight.Platform.Discovery;
using FilterLight.Platform.Filters;
using FilterLight.Platform.Processes;
using Xunit;

namespace FilterLight.Tests.Discovery;

public sealed class GameDiscoveryTests : IDisposable
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory("FilterLight-Discovery-");

    private string Folder(params string[] parts) =>
        Directory.CreateDirectory(Path.Combine(root.FullName, Path.Combine(parts))).FullName;

    [Fact]
    public async Task ReportsIndependentInstallsAndApprovedUserFactsWithoutOpeningGameOrFilter()
    {
        var ct = TestContext.Current.CancellationToken;
        string poe1 = Folder("Custom library", "Path of Exile");
        string poe2 = Folder("Alternative library", "Path of Exile 2");
        string standalone = Folder("Standalone");
        using var lockedExe = File.Create(Path.Combine(poe1, "PathOfExile.exe"));
        using var steam = File.Create(Path.Combine(poe2, "PathOfExileSteam.exe"));
        using var another = File.Create(Path.Combine(standalone, "PathOfExile.exe"));
        var docs = Folder("Redirected documents");
        var first = Folder("Redirected documents", "My Games", "Path of Exile");
        var second = Folder("Redirected documents", "My Games", "Path of Exile 2");
        var owned = Folder("Assets", "poe1");
        const string selected = "My Δ.filter";
        using var source = File.Create(Path.Combine(first, selected));
        using var generated = File.Create(Path.Combine(first, "Copy.filter"));
        using var other = File.Create(Path.Combine(first, "archive.filter.bak"));
        using var nested = File.Create(Path.Combine(Folder("Redirected documents", "My Games", "Path of Exile", "Nested"), "Other.filter"));
        using var journal = File.Create(Path.Combine(owned, FilterPublisher.JournalPrefix("poe1", generated.Name) + new string('A', 64) + ".json"));
        await File.WriteAllTextAsync(Path.Combine(first, "production_Config.ini"),
            $"item_filter={selected}\nitem_filter_loaded_successfully=true\nunknown=not-for-discovery", ct);
        await File.WriteAllTextAsync(Path.Combine(second, "poe2_production_Config.ini"), "item_filter=None", ct);
        var discovery = new GameDiscovery(Folder("Assets"), () => docs,
            (_, id) => id == "238960" ? [standalone, standalone, docs] : [poe2], new Processes(lockedExe.Name));

        var result = await discovery.FindAsync(ct);
        var game = result.Games[0];
        Assert.Equal("poe1", game.Game);
        Assert.Equal([poe1, standalone], game.InstallPaths);
        Assert.Equal(first, game.MyGamesPath);
        Assert.Equal(selected, game.Selection["itemFilter"]);
        Assert.Equal("true", game.Selection["itemFilterLoadedSuccessfully"]);
        Assert.True(game.FiltersComplete);
        Assert.Equal([new FilterFact(selected, false), new FilterFact("Copy.filter", true)], game.Filters);
        Assert.DoesNotContain("not-for-discovery", JsonSerializer.Serialize(result), StringComparison.Ordinal);
        Assert.Equal([poe2], result.Games[1].InstallPaths);
        Assert.Equal(second, result.Games[1].MyGamesPath);
        Assert.Equal("None", result.Games[1].Selection["itemFilter"]);
        Assert.Empty(result.Games[1].Filters);
    }

    [Fact]
    public async Task LargeEscapedNamesKeepSelectedFilterWithinTransportBudget()
    {
        var ct = TestContext.Current.CancellationToken;
        var docs = Folder("Documents");
        string selected = new string('界', 115) + "049.filter";
        foreach (var title in new[] { "Path of Exile", "Path of Exile 2" })
        {
            var directory = Folder("Documents", "My Games", title);
            for (int i = 0; i < 50; i++)
                File.Create(Path.Combine(directory, new string('界', 115) + $"{i:D3}.filter")).Dispose();
            var ini = title == "Path of Exile" ? "production_Config.ini" : "poe2_production_Config.ini";
            await File.WriteAllTextAsync(Path.Combine(directory, ini), $"item_filter={selected}", ct);
        }
        var result = await new GameDiscovery(root.FullName, () => docs, (_, _) => [], new Processes()).FindAsync(ct);
        Assert.True(JsonSerializer.SerializeToUtf8Bytes(result).Length <= 60000);
        Assert.All(result.Games, game =>
        {
            Assert.False(game.FiltersComplete);
            Assert.InRange(game.Filters.Count, 1, 47);
            Assert.Equal(selected, game.Filters[0].FileName);
        });
    }

    [Fact]
    public async Task RejectsRelativeRemoteAndNonCanonicalPathsAndHonorsCancellation()
    {
        var discovery = new GameDiscovery(root.FullName, () => @"\\example.invalid\documents",
            (_, _) => ["relative", @"\\example.invalid\game", Path.Combine(root.FullName, "..", "unknown")], new Processes());
        var result = await discovery.FindAsync(TestContext.Current.CancellationToken);
        Assert.All(result.Games, game =>
        {
            Assert.Empty(game.InstallPaths);
            Assert.Null(game.MyGamesPath);
            Assert.False(game.FiltersComplete);
        });
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => discovery.FindAsync(new CancellationToken(true)));
    }

    [Fact]
    public async Task FindsBothClosedGamesInSecondarySteamLibraryWithoutRegistryLocations()
    {
        var first = Folder("SteamLibrary", "steamapps", "common", "Path of Exile");
        var second = Folder("SteamLibrary", "steamapps", "common", "Path of Exile 2");
        using var firstMarker = File.Create(Path.Combine(first, "PathOfExileSteam.exe"));
        using var secondMarker = File.Create(Path.Combine(second, "PathOfExileSteam.exe"));
        var discovery = new GameDiscovery(root.FullName, () => root.FullName,
            (title, _) => GameDiscovery.SteamLibraryFolders(title, [Folder("Empty"), root.FullName]), new Processes());
        var result = await discovery.FindAsync(TestContext.Current.CancellationToken);
        Assert.Equal([first], result.Games[0].InstallPaths);
        Assert.Equal([second], result.Games[1].InstallPaths);
    }

    private sealed class Processes(params string[] paths) : IProcessFacts
    {
        public Task<ProcessSnapshot> SnapshotAsync(CancellationToken cancellationToken) =>
            Task.FromResult(new ProcessSnapshot(DateTimeOffset.UnixEpoch,
                paths.Select(path => new ProcessFact(1, DateTimeOffset.UnixEpoch, path)).ToArray(), []));

        public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken cancellationToken) => throw new NotSupportedException();
    }

    public void Dispose() => root.Delete(recursive: true);
}
