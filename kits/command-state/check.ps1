param(
    [Parameter(Mandatory)]
    [string]$SxngRoot
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $SxngRoot).Path
$toolchainFile = Join-Path $root 'Engine/rust-toolchain.toml'
$toolchain = (Select-String -LiteralPath $toolchainFile -Pattern '^channel\s*=\s*"([^"]+)"$').Matches.Groups[1].Value
if (-not $toolchain) {
    throw 'Unable to resolve the product Rust toolchain.'
}

$rustup = Get-Command rustup.exe -ErrorAction SilentlyContinue
if ($rustup) {
    $runner = $rustup.Source
} else {
    $runner = Join-Path $env:USERPROFILE '.cargo/bin/rustup.exe'
}
if (-not (Test-Path -LiteralPath $runner)) {
    throw 'Rustup must be installed before running the command-state kit.'
}

$source = Join-Path $root 'Engine/compat/command-state/src/lib.rs'
$test = Join-Path $PSScriptRoot 'check.rs'
$target = Join-Path $root 'Engine/target/command-state-check'
New-Item -ItemType Directory -Force -Path $target | Out-Null
$library = Join-Path $target 'libsxng_command_state.rlib'
$executable = Join-Path $target 'command-state-check.exe'

& $runner run $toolchain rustfmt --check --edition 2024 $source $test
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $runner run $toolchain clippy-driver --edition 2024 -D warnings --crate-type=rlib --crate-name sxng_command_state $source -o $library
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $runner run $toolchain clippy-driver --edition 2024 -D warnings --test --extern "sxng_command_state=$library" $test -o $executable
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

& $executable --test-threads=1
exit $LASTEXITCODE
