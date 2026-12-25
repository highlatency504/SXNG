param(
    [Parameter(Mandatory)]
    [string] $SxngRoot
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

function Assert-Workflow($Condition, [string] $Message) {
    if (-not $Condition) {
        throw $Message
    }
}

$source = (Resolve-Path -LiteralPath $SxngRoot).ProviderPath
$productScript = Join-Path $source 'dev.ps1'
Assert-Workflow (Test-Path -LiteralPath $productScript -PathType Leaf) "Missing $productScript"
$productScriptText = Get-Content -LiteralPath $productScript -Raw
$sharedLauncher = $productScriptText.Contains('UI/SXNG.Tauri/dev.ps1')
$launcherOutputs = if ($sharedLauncher) {
    'UI/SXNG.Tauri/target', 'UI/SXNG.Tauri/dist'
} else {
    'UI/SXNG.Launcher/bin', 'UI/SXNG.Launcher/obj', 'UI/SXNG.Library/bin', 'UI/SXNG.Library/obj'
}
$temp = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).ProviderPath
$runName = 'sxng-workflow-check-' + [guid]::NewGuid().ToString('N')
$run = (New-Item -ItemType Directory -Path (Join-Path $temp $runName)).FullName
$repo = Join-Path $run 'Product checkout'
$lab = Join-Path $run 'Separate lab'
$tools = Join-Path $run 'Fake tools'
$trace = Join-Path $run 'commands.log'
$shell = (Get-Command pwsh -CommandType Application | Select-Object -First 1).Source
$git = (Get-Command git -CommandType Application | Select-Object -First 1).Source
$envKeys = @('PATH', 'CARGO_TARGET_DIR', 'SXNG_ROOT', 'SXNG_LAB_ROOT', 'SXNG_WORKFLOW_CHECK_TRACE',
    'SXNG_WORKFLOW_CHECK_FAIL_BUILD', 'SXNG_WORKFLOW_CHECK_HOLD', 'SXNG_WORKFLOW_CHECK_READY',
    'SXNG_WORKFLOW_CHECK_CONTINUE')
$originalEnvironment = @{}
$junction = $null

function Invoke-WorkflowFixture([string] $Label, [string[]] $Arguments, [switch] $ExpectError) {
    [IO.File]::WriteAllText($trace, '')
    $scriptPath = Join-Path $repo 'dev.ps1'
    $output = @(& $shell -NoLogo -NoProfile -File $scriptPath @Arguments 2>&1)
    $result = $LASTEXITCODE
    Assert-Workflow (($result -ne 0) -eq [bool]$ExpectError) "$Label returned $result`n$($output -join "`n")"
    [pscustomobject]@{
        Output = ($output -join "`n")
        Calls  = @(Get-Content -LiteralPath $trace)
        ExitCode = $result
    }
}

function Write-LauncherOutput([string[]] $Folders) {
    foreach ($folder in $Folders) {
        New-Item -ItemType Directory -Force -Path $folder | Out-Null
        [IO.File]::WriteAllText((Join-Path $folder 'generated.txt'), 'output')
        [IO.File]::WriteAllText((Join-Path $folder 'CACHEDIR.TAG'), "Signature: 8a477f597d28d172789f06886806bc55`n")
    }
}

function Get-LauncherCall([string] $Action, [string] $Profile) {
    if ($sharedLauncher) { return '^launcher ' + $Action + ' ' + $Profile + ' ' + [regex]::Escape($lab) + '$' }
    '^dotnet --version'
    '^dotnet build (?=.*SXNG\.Launcher\.csproj)(?=.*SxngUsePrebuiltRunner=true)(?=.*SxngRunnerExe=.*[/\\]' + $Profile + '[/\\]sxng-runner\.exe)'
}

