# English Problem messages

The host embeds [en.json](en.json), and the UI renderer imports the same file. Each existing code keeps its meaning. Register a new user-visible Problem with a lowercase dotted code, its usual severity, an English template, and a parameter map. The actual severity comes from the caller. `Unknown` is accepted by the presentation layer for older readers that encounter a future severity. Catalog default severities use `Warning`, `Error`, or `Critical`.

Use `{parameterName}` placeholders with lower-camel-case names. Each declared parameter must appear in the template. An entry with no parameters uses an empty object. The catalog supports two parameter forms.

- `values` maps stable wire selectors to catalog text. The renderer matches the selector exactly and inserts the catalog text.
- `minimum` and `maximum` define an inclusive range for a numeric safe integer. Pass the JSON number as a number.

Pass the exact set of declared parameters. Missing, extra, or invalid values render a safe English fallback containing the code. Keep secrets, authorization headers, private chat, raw exceptions, and token-bearing URLs out of Problem details. For an unknown code, the renderer uses the English fallback and the supplied severity. It replaces a malformed code with `unknown.error` before display. Render returned messages as plain text.

The renderers accept optional translated templates from the presentation layer. A missing, empty, or invalid template falls back to English. A translated template can reorder named parameters and must use the same parameter set. The current catalog supplies English text and English parameter labels.

The Windows host has built-in English emergency guidance if its embedded catalog cannot load or render a message. That guidance uses the sanitized code and supplied severity and displays no parameters from the unavailable catalog.

Add a default English case under the new code in [golden.json](../../tests/contracts/messages/golden.json). Write the expected code, severity, and text explicitly. Both the managed and web suites consume the same fixtures, and their coverage tests fail `nmake check` when a catalog code lacks a golden case.

The web suite also checks the public `(ProblemCode, Severity)` declarations in the core diagnostics, engine problems, and webhook modules. Each declaration must have a catalog entry and a golden fixture at its default severity.
