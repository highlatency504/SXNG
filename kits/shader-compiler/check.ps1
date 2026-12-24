param(
    [Parameter(Mandatory)]
    [string]$SxngRoot,
    [string]$ToolsPath,
    [string]$Case,
    [switch]$Warp,
    [switch]$ValidateOnly
)

$ErrorActionPreference = 'Stop'
$crate = (Resolve-Path -LiteralPath (Join-Path $SxngRoot 'Engine/compat/shader-compiler')).ProviderPath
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
$patch = "patch.crates-io.sxng-shader-compiler.path='$($crate -replace '\\', '/')'"
$options = '--release', '--locked', '--target', $target, '--target-dir', $buildTarget, '--config', $patch

Push-Location -LiteralPath $PSScriptRoot
try {
    & $cargo fmt --check
    if ($LASTEXITCODE) { throw 'cargo fmt' }
    & $cargo clippy @options -- -D warnings
    if ($LASTEXITCODE) { throw 'cargo clippy' }
    & $cargo build @options
    if ($LASTEXITCODE) { throw 'cargo build' }
} finally {
    Pop-Location
}

$arguments = @('--tools', $ToolsPath)
if ($Warp) { $arguments += '--warp' }
if ($ValidateOnly) { $arguments += '--validate-only' }
if ($Case) { $arguments += '--case', $Case }
$start = [Diagnostics.ProcessStartInfo]::new()
$start.FileName = Join-Path $buildTarget "$target/release/sxng-shader-compiler-lab.exe"
$start.UseShellExecute = $false
$start.WorkingDirectory = $PSScriptRoot
$start.Arguments = ($arguments | ForEach-Object { '"' + $_.TrimEnd('\') + '"' }) -join ' '
$child = [Diagnostics.Process]::Start($start)
try {
    if (-not $child.WaitForExit(120000)) {
        $child.Kill()
        $child.WaitForExit()
        throw 'Shader compiler kit exceeded 120 seconds'
    }
    if ($child.ExitCode) { throw "Shader compiler kit exit $($child.ExitCode)" }
} finally {
    $child.Dispose()
}
