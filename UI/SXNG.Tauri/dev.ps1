[CmdletBinding()]
param(
    [ValidateSet('build', 'verify')][string]$Action = 'build',
    [ValidateSet('Debug', 'Release')][string]$Profile = 'Debug',
    [string]$LabRoot
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$engine = Join-Path $root 'Engine'
$target = 'x86_64-pc-windows-msvc'
$configuration = $Profile.ToLowerInvariant()
$runner = Join-Path $engine "target/$target/$configuration/sxng-runner.exe"
$output = Join-Path $PSScriptRoot "target/$target/$configuration"
$originalPath = $env:Path
$originalToolchain = $env:RUSTUP_TOOLCHAIN

function Invoke-Checked([string]$Name, [string[]]$Arguments, [string]$Directory) {
    Push-Location -LiteralPath $Directory
    try {
        & $Name @Arguments
        if ($LASTEXITCODE -ne 0) { throw "$Name failed with exit code $LASTEXITCODE." }
    }
    finally { Pop-Location }
}

function Get-GuestModule {
    $metadata = Invoke-Checked cargo @('metadata', '--locked', '--no-deps', '--format-version', '1') $engine
    ($metadata | ConvertFrom-Json).packages.targets |
        Where-Object { $_.crate_types -contains 'cdylib' } |
        ForEach-Object { "$($_.name).dll" }
}

try {
    if (!(Get-Command cargo -ErrorAction SilentlyContinue)) {
        $rustBin = Join-Path $env:USERPROFILE '.cargo/bin'
        $env:Path = "$rustBin;$env:Path"
    }
    $env:RUSTUP_TOOLCHAIN = '1.98.1'
    $engineBuild = @('build', '--locked', '--workspace', '--target', $target)
    if ($Profile -eq 'Release') { $engineBuild += '--release' }
    Invoke-Checked cargo $engineBuild $engine
    Invoke-Checked pnpm @('install', '--frozen-lockfile') $PSScriptRoot
    if ($Action -eq 'verify') {
        Invoke-Checked rustup @('component', 'add', '--toolchain', '1.98.1', 'rustfmt', 'clippy') $PSScriptRoot
        Invoke-Checked pnpm @('check') $PSScriptRoot
        Invoke-Checked cargo @('fmt', '--all', '--', '--check') $PSScriptRoot
    }
    $tauriBuild = @('tauri', 'build', '--no-bundle', '--target', $target)
    if ($Profile -eq 'Debug') { $tauriBuild += '--debug' }
    $tauriBuild += @('--', '--locked')
    Invoke-Checked pnpm $tauriBuild $PSScriptRoot
    foreach ($file in @('sxng-runner.exe') + (Get-GuestModule)) {
        Copy-Item -LiteralPath (Join-Path (Split-Path $runner) $file) -Destination (Join-Path $output $file) -Force
    }
    if ($Action -eq 'verify') {
        Invoke-Checked cargo @('clippy', '--locked', '--workspace', '--all-targets', '--', '-D', 'warnings') $PSScriptRoot
        if (!$LabRoot) {
            $LabRoot = if ($env:SXNG_LAB_ROOT) { $env:SXNG_LAB_ROOT } else { Join-Path $root '../SXNG-Lab' }
        }
        $kit = Join-Path (Resolve-Path -LiteralPath $LabRoot) 'kits/launcher-tauri/check.ps1'
        & $kit -ProductRoot $root -EngineRunner $runner
    }
    Write-Output (Join-Path $output 'sxng-launcher.exe')
}
finally {
    $env:Path = $originalPath
    $env:RUSTUP_TOOLCHAIN = $originalToolchain
}
