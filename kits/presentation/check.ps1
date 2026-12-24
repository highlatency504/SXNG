param(
    [Parameter(Mandatory = $true)]
    [string]$PresentationBin,
    [switch]$Warp
)

$ErrorActionPreference = 'Stop'
$cargo = Get-Command cargo.exe -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargo) {
    $cargo = Get-Item -LiteralPath (Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe')
}

$target = 'x86_64-pc-windows-msvc'
$buildTarget = Join-Path $PSScriptRoot 'target'
$PresentationBin = (Resolve-Path -LiteralPath $PresentationBin).ProviderPath
if (-not (Test-Path -LiteralPath (Join-Path $PresentationBin 'sxng_presentation.dll') -PathType Leaf)) {
    throw "sxng_presentation.dll is missing from $PresentationBin"
}

Push-Location -LiteralPath $PSScriptRoot
try {
    $options = '--release','--locked','--target',$target,'--target-dir',$buildTarget
    & $cargo fmt --check
    if ($LASTEXITCODE) { throw 'cargo fmt' }
    & $cargo clippy @options -- -D warnings
    if ($LASTEXITCODE) { throw 'cargo clippy' }
    & $cargo build @options
    if ($LASTEXITCODE) { throw 'cargo build' }
} finally {
    Pop-Location
}

$lab = (Get-Item -LiteralPath $PSScriptRoot).Parent.Parent.FullName
$runs = Get-Item -LiteralPath ([IO.Directory]::CreateDirectory((Join-Path $lab 'runs')).FullName)
if ($runs.Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw "Unexpected runs directory $runs"
}
$name = 'presentation-' + [guid]::NewGuid().ToString('N')
$expected = Join-Path $runs.FullName $name
$run = New-Item -ItemType Directory -Path $expected
try {
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = Join-Path $buildTarget "$target/release/sxng-presentation-lab.exe"
    $start.UseShellExecute = $false
    $start.WorkingDirectory = $run.FullName
    $start.Arguments = '--bin "' + $PresentationBin + '"'
    if ($Warp) { $start.Arguments += ' --warp' }

    $child = [Diagnostics.Process]::Start($start)
    try {
        if (-not $child.WaitForExit(60000)) {
            $child.Kill()
            $child.WaitForExit()
            throw 'Presentation probe exceeded 60 seconds'
        }
        if ($child.ExitCode) { throw "Presentation probe exit $($child.ExitCode)" }
    } finally {
        $child.Dispose()
    }
} finally {
    $owned = Get-Item -LiteralPath $run.FullName
    if ($owned.FullName -ne $expected -or $owned.Parent.FullName -ne $runs.FullName -or
        ($owned.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        ((Get-Item -LiteralPath $runs.FullName).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected run directory $owned"
    }
    Remove-Item -LiteralPath $owned.FullName -Force -Recurse
}
