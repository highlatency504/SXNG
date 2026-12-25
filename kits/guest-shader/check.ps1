param(
    [Parameter(Mandatory)]
    [string]$SxngRoot,
    [string]$ToolsPath,
    [string]$Case,
    [string]$Inspect,
    [switch]$Warp
)

$ErrorActionPreference = 'Stop'
$engine = (Resolve-Path -LiteralPath (Join-Path $SxngRoot 'Engine')).ProviderPath
$compat = (Join-Path $engine 'compat') -replace '\\', '/'
$cargo = Get-Command cargo.exe -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargo) {
    $cargo = Get-Item -LiteralPath (Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe')
}

if (-not $ToolsPath) {
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    $ToolsPath = Get-ChildItem -LiteralPath $kits -Directory -Filter '10.*' -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64' } |
        Where-Object {
            (Test-Path -LiteralPath (Join-Path $_ 'dxcompiler.dll')) -and
            (Test-Path -LiteralPath (Join-Path $_ 'dxil.dll'))
        } |
        Select-Object -First 1
}
if (-not $ToolsPath) {
    throw 'Install the Windows SDK or pass -ToolsPath with dxcompiler.dll and dxil.dll.'
}
$ToolsPath = (Resolve-Path -LiteralPath $ToolsPath).ProviderPath

$target = 'x86_64-pc-windows-msvc'
$buildTarget = Join-Path $PSScriptRoot 'target'
$options = @('--release', '--locked', '--target', $target, '--target-dir', $buildTarget)
foreach ($crate in 'guest-shader', 'shader-compiler', 'shader-ir', 'shader-translator') {
    $options += '--config', "patch.crates-io.sxng-$crate.path='$compat/$crate'"
}

Push-Location -LiteralPath $PSScriptRoot
try {
    & $cargo fmt --check
    if ($LASTEXITCODE) { throw 'cargo fmt' }
    & $cargo clippy @options -- -D warnings
    if ($LASTEXITCODE) { throw 'cargo clippy' }
    & $cargo build @options
    if ($LASTEXITCODE) { throw 'cargo build' }
    & $cargo build --release --locked --target $target --target-dir $buildTarget --package sxng-pipeline --manifest-path (Join-Path $engine 'Cargo.toml')
    if ($LASTEXITCODE) { throw 'cargo build sxng-pipeline' }
} finally {
    Pop-Location
}

$rustc = Join-Path (Split-Path -Parent $(if ($cargo.Source) { $cargo.Source } else { $cargo.FullName })) 'rustc.exe'
$release = Join-Path $buildTarget "$target/release"
$arguments = @('--tools', $ToolsPath, '--rustc', $rustc, '--bin', $release)
if ($Warp) { $arguments += '--warp' }
if ($Case) { $arguments += '--case', $Case }
if ($Inspect) { $arguments += '--inspect', (Resolve-Path -LiteralPath $Inspect).ProviderPath }
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = Join-Path $release 'sxng-guest-shader-lab.exe'
$start.UseShellExecute = $false
$start.WorkingDirectory = $PSScriptRoot
$start.Arguments = ($arguments | ForEach-Object { '"' + $_.TrimEnd('\') + '"' }) -join ' '
$child = [Diagnostics.Process]::Start($start)
try {
    if (-not $child.WaitForExit(120000)) {
        $child.Kill()
        $child.WaitForExit()
        throw 'Guest shader kit exceeded 120 seconds'
    }
    if ($child.ExitCode) { throw "Guest shader kit exit $($child.ExitCode)" }
} finally {
    $child.Dispose()
}
