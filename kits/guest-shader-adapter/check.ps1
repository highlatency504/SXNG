param(
    [Parameter(Mandatory)]
    [string]$SxngRoot
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath $SxngRoot).ProviderPath
$cargo = Get-Command cargo.exe -CommandType Application -ErrorAction SilentlyContinue
if (-not $cargo) {
    $cargo = Get-Item -LiteralPath (Join-Path $env:USERPROFILE '.cargo/bin/cargo.exe')
}
$cargoPath = if ($cargo.Source) { $cargo.Source } else { $cargo.FullName }
$rustc = Join-Path (Split-Path -Parent $cargoPath) 'rustc.exe'
$target = 'x86_64-pc-windows-msvc'
$engine = Join-Path $root 'Engine'
$shaderIr = (Join-Path $engine 'compat/shader-ir') -replace '\\', '/'
$patch = "patch.crates-io.sxng-shader-ir.path='$shaderIr'"
$inheritedPath = $env:PATH
$env:PATH = "$(Split-Path -Parent $cargoPath);$inheritedPath"
$fixtureDir = [IO.Directory]::CreateTempSubdirectory('sxng-shader-adapter-').FullName
try {
    Push-Location -LiteralPath $engine
    try {
        & $cargoPath build --release --locked --target $target --package sxng-d3d12-xs --package sxng-xmem
        if ($LASTEXITCODE) { throw 'product build failed' }
    } finally { Pop-Location }

    Push-Location -LiteralPath $PSScriptRoot
    try {
        & $cargoPath run --release --locked --target $target --config $patch -- $rustc $fixtureDir
        if ($LASTEXITCODE) { throw 'fixture generation failed' }
    } finally { Pop-Location }

    python -B (Join-Path $PSScriptRoot 'check.py') (Join-Path $engine "target/$target/release") $fixtureDir
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
} finally {
    $env:PATH = $inheritedPath
    foreach ($name in 'constants-32', 'constants-64', 'program-data-32', 'program-data-64', 'vertex', 'pixel', 'static-samplers') {
        [IO.File]::Delete((Join-Path $fixtureDir "$name.dxbc"))
    }
    [IO.Directory]::Delete($fixtureDir)
}
