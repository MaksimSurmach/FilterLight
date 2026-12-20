# Engineering decisions

Date | Component | Alternatives | Decision | Evidence and rationale
--- | --- | --- | --- | ---
2026-12-20 | Windows build | SDK 10 default Source Link or omit source links | Omit Source Link metadata for now | Microsoft.SourceLink.GitHub rejects the 64-character Git SHA-256 revision during build. Preserve the full revision and compiler checks. Revisit when the SDK accepts this repository format.
2026-12-20 | FL-01 build tool notices | Select alternate build tools or approve the notices for the locked toolchain | Owner approved the transitive component and standards-material notices listed in the [UI dependency review](../../ui/README.md#dependency-review) for the locked FL-01 build tools only | The notices are carried by the development tool packages. The approval is limited to the versions in `ui/package-lock.json` and excludes runtime dependencies, other packages and upgrades.
2026-12-20 | FL-05 message formatting | Add a message formatting library or use framework replacement callbacks | Use framework replacement callbacks with a single named placeholder syntax | The English catalog needs exact replacement of validated values. The shared golden cases verify identical rendering in the Windows host and web UI without a runtime dependency.
