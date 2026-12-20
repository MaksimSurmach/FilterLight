# Engineering decisions

Date | Component | Alternatives | Decision | Evidence and rationale
--- | --- | --- | --- | ---
2026-12-20 | Windows build | SDK 10 default Source Link or omit source links | Omit Source Link metadata for now | Microsoft.SourceLink.GitHub rejects the 64-character Git SHA-256 revision during build. Preserve the full revision and compiler checks. Revisit when the SDK accepts this repository format.
