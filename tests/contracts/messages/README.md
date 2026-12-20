# Message catalog contract tests

`golden.json` is the shared case list for Vitest and the managed test project. The managed tests execute the real native resource-backed renderer without launching the host or WebView2.

```powershell
npm --prefix ui test -- --run messages
dotnet test FilterLight.slnx --filter MessageCatalog
nmake check
```

## Managed test dependencies

The test project uses xUnit v3 4.0.4 with `xunit.v3.mtp-off`, the xUnit Visual Studio adapter 4.0.2, and Microsoft.NET.Test.Sdk 18.13.0. These packages support the standard VSTest `dotnet test` command and test filters on .NET 10. The MTP-free xUnit package keeps the project on the existing VSTest path. The stable public test API is `Fact`, `Theory`, and assertions. xUnit and its adapter shipped multiple stable updates in 2026 and had roughly 89 million and 1.3 billion downloads across versions at review time. Microsoft.NET.Test.Sdk had roughly 2.2 billion. The release notes track recent fixes and links to issue discussions. [xUnit framework release](https://xunit.net/releases/v3/4.0.4) · [xUnit VSTest adapter](https://www.nuget.org/packages/xunit.runner.visualstudio/4.0.2) · [Microsoft.NET.Test.Sdk](https://www.nuget.org/packages/Microsoft.NET.Test.Sdk/18.13.0) · [xUnit VSTest configuration](https://xunit.net/docs/getting-started/v3/microsoft-testing-platform)

The lockfile contains three direct and thirteen transitive packages. The packages declare MIT or Apache-2.0 in their NuGet manifests. The dependencies are isolated to the non-packable test project. Its artifacts run without elevation on Windows x64, and the production host and UI bundle carry no .NET test dependencies or associated notices. Locked restore with transitive NuGet Audit and the explicit vulnerability listing reported no known vulnerabilities in this graph. [Managed test lockfile](../../../host/FilterLight.Tests/packages.lock.json)