function Assert-WorkflowCalls($Result, [string[]] $Expected, [string] $Label) {
    Assert-Workflow ($Result.Calls.Count -eq $Expected.Count) "$Label unexpected calls: $($Result.Calls -join ' | ')"
    for ($index = 0; $index -lt $Expected.Count; $index++) {
        Assert-Workflow ($Result.Calls[$index] -match $Expected[$index]) "$Label unexpected command: $($Result.Calls[$index])"
    }
}

try {
    foreach ($key in $envKeys) {
        $originalEnvironment[$key] = [Environment]::GetEnvironmentVariable($key, 'Process')
    }
    New-Item -ItemType Directory -Path $repo,$lab,$tools | Out-Null
    Copy-Item -LiteralPath $productScript -Destination (Join-Path $repo 'dev.ps1')
    $commandStateKit = New-Item -ItemType Directory -Path (Join-Path $lab 'kits/command-state') -Force
    [IO.File]::WriteAllText((Join-Path $commandStateKit.FullName 'check.ps1'), @'
param([string] $SxngRoot)
Add-Content -LiteralPath $env:SXNG_WORKFLOW_CHECK_TRACE -Value ('command-state ' + $SxngRoot)
exit 0
'@)
    $folders = @(
        'Engine/target/x86_64-pc-windows-msvc/debug',
        'Engine/target/x86_64-pc-windows-msvc/release',
        '.github/scripts'
    ) + $launcherOutputs
    foreach ($dir in $folders) {
        New-Item -ItemType Directory -Force -Path (Join-Path $repo $dir) | Out-Null
    }
    @(
        'Engine/Cargo.toml',
        'Engine/Cargo.lock',
        'Engine/rust-toolchain.toml',
        '.github/scripts/roadmap.mjs',
        '.github/roadmap.json'
    ) | ForEach-Object { [IO.File]::WriteAllText((Join-Path $repo $_), 'fixture') }
    if ($sharedLauncher) {
        [IO.File]::WriteAllText((Join-Path $repo 'UI/SXNG.Tauri/dev.ps1'), @'
param([string] $Action, [string] $Profile, [string] $LabRoot)
Add-Content -LiteralPath $env:SXNG_WORKFLOW_CHECK_TRACE -Value "launcher $Action $Profile $LabRoot"
'@)
    }
    $engineTarget = Join-Path $repo 'Engine/target'
    $tag = Join-Path $engineTarget 'CACHEDIR.TAG'
    $cacheTag = 'Signature: 8a477f597d28d172789f06886806bc55'
    [IO.File]::WriteAllText($tag, $cacheTag + "`n")
    foreach ($profile in 'debug', 'release') {
        $runner = Join-Path $engineTarget "x86_64-pc-windows-msvc/$profile/sxng-runner.exe"
        [IO.File]::WriteAllText($runner, $profile)
    }
    $outputs = @($folders.Where({ $_ -like 'UI/*' }).ForEach({ Join-Path $repo $_ }))
    Write-LauncherOutput $outputs
    $protectedLabFile = Join-Path $lab 'preserve.txt'
    [IO.File]::WriteAllText($protectedLabFile, 'lab data')
    & $git -C $repo init --quiet --object-format=sha256 --initial-branch=work/workflow-fixture
    if ($LASTEXITCODE -ne 0) { throw 'git init failed' }
    & $git -C $lab init --quiet --object-format=sha256 --initial-branch=lab
    if ($LASTEXITCODE -ne 0) { throw 'lab git init failed' }
    [IO.File]::WriteAllText((Join-Path $repo '.gitignore'), "Engine/target/`n/UI/*/bin/`n/UI/*/obj/`n/UI/*/target/`n/UI/*/dist/`n")
    & $git -C $repo add -- .
    if ($LASTEXITCODE -ne 0) { throw 'git add failed' }
    & $git -C $repo -c "core.hooksPath=$tools" -c user.name='Workflow fixture' -c user.email='fixture@example.invalid' -c commit.gpgsign=false commit --quiet -m 'Workflow fixture'
    if ($LASTEXITCODE -ne 0) { throw 'git commit failed' }
    & $git -C $lab add -- preserve.txt
    if ($LASTEXITCODE -ne 0) { throw 'lab git add failed' }
    & $git -C $lab -c "core.hooksPath=$tools" -c user.name='Workflow fixture' -c user.email='fixture@example.invalid' -c commit.gpgsign=false commit --quiet -m 'Lab workflow fixture'
    if ($LASTEXITCODE -ne 0) { throw 'lab git commit failed' }

    $holdBuild = Join-Path $run 'hold.ps1'
    [IO.File]::WriteAllText($holdBuild, @'
[IO.File]::WriteAllText($env:SXNG_WORKFLOW_CHECK_READY, 'ready')
$deadline = [DateTime]::UtcNow.AddSeconds(15)
while (-not (Test-Path -LiteralPath $env:SXNG_WORKFLOW_CHECK_CONTINUE)) {
    if ([DateTime]::UtcNow -gt $deadline) { exit 38 }
    Start-Sleep -Milliseconds 50
}
'@)
    foreach ($tool in 'cargo', 'dotnet', 'node', 'python', 'rustup') {
        $stub = @"
@echo off
>> "%SXNG_WORKFLOW_CHECK_TRACE%" echo $tool %*
if /i "$tool %~1"=="cargo build" if defined SXNG_WORKFLOW_CHECK_FAIL_BUILD exit /b 37
if /i "$tool %~1"=="cargo build" if defined SXNG_WORKFLOW_CHECK_HOLD (
  "$shell" -NoLogo -NoProfile -File "%SXNG_WORKFLOW_CHECK_HOLD%"
  if errorlevel 1 exit /b 38
)
exit /b 0
"@
        [IO.File]::WriteAllText((Join-Path $tools "$tool.cmd"), $stub + [Environment]::NewLine)
    }
    $env:PATH = "$tools;$($originalEnvironment['PATH'])"
    $env:SXNG_LAB_ROOT = $lab
    $env:SXNG_WORKFLOW_CHECK_TRACE = $trace
    $env:SXNG_WORKFLOW_CHECK_FAIL_BUILD = $null
    $env:SXNG_WORKFLOW_CHECK_HOLD = $null
    $env:CARGO_TARGET_DIR = $null
    $env:SXNG_ROOT = $null

    Push-Location $lab
    try {
        $status = Invoke-WorkflowFixture 'status' @('status')
        Assert-WorkflowCalls $status @() 'status'
        Assert-Workflow ($status.Output -match 'workflow-fixture') 'status omitted current branch'
        Assert-Workflow ($status.Output -match 'sha256') 'status omitted object format'
        Assert-Workflow ($status.Output.Contains($lab)) 'status omitted configured lab'
        Assert-Workflow (Test-Path -LiteralPath $tag) 'status removed generated data'

        $verified = Invoke-WorkflowFixture 'verify Release' @('verify', '-Profile', 'Release', '-Suite', 'Graphics')
        $graphicsCalls = @(
            '^node --check .*roadmap\.mjs',
            '^node .*roadmap\.mjs.* validate',
            '^rustup show active-toolchain',
            '^cargo fmt --all -- --check',
            '^cargo build (?=.*--workspace)(?=.*--locked)(?=.*x86_64-pc-windows-msvc)(?=.*--release)',
            '^cargo clippy (?=.*--workspace)(?=.*--locked)(?=.*x86_64-pc-windows-msvc)(?=.*--release)(?=.*-D warnings)'
            Get-LauncherCall 'verify' 'Release'
            '^python -B .*check_abi\.py.*[/\\]release',
            '^python -B .*check_device\.py.*[/\\]release',
            '^python -B .*check_descriptors\.py.*[/\\]release',
            '^python -B .*check_gpu_copy\.py.*[/\\]release',
            '^python -B .*check_views\.py.*[/\\]release'
        )
        if ($productScriptText.Contains("'check_gpu_readback'")) {
            $graphicsCalls += '^python -B .*check_gpu_readback\.py.*[/\\]release'
        }
        $graphicsCalls += '^python -B .*check_xmem\.py.*[/\\]release[/\\]xmem\.dll'
        Assert-WorkflowCalls $verified $graphicsCalls 'verify Release'

        if ($productScriptText.Contains("'CommandState'")) {
            $state = Invoke-WorkflowFixture 'verify CommandState' @('verify', '-Area', 'Engine', '-Profile', 'Release', '-Suite', 'CommandState')
            Assert-WorkflowCalls $state @(
                '^node --check .*roadmap\.mjs',
                '^node .*roadmap\.mjs.* validate',
                '^rustup show active-toolchain',
                '^cargo fmt --all -- --check',
                '^cargo build (?=.*--workspace)(?=.*--locked)(?=.*--release)',
                '^cargo clippy (?=.*--workspace)(?=.*--locked)(?=.*--release)(?=.*-D warnings)',
                ('^command-state ' + [regex]::Escape($repo) + '$')
            ) 'verify CommandState'
        }

        $built = Invoke-WorkflowFixture 'build Debug' @('build', '-Profile', 'Debug')
        Assert-WorkflowCalls $built @(
            '^rustup show active-toolchain',
            '^cargo build (?=.*--workspace)(?=.*--locked)(?=.*x86_64-pc-windows-msvc)'
            Get-LauncherCall 'build' 'Debug'
        ) 'build Debug'
        Assert-Workflow ($built.Calls[1] -notmatch '--release') 'Debug passed --release to Cargo'

        $env:SXNG_WORKFLOW_CHECK_FAIL_BUILD = '1'
        $failure = Invoke-WorkflowFixture 'build failure' @('build') -ExpectError
        $env:SXNG_WORKFLOW_CHECK_FAIL_BUILD = $null
        Assert-WorkflowCalls $failure @('^rustup show active-toolchain', '^cargo build ') 'build failure'

        $env:SXNG_WORKFLOW_CHECK_HOLD = $holdBuild
        $env:SXNG_WORKFLOW_CHECK_READY = Join-Path $run 'build-ready'
        $env:SXNG_WORKFLOW_CHECK_CONTINUE = Join-Path $run 'build-continue'
        $scriptPath = Join-Path $repo 'dev.ps1'
        $background = Start-Process -FilePath $shell -ArgumentList @(
            '-NoLogo', '-NoProfile', '-File', ('"{0}"' -f $scriptPath), 'build', '-Area', 'Engine'
        ) -RedirectStandardOutput (Join-Path $run 'background.out') `
            -RedirectStandardError (Join-Path $run 'background.err') -WindowStyle Hidden -PassThru
        try {
            $deadline = [DateTime]::UtcNow.AddSeconds(8)
            while (-not (Test-Path -LiteralPath $env:SXNG_WORKFLOW_CHECK_READY)) {
                if ($background.HasExited -or [DateTime]::UtcNow -gt $deadline) {
                    $errorText = Get-Content -LiteralPath (Join-Path $run 'background.err') -Raw
                    throw "Background build did not reach Cargo: $errorText"
                }
                Start-Sleep -Milliseconds 50
            }
            $blocked = Invoke-WorkflowFixture 'clean during build' @('clean', '-Area', 'Engine', '-Apply') -ExpectError
            Assert-Workflow ($blocked.ExitCode -eq 3) "Lock contention should return 3, received $($blocked.ExitCode)"
            Assert-WorkflowCalls $blocked @() 'clean during build'
            Assert-Workflow (Test-Path -LiteralPath $tag) 'concurrent clean removed a running build'
        } finally {
            [IO.File]::WriteAllText($env:SXNG_WORKFLOW_CHECK_CONTINUE, 'continue')
            $env:SXNG_WORKFLOW_CHECK_HOLD = $null
            if (-not $background.WaitForExit(5000)) {
                $background.Kill($true)
                $background.WaitForExit()
                throw 'Fixture build did not exit after unlocking'
            }
            $code = $background.ExitCode
            $background.Dispose()
            Assert-Workflow ($code -eq 0) "Background build returned $code"
        }

        $plan = Invoke-WorkflowFixture 'clean plan Engine' @('clean', '-Area', 'Engine')
        Assert-WorkflowCalls $plan @() 'clean plan Engine'
        Assert-Workflow ($plan.Output -match 'Engine[/\\]target') 'clean plan omitted Engine/target'
        Assert-Workflow ($plan.Output -notmatch 'UI[/\\]SXNG\.') 'Engine plan included launcher outputs'
        Assert-Workflow (Test-Path -LiteralPath $tag) 'clean plan removed generated data'

        [IO.File]::WriteAllText($tag, 'invalid cache tag')
        $null = Invoke-WorkflowFixture 'clean unmarked cache' @('clean', '-Area', 'Engine', '-Apply') -ExpectError
        Assert-Workflow (Test-Path -LiteralPath $tag) 'clean removed an unmarked cache'
        [IO.File]::WriteAllText($tag, $cacheTag + "`n")

        $junction = Join-Path $engineTarget 'foreign'
        New-Item -ItemType Junction -Path $junction -Target $lab | Out-Null
        $null = Invoke-WorkflowFixture 'clean junction' @('clean', '-Area', 'Engine', '-Apply') -ExpectError
        Assert-Workflow (Test-Path -LiteralPath $junction) 'clean traversed or removed a junction'
        Assert-Workflow (Test-Path -LiteralPath $protectedLabFile) 'clean removed lab data through a junction'
        Remove-Item -LiteralPath $junction
        $junction = $null

        $null = Invoke-WorkflowFixture 'clean apply Engine' @('clean', '-Area', 'Engine', '-Apply')
        Assert-Workflow (-not (Test-Path -LiteralPath $engineTarget)) 'clean kept Engine/target'
        foreach ($folder in $outputs) {
            Assert-Workflow (Test-Path -LiteralPath $folder) 'clean Engine removed a launcher output'
        }

        New-Item -ItemType Directory -Path $engineTarget | Out-Null
        [IO.File]::WriteAllText($tag, $cacheTag + "`n")
        $null = Invoke-WorkflowFixture 'clean apply Launcher' @('clean', '-Area', 'Launcher', '-Apply')
        Assert-Workflow (Test-Path -LiteralPath $tag) 'clean Launcher removed the Cargo cache'
        foreach ($folder in $outputs) {
            Assert-Workflow (-not (Test-Path -LiteralPath $folder)) "clean kept $folder"
        }
        Write-LauncherOutput $outputs

        $null = Invoke-WorkflowFixture 'clean apply All' @('clean', '-Area', 'All', '-Apply')
        foreach ($folder in @($engineTarget) + $outputs) {
            Assert-Workflow (-not (Test-Path -LiteralPath $folder)) "clean All kept $folder"
        }
        Assert-Workflow ((Get-Content -LiteralPath $protectedLabFile -Raw) -eq 'lab data') 'clean wrote to the lab'
        Assert-Workflow (@(& $git -C $repo status --porcelain).Count -eq 0) 'workflow modified tracked files'
    } finally {
        Pop-Location
    }
    'PASS workflow status, verify, build, failure and clean boundaries'
} finally {
    foreach ($key in $originalEnvironment.Keys) {
        [Environment]::SetEnvironmentVariable($key, $originalEnvironment[$key], 'Process')
    }
    if ($junction -and (Test-Path -LiteralPath $junction)) {
        Remove-Item -LiteralPath $junction
    }
    $directory = Get-Item -LiteralPath $run
    if ($directory.Name -cne $runName -or $directory.Parent.FullName -cne $temp.TrimEnd('\', '/') -or
        ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unexpected fixture path $run"
    }
    Remove-Item -LiteralPath $directory.FullName -Recurse -Force
}
