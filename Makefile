# Compatible with GNU Make and Visual Studio NMAKE.
check: verify failure-test contracts

contracts: FORCE
	npm.cmd --prefix tools/contracts ci --ignore-scripts
	npm.cmd --prefix tools/contracts audit --audit-level=low
	pwsh -NoProfile -File tools/contracts/generate.ps1 -Check
	npm.cmd --prefix tests/contracts/fixtures ci --ignore-scripts
	npm.cmd --prefix tests/contracts/fixtures test
	npm.cmd --prefix tests/contracts/fixtures audit --audit-level=low

verify: FORCE
	pwsh -NoProfile -File tools/check.ps1

failure-test: FORCE
	pwsh -NoProfile -File tools/test-check.ps1

rust: FORCE
	pwsh -NoProfile -File tools/check.ps1 -RustOnly

build: FORCE
	cargo build --workspace --locked
	npm.cmd --prefix ui ci --ignore-scripts
	npm.cmd --prefix ui run build
	dotnet build FilterLight.slnx -warnaserror

FORCE:
