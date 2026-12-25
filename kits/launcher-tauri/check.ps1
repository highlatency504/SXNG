param(
    [Parameter(Mandatory = $true)][string]$ProductRoot,
    [string]$EngineRunner
)
$ErrorActionPreference = 'Stop'
$launcher = Join-Path (Resolve-Path $ProductRoot) 'UI/SXNG.Tauri'
$target = Join-Path $launcher 'target/debug'
$actualRunner = if ($EngineRunner) { (Resolve-Path -LiteralPath $EngineRunner).Path }
$toolchain = '+1.98.1'
$runner = Join-Path $PSScriptRoot 'target/check-runner.exe'
$check = Join-Path $PSScriptRoot 'target/check.exe'
New-Item -ItemType Directory -Force (Split-Path $runner) | Out-Null
Push-Location $launcher
try {
    & cargo $toolchain build --locked -p sxng-launcher-core
    if ($LASTEXITCODE) { throw 'Launcher core build failed.' }
    & rustc $toolchain --edition=2024 --crate-name sxng_launcher_check_runner (Join-Path $PSScriptRoot 'check-runner.rs') -o $runner
    if ($LASTEXITCODE) { throw 'Runner fixture build failed.' }
    $arguments = @(
        $toolchain, '--edition=2024', '--test', (Join-Path $PSScriptRoot 'check.rs'),
        '--extern', "sxng_launcher_core=$(Join-Path $target 'libsxng_launcher_core.rlib')",
        '-L', "dependency=$(Join-Path $target 'deps')", '-o', $check
    )
    & rustc @arguments
    if ($LASTEXITCODE) { throw 'Launcher checks build failed.' }
    $previous = $env:SXNG_TEST_RUNNER
    try {
        $env:SXNG_TEST_RUNNER = $runner
        & $check
        if ($LASTEXITCODE) { throw 'Launcher checks failed.' }
    }
    finally { $env:SXNG_TEST_RUNNER = $previous }
    if ($actualRunner) {
        $engineCheck = Join-Path $PSScriptRoot 'target/check-engine.exe'
        & rustc $toolchain --edition=2024 (Join-Path $PSScriptRoot 'check-engine.rs') --extern "sxng_launcher_core=$(Join-Path $target 'libsxng_launcher_core.rlib')" -L "dependency=$(Join-Path $target 'deps')" -o $engineCheck
        if ($LASTEXITCODE) { throw 'Engine integration check build failed.' }
        $kitTarget = (Resolve-Path (Join-Path $PSScriptRoot 'target')).Path
        $run = Join-Path $kitTarget ([Guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path $run | Out-Null
        try {
            & python -B (Join-Path $PSScriptRoot 'build-engine-fixture.py') (Join-Path $run 'fixture')
            if ($LASTEXITCODE) { throw 'Native guest fixture build failed.' }
            & $engineCheck $actualRunner (Join-Path $run 'fixture/sample.exe') (Join-Path $run 'data')
            if ($LASTEXITCODE) { throw 'Engine integration check failed.' }
            $variant = $env:SXNG_LAB_VARIANT
            try {
                $env:SXNG_LAB_VARIANT = 'stall'
                foreach ($mode in 'cancel', 'abandon') {
                    $modeData = Join-Path $run "$mode-data"
                    & $engineCheck $actualRunner (Join-Path $run 'fixture/sample.exe') $modeData $mode
                    if ($LASTEXITCODE) { throw "Engine $mode check failed." }
                    $pidFile = Get-ChildItem (Join-Path $modeData 'installations') -Filter 'pid.bin' -Recurse -File | Select-Object -First 1
                    if (!$pidFile) { throw 'Guest process identity was not recorded.' }
                    $guestPid = [BitConverter]::ToUInt32([IO.File]::ReadAllBytes($pidFile.FullName), 0)
                    $guestProcess = Get-Process -Id $guestPid -ErrorAction SilentlyContinue
                    if ($guestProcess -and !$guestProcess.WaitForExit(3000)) { throw "Guest process survived $mode." }
                    $sessionLock = Get-ChildItem (Join-Path $modeData 'installations') -Filter 'session.lock' -Recurse -File | Select-Object -First 1
                    [IO.File]::Open($sessionLock.FullName, 'Open', 'ReadWrite', 'None').Dispose()
                    Write-Output "Actual engine runner: guest process reaped and installation released after $mode."
                }
            }
            finally { $env:SXNG_LAB_VARIANT = $variant }
        }
        finally {
            $resolved = (Resolve-Path -LiteralPath $run).Path
            if ((Split-Path -Parent $resolved) -eq $kitTarget) {
                Remove-Item -LiteralPath $resolved -Recurse -Force
            }
        }
    }
}
finally { Pop-Location }
