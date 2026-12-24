param(
    [Parameter(Mandatory)] [string] $Runtime,
    [Parameter(Mandatory)] [string] $ProductRoot
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$runtimePath = (Resolve-Path -LiteralPath $Runtime).Path
$productPath = (Resolve-Path -LiteralPath $ProductRoot).Path
$loader = Join-Path $productPath 'Engine/compat/acphal/src/xma_codec.rs'
$plugin = Join-Path $runtimePath 'sxng-xma-codec.dll'
& python -B (Join-Path $PSScriptRoot 'check.py') $plugin
if ($LASTEXITCODE -ne 0) { throw 'XMA codec native checks failed.' }

$rustc = Get-Command rustc.exe -CommandType Application -ErrorAction SilentlyContinue
if (-not $rustc) { $rustc = Get-Item -LiteralPath (Join-Path $env:USERPROFILE '.cargo/bin/rustc.exe') }
$rustfmt = Get-Command rustfmt.exe -CommandType Application -ErrorAction SilentlyContinue
if (-not $rustfmt) { $rustfmt = Get-Item -LiteralPath (Join-Path $env:USERPROFILE '.cargo/bin/rustfmt.exe') }
& $rustfmt +1.98.1 --edition 2024 --check $loader (Join-Path $PSScriptRoot 'loader_check.rs')
if ($LASTEXITCODE -ne 0) { throw 'XMA codec Rust formatting failed.' }

$temporaryRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$temporary = Join-Path $temporaryRoot ('sxng-xma-codec-check-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $temporary | Out-Null
$exe = Join-Path $temporary 'loader-check.exe'
$runtimeExe = Join-Path $runtimePath ('sxng-loader-check-' + [Guid]::NewGuid().ToString('N') + '.exe')
$packet = Join-Path $temporary 'synthetic-packet.bin'
$previous = [Environment]::GetEnvironmentVariable('SXNG_XMA_CODEC_FILE', 'Process')
try {
    $env:SXNG_XMA_CODEC_FILE = $loader
    & $rustc +1.98.1 --edition 2024 --target x86_64-pc-windows-msvc -D warnings -o $exe (Join-Path $PSScriptRoot 'loader_check.rs')
    if ($LASTEXITCODE -ne 0) { throw 'XMA codec Rust loader compilation failed.' }
    Push-Location -LiteralPath $PSScriptRoot
    try {
        & python -B -c 'from pathlib import Path; import sys; from fixture import silent_packet; Path(sys.argv[1]).write_bytes(silent_packet(2))' $packet
        if ($LASTEXITCODE -ne 0) { throw 'Synthetic fixture generation failed.' }
    } finally { Pop-Location }
    Push-Location -LiteralPath $runtimePath
    try {
        & $exe missing
        if ($LASTEXITCODE -ne 0) { throw 'Missing-plugin loader check failed.' }
        Copy-Item -LiteralPath $exe -Destination $runtimeExe
        & $runtimeExe present $packet
        if ($LASTEXITCODE -ne 0) { throw 'Present-plugin loader check failed.' }
    } finally { Pop-Location }
} finally {
    [Environment]::SetEnvironmentVariable('SXNG_XMA_CODEC_FILE', $previous, 'Process')
    if (Test-Path -LiteralPath $runtimeExe) { Remove-Item -LiteralPath $runtimeExe -Force }
    if (Test-Path -LiteralPath $temporary) {
        $resolved = (Resolve-Path -LiteralPath $temporary).Path
        if ([IO.Directory]::GetParent($resolved).FullName -eq [IO.Path]::TrimEndingDirectorySeparator($temporaryRoot) -and
            (Split-Path -Leaf $resolved) -like 'sxng-xma-codec-check-*') {
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
