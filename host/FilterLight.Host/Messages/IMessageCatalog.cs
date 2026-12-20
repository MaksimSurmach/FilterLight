using System.Collections.Generic;
using System.Text.Json;

namespace FilterLight.Host.Messages;

public enum Severity
{
    Unknown,
    Warning,
    Error,
    Critical,
}

public sealed record RenderedMessage(string Code, Severity Severity, string Text);

public interface IMessageCatalog
{
    RenderedMessage Render(string code, Severity severity, IReadOnlyDictionary<string, JsonElement> parameters);
}
