# Compatible with GNU Make and Visual Studio NMAKE.
check: verify failure-test

verify: FORCE
	pwsh -NoProfile -File tools/check.ps1

failure-test: FORCE
	pwsh -NoProfile -File tools/test-check.ps1

rust: FORCE
	pwsh -NoProfile -File tools/check.ps1 -RustOnly

build: FORCE
	cargo build --workspace --locked
	dotnet build FilterLight.slnx -warnaserror
	npm.cmd --prefix ui ci --ignore-scripts
	npm.cmd --prefix ui run build

FORCE:
