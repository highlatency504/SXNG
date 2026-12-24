param(
    [Parameter(Mandatory)]
    [string]$SxngRoot,
    [switch]$Warp,
    [string]$Dxc
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $SxngRoot).Path
$engine = Join-Path $root 'Engine'
$toolchainFile = Join-Path $engine 'rust-toolchain.toml'
$toolchain = (Select-String -LiteralPath $toolchainFile -Pattern '^channel\s*=\s*"([^"]+)"$').Matches.Groups[1].Value
if (-not $toolchain) { throw 'Unable to resolve the product Rust toolchain.' }

$rustup = Get-Command rustup.exe -ErrorAction SilentlyContinue
$runner = if ($rustup) { $rustup.Source } else { Join-Path $env:USERPROFILE '.cargo/bin/rustup.exe' }
if (-not (Test-Path -LiteralPath $runner)) { throw 'Rustup must be installed before running the ray tracing kit.' }

if (-not $Dxc) {
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    $found = Get-ChildItem -LiteralPath $kits -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
        Sort-Object { [version]$_.Name } -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64/dxc.exe' } |
        Where-Object { Test-Path -LiteralPath $_ } |
        Select-Object -First 1
    if (-not $found) { throw 'DXC was not found in the Windows SDK; pass -Dxc.' }
    $Dxc = $found
}

$kit = $PSScriptRoot
$build = Join-Path $kit 'target/check'
New-Item -ItemType Directory -Force -Path $build | Out-Null
$template = Get-Content -LiteralPath (Join-Path $kit 'Cargo.toml.in') -Raw
$template = $template.Replace('@KIT@', $kit.Replace('\', '/')).Replace('@ENGINE@', $engine.Replace('\', '/'))
[IO.File]::WriteAllText((Join-Path $build 'Cargo.toml'), $template)
Copy-Item -LiteralPath (Join-Path $kit 'Cargo.lock') -Destination (Join-Path $build 'Cargo.lock') -Force

$shader = Join-Path $build 'trace.cso'
& $Dxc -nologo -T cs_6_5 -E main -Fo $shader (Join-Path $kit 'trace.hlsl')
if ($LASTEXITCODE) { throw 'DXC compilation failed' }
$boxShader = Join-Path $build 'boxes.cso'
& $Dxc -nologo -T cs_6_5 -E boxes_main -Fo $boxShader (Join-Path $kit 'trace.hlsl')
if ($LASTEXITCODE) { throw 'DXC compilation failed' }

$manifest = Join-Path $build 'Cargo.toml'
$target = 'x86_64-pc-windows-msvc'
$options = '--manifest-path', $manifest, '--release', '--locked', '--target', $target, '--target-dir', (Join-Path $kit 'target')
& $runner run $toolchain rustfmt --check --edition 2024 (Join-Path $kit 'src/main.rs')
if ($LASTEXITCODE) { throw 'rustfmt' }
& $runner run $toolchain cargo clippy @options -- -D warnings
if ($LASTEXITCODE) { throw 'cargo clippy' }
& $runner run $toolchain cargo build @options
if ($LASTEXITCODE) { throw 'cargo build' }

$lab = (Get-Item -LiteralPath $kit).Parent.Parent.FullName
$runs = Get-Item -LiteralPath ([IO.Directory]::CreateDirectory((Join-Path $lab 'runs')).FullName)
if ($runs.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected runs directory $runs" }
$expected = Join-Path $runs.FullName ('raytracing-' + [guid]::NewGuid().ToString('N'))
$run = New-Item -ItemType Directory -Path $expected
try {
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = Join-Path $kit "target/$target/release/sxng-raytracing-lab.exe"
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $run.FullName
    $start.Arguments = '--shader "' + $shader + '" --boxes "' + $boxShader + '"'
    if ($Warp) { $start.Arguments += ' --warp' }
    $child = [Diagnostics.Process]::Start($start)
    try {
        if (-not $child.WaitForExit(120000)) {
            $child.Kill()
            $child.WaitForExit()
            throw 'Ray tracing kit exceeded 120 seconds'
        }
        if ($child.ExitCode) { throw "Ray tracing kit exit $($child.ExitCode)" }
    } finally {
        $child.Dispose()
    }
} finally {
    $owned = Get-Item -LiteralPath $run.FullName
    if ($owned.FullName -ne $expected -or $owned.Parent.FullName -ne $runs.FullName -or
        ($owned.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected run directory $owned"
    }
    Remove-Item -LiteralPath $owned.FullName -Force -Recurse
}
