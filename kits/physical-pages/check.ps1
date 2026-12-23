$ErrorActionPreference = 'Stop'
$cargo = Get-Command cargo.exe -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargo) {
    $cargo = Get-Item -LiteralPath (Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe')
}
$buildTarget = Join-Path $PSScriptRoot 'target'
Push-Location -LiteralPath $PSScriptRoot
try {
    $options = '--release','--locked','--target','x86_64-pc-windows-msvc','--target-dir',$buildTarget
    & $cargo +1.98.1 fmt -- --check
    if ($LASTEXITCODE) { throw 'cargo fmt' }
    & $cargo +1.98.1 clippy @options -- -D warnings
    if ($LASTEXITCODE) { throw 'cargo clippy' }
    & $cargo +1.98.1 run @options
    if ($LASTEXITCODE) { throw 'physical-pages' }
} finally {
    Pop-Location
}
