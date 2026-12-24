param(
    [string]$SxngRoot = (Join-Path $PSScriptRoot '../../../../SXNG'),
    [string]$Rustc
)

$ErrorActionPreference = 'Stop'
$SxngRoot = (Resolve-Path -LiteralPath $SxngRoot).Path
$Source = (Resolve-Path -LiteralPath (Join-Path $SxngRoot 'Engine/compat/acphal/src/xma.rs')).Path
if (-not $Rustc) {
    $Tool = Get-Command rustc -ErrorAction SilentlyContinue
    $Rustc = if ($Tool) { $Tool.Source } else { Join-Path $env:USERPROFILE '.cargo/bin/rustc.exe' }
}
$Target = Join-Path $SxngRoot 'Engine/target/xma-check'
New-Item -ItemType Directory -Path $Target -Force | Out-Null
$Executable = Join-Path $Target 'xma-check.exe'
$PriorSource = [Environment]::GetEnvironmentVariable('SXNG_XMA_SOURCE', 'Process')
try {
    [Environment]::SetEnvironmentVariable('SXNG_XMA_SOURCE', $Source, 'Process')
    Push-Location (Join-Path $SxngRoot 'Engine')
    try {
        & $Rustc --edition 2024 --test -D warnings (Join-Path $PSScriptRoot 'check.rs') -o $Executable
        if ($LASTEXITCODE -ne 0) { throw 'XMA core test compilation failed.' }
        & $Executable --test-threads=1
        if ($LASTEXITCODE -ne 0) { throw 'XMA core checks failed.' }
    } finally {
        Pop-Location
    }
} finally {
    [Environment]::SetEnvironmentVariable('SXNG_XMA_SOURCE', $PriorSource, 'Process')
}
