param(
    [Parameter(Mandatory)]
    [string]$XapuDll
)

$ErrorActionPreference = 'Stop'
$dll = (Resolve-Path -LiteralPath $XapuDll).Path
$cargo = Get-Command cargo.exe -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargo) {
    $cargo = Get-Item -LiteralPath (Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe')
}
Push-Location -LiteralPath $PSScriptRoot
try {
    $options = '--release','--locked','--target','x86_64-pc-windows-msvc'
    & $cargo +1.98.1 fmt -- --check
    if ($LASTEXITCODE) { throw 'XApu test formatting' }
    & $cargo +1.98.1 clippy @options -- -D warnings
    if ($LASTEXITCODE) { throw 'XApu test Clippy' }
    & $cargo +1.98.1 run @options -- $dll
    if ($LASTEXITCODE) { throw 'XApu tests' }
} finally {
    Pop-Location
}
