param(
    [Parameter(Mandatory)]
    [string]$DllDirectory,
    [switch]$Benchmark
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

python -B (Join-Path $PSScriptRoot 'acphal/check.py') $acphal
if ($LASTEXITCODE -ne 0) { throw 'ACP HAL verification failed' }

$dspArguments = @((Join-Path $PSScriptRoot 'chad/check.py'), $chad)
if ($Benchmark) { $dspArguments += '--benchmark' }
python -B @dspArguments
if ($LASTEXITCODE -ne 0) { throw 'DSP verification failed' }

& (Join-Path $PSScriptRoot 'xapu/check.ps1') -XapuDll $xapu
if ($LASTEXITCODE -ne 0) { throw 'XApu verification failed' }
