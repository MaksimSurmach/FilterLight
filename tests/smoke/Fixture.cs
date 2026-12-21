using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using FilterLight.Platform.Processes;
using FilterLight.Platform.Storage;

namespace FilterLight.Smoke;

internal sealed class FixtureStore(byte[] config) : IConfigStore
{
    public Task<ReadResult> ReadAsync(ConfigSlot slot, CancellationToken ct) =>
        Task.FromResult(slot == ConfigSlot.Primary ? new ReadResult(ReadStatus.Found, config, null) : new ReadResult(ReadStatus.Missing, default, null));
    public Task<WriteResult> WriteAsync(CommitRequest request, CancellationToken ct) =>
        throw new InvalidOperationException("The read-only smoke fixture cannot be rewritten.");
}

// Limit enumeration to the subprocess we launched. Its path, lifetime and PID
// still come from Windows and are checked by the production session manager.
internal sealed class ReaderFacts(Process reader) : IProcessFacts
{
    private readonly WindowsProcessFacts facts = new([]);
    internal volatile bool Enabled;
    public Task<ProcessFact?> LookupAsync(uint pid, CancellationToken ct) =>
        Enabled && pid == reader.Id && !reader.HasExited ? facts.LookupAsync(pid, ct) : Task.FromResult<ProcessFact?>(null);
    public async Task<ProcessSnapshot> SnapshotAsync(CancellationToken ct)
    {
        var now = DateTimeOffset.UtcNow;
        var fact = await LookupAsync((uint)reader.Id, ct);
        return new ProcessSnapshot(now, fact is null ? [] : [fact], []);
    }
}

internal sealed class Recorder : IDisposable
{
    private readonly TcpListener listener = new(IPAddress.Loopback, 0);
    private readonly string expectedGame;
    public Recorder(string game)
    {
        expectedGame = game;
        listener.Start(8);
    }
    public string Endpoint => $"http://127.0.0.1:{((IPEndPoint)listener.LocalEndpoint).Port}/capture";
    public bool Pending => listener.Pending();
    public int Requests { get; private set; }
    public async Task ReceiveAsync(int expected, CancellationToken ct, Response response = Response.Success)
    {
        using var connection = await listener.AcceptTcpClientAsync(ct);
        using var stream = connection.GetStream();
        using var input = new StreamReader(stream, Encoding.ASCII, false, 1024, true);
        if (await input.ReadLineAsync(ct) != "POST /capture HTTP/1.1") throw new InvalidDataException("Unexpected HTTP request.");
        int length = 0;
        while (await input.ReadLineAsync(ct) is { Length: > 0 } header)
        {
            if (header.StartsWith("Content-Length:", StringComparison.OrdinalIgnoreCase))
                length = int.Parse(header.AsSpan(15), System.Globalization.CultureInfo.InvariantCulture);
        }
        if (length is < 1 or > 65536) throw new InvalidDataException("Invalid body length.");
        char[] data = new char[length];
        if (await input.ReadBlockAsync(data, ct) != length) throw new InvalidDataException("Incomplete request.");
        using var body = JsonDocument.Parse(new string(data));
        var json = body.RootElement;
        if (json.GetProperty("game"u8).GetString() != expectedGame ||
            json.GetProperty("name"u8).GetString() != "currency" || json.GetProperty("count"u8).GetInt32() != expected || json.GetProperty("test"u8).GetBoolean())
            throw new InvalidDataException("Unexpected verified event or coalescing count.");
        if (response == Response.Success)
            await stream.WriteAsync("HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"u8.ToArray(), ct);
        if (response == Response.Unavailable)
            await stream.WriteAsync("HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"u8.ToArray(), ct);
        Requests++;
    }
    public void Dispose() => listener.Stop();
}

internal enum Response { Success, Unavailable, Disconnect }
