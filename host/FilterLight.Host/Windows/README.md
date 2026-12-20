# Windows dashboard deployment

The x64 WinForms host uses the installed Microsoft Edge WebView2 Evergreen
Runtime. A missing runtime or a failed embedded load falls back to the default
browser with a fresh one-time launch code. The host runs under a standard user
account and keeps WebView2 user data under the local FilterLight profile.
FilterLight's distribution includes the SDK's WinForms and Core assemblies, the
native loader, and `licenses/WebView2-LICENSE.txt` and
`licenses/WebView2-NOTICE.txt`. The Evergreen Runtime is supplied and serviced
by Windows or the user's deployment environment.

[Microsoft Evergreen Runtime distribution guidance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)

The dashboard opens only at the numeric IPv4 loopback endpoint supplied by the
core. Its WebView has no host objects, web messages, external windows or
downloads. Launch codes stay in short-lived navigation URLs, and process-launch
errors forward a stable diagnostic code. The named mutex and activation event
use .NET's current-user access control. The signal has no arguments or data and
the host processes it on the WinForms thread.

[WebView2 security guidance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security)
[Named wait-handle options](https://learn.microsoft.com/en-us/dotnet/api/system.threading.namedwaithandleoptions?view=net-10.0)

## SDK dependency review

`Microsoft.Web.WebView2` 1.0.4402.50 is Microsoft's stable SDK released
2026-12-14. It provides the maintained WinForms control and COM-backed
initialization APIs. NuGet reported about 65.9 million total downloads and
119 thousand for this release when reviewed on 2026-12-20. Microsoft's
PowerToys uses the SDK and the vendor's public feedback repository tracks
compatibility issues. The package targets include a WPF assembly even in
WinForms projects. The host removes only that unused assembly reference
before assembly resolution to avoid the documented WindowsBase mismatch.

[NuGet package](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.4402.50)
[SDK release history](https://learn.microsoft.com/en-us/microsoft-edge/webview2/release-notes/)
[Upstream assembly reference issue](https://github.com/MicrosoftEdge/WebView2Feedback/issues/5219)
[PowerToys build integration](https://github.com/microsoft/PowerToys/blob/main/Directory.Build.targets)

The SDK is BSD-3-Clause and declares no NuGet dependencies. The vendor notice
lists Antlr3.Runtime 3.5.2-rc1 and StringTemplate4 4.0.9-rc1 under BSD-3-Clause.
The signed package is approximately 9.4 MB and includes binaries and tooling
for several Windows targets. The host keeps the package private to the
desktop component. NuGet's audit of the host and test dependency graphs on
2026-12-20 reported no known vulnerabilities. The Evergreen Runtime receives
Microsoft Edge security updates separately from the SDK.

[SDK license](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.4402.50/License)
[Evergreen Runtime update policy](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/evergreen-vs-fixed-version)
