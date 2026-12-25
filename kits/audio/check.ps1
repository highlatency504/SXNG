param(
    [Parameter(Mandatory)]
    [string]$DllDirectory,
    [string]$SxngRoot = (Join-Path $PSScriptRoot '../../../SXNG'),
    [switch]$Benchmark,
    [switch]$RequireCodec
)

$ErrorActionPreference = 'Stop'
$directory = (Resolve-Path -LiteralPath $DllDirectory).Path
$acphal = Join-Path $directory 'acphal.dll'
$chad = Join-Path $directory 'chad.dll'
$xapu = Join-Path $directory 'xapu.dll'
foreach ($dll in @($acphal, $chad, $xapu)) {
    if (-not (Test-Path -LiteralPath $dll -PathType Leaf)) {
        throw "Missing audio adapter: $dll"
    }
}

$acphalArguments = @((Join-Path $PSScriptRoot 'acphal/check.py'), $acphal)
if ($RequireCodec) { $acphalArguments += '--require-codec' }
python -B @acphalArguments
if ($LASTEXITCODE -ne 0) { throw 'ACP HAL verification failed' }
python -B (Join-Path $PSScriptRoot 'acphal/check.py') $acphal --large-heap
if ($LASTEXITCODE -ne 0) { throw 'ACP HAL large heap verification failed' }

$dspArguments = @((Join-Path $PSScriptRoot 'chad/check.py'), $chad)
if ($Benchmark) { $dspArguments += '--benchmark' }
python -B @dspArguments
if ($LASTEXITCODE -ne 0) { throw 'DSP verification failed' }

& (Join-Path $PSScriptRoot 'xapu/check.ps1') -XapuDll $xapu
if ($LASTEXITCODE -ne 0) { throw 'XApu verification failed' }

& (Join-Path $PSScriptRoot 'xma/check.ps1') -SxngRoot $SxngRoot
if ($LASTEXITCODE -ne 0) { throw 'XMA context verification failed' }
