# FilterLight UI

The FL-01 scaffold builds a React entry point into static files for the future
FilterLight loopback server. Use Node.js 24 or 26 with its bundled npm. On
Windows, this works from a regular user shell.

Run these commands from the repository root in PowerShell.

```powershell
npm.cmd --prefix ui ci --ignore-scripts
npm.cmd --prefix ui run dev
```

Open [the loopback development page](http://127.0.0.1:5173/) or use the address
Vite prints if the port is occupied.

```powershell
npm.cmd --prefix ui run typecheck
npm.cmd --prefix ui run lint
npm.cmd --prefix ui run format:check
npm.cmd --prefix ui test -- --run
npm.cmd --prefix ui run build
npm.cmd --prefix ui audit
```

The production files are under `ui/dist/`. Keep the generated
`THIRD-PARTY-NOTICES.md` with the static files when distributing the UI.

## Dependency review

The table records the pinned versions and rounded npm downloads for the week
ending 2026-12-19. Download figures count npm package fetches.

| Dependency                                                                 | Use and API                                                                                                 | Published                             |    Weekly downloads | License and maintenance                                                                                                                                                                                                                                                                                                  |
| -------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- | ------------------------------------- | ------------------: | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| React and React DOM 19.3.1                                                 | Component rendering, JSX runtime and the documented `createRoot` API                                        | 2026-10-14                            |       298M and 282M | MIT. [Release](https://github.com/react/react/releases/tag/v19.3.1), [Meta production use](https://engineering.fb.com/2020/05/08/web/facebook-redesign/), [issue triage](https://github.com/react/react/issues/38846), [security](https://github.com/react/react/security)                                               |
| Vite 7.3.8                                                                 | Static builds, JSX transformation and a development server through the documented CLI and configuration API | 2026-11-09                            |                322M | MIT. The 7.3 line receives important fixes and security backports. [Support policy](https://vite.dev/releases), [Astro use](https://astro.build/blog/astro-6/), [issue response](https://github.com/vitejs/vite/issues/22684), [security](https://github.com/vitejs/vite/security)                                       |
| TypeScript 7.1.2                                                           | Strict typechecking with `tsc --noEmit`                                                                     | 2026-12-17                            |                493M | Apache-2.0. [Release](https://github.com/microsoft/TypeScript/releases/tag/v7.1.2), [Microsoft production use](https://devblogs.microsoft.com/typescript/announcing-typescript-7-0/), [issue triage](https://github.com/microsoft/TypeScript/issues/65986), [security](https://github.com/microsoft/TypeScript/security) |
| `@types/node` 24.19.5, `@types/react` 19.3.4 and `@types/react-dom` 19.3.0 | Version-matched declarations for tooling and the React APIs                                                 | 2026-12-10, 2026-12-14 and 2026-09-09 | 740M, 273M and 228M | MIT. [DefinitelyTyped review workflow](https://github.com/DefinitelyTyped/DefinitelyTyped#contributing), [recent review](https://github.com/DefinitelyTyped/DefinitelyTyped/pull/76314), [security](https://github.com/DefinitelyTyped/DefinitelyTyped/security)                                                         |
| Vitest 5.1.2                                                               | Tests React output with the Vite transform and the documented test CLI                                      | 2026-11-25                            |                210M | MIT. [Release](https://github.com/vitest-dev/vitest/releases/tag/v5.1.2), [Vue adoption](https://vuejs.org/guide/scaling-up/testing.html), [issue triage](https://github.com/vitest-dev/vitest/issues/12340), [security](https://github.com/vitest-dev/vitest/security)                                                  |
| Biome 2.6.11                                                               | Lint and formatting checks in a single CLI                                                                  | 2026-12-12                            |                 33M | MIT OR Apache-2.0. [Releases](https://github.com/biomejs/biome/releases), [adoption](https://biomejs.dev/users/), [issue response](https://github.com/biomejs/biome/issues/10716), [security](https://github.com/biomejs/biome/security)                                                                                 |

Vite 7 uses the compatible esbuild, Rollup and PostCSS build toolchain. Vite 8
introduces a required MPL-2.0 dependency on Lightning CSS, which falls outside
the repository allowlist. Vite 7.3.8 includes the fix for the latest advisory
reviewed for the 7.3 line. [Advisory and affected versions](https://github.com/advisories/GHSA-p4f5-76q4-ffq7)

The npm lock contains 124 package entries, including 84 optional packages.
Windows x64 installed 45 packages, including the native tool binaries selected
for that host. `npm audit` reported zero known vulnerabilities on 2026-12-20.
The lock's license declarations are all on the repository allowlist. The
browser bundle uses React, React DOM and Scheduler, all MIT, with their
copyright and license notices included by the build. The Vite, TypeScript,
Vitest and Biome toolchains run during local development.

Upstream tool packages also carry notices for components outside the npm lock.
Vite's `LICENSE.md` lists CC0-1.0 for `string-hash`. The Windows Rollup binary
lists 0BSD for `tslib`, BSL-1.0 for `xxhash-rust` and Apache-2.0 WITH
LLVM-exception OR BSL-1.0 for `dragonbox_ecma`. TypeScript's `NOTICE.txt`
includes W3C notices and CC-BY-4.0 for material derived from standards. The owner approved these notices only for the locked FL-01 build tools on 2026-12-20. The exception does not cover runtime dependencies, other packages or upgrades.

The npm commands and a headless Chrome render of the production page passed on
Windows x64 with Node 26.15.1 and npm 11.21.3. The native package metadata
includes macOS and Linux variants. The Windows host and WebView2 integration
are covered by the later host work. [Vite browser compatibility](https://v7.vite.dev/guide/build#browser-compatibility)
