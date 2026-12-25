[CmdletBinding()]
param(
    [Parameter(Mandatory, Position = 0)]
    [ValidateSet('status', 'build', 'verify', 'clean')]
    [string] $Action,
    [ValidateSet('All', 'Engine', 'Launcher')]
    [string] $Area = 'All',
    [ValidateSet('Debug', 'Release')]
    [string] $Profile = 'Debug',
    [ValidateSet('Metadata', 'Library', 'Guest', 'State', 'Memory', 'CommandState', 'Graphics')]
    [string] $Suite,
    [switch] $Apply
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = $PSScriptRoot
$engine = Join-Path $root 'Engine'
$target = 'x86_64-pc-windows-msvc'
$targetDir = Join-Path $engine 'target'
$built = Join-Path $targetDir "$target/$($Profile.ToLowerInvariant())"
$launcher = Join-Path $root 'UI/SXNG.Launcher/SXNG.Launcher.csproj'
$lab = if ($env:SXNG_LAB_ROOT) {
    [IO.Path]::GetFullPath($env:SXNG_LAB_ROOT, $root)
} else {
    [IO.Path]::GetFullPath('../SXNG-Lab', $root)
}

function Find-Application([string] $Name) {
    $application = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($application) { return $application.Source }
    if ($Name -in 'cargo', 'rustup' -and $env:USERPROFILE) {
        $candidate = Join-Path $env:USERPROFILE ".cargo/bin/$Name.exe"
        if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
    }
}

function Invoke-Checked([string] $Name, [string[]] $Arguments, [string] $Directory = $root) {
    $application = Find-Application $Name
    if (!$application) { throw "Could not find $Name." }
    Write-Host ('> ' + $Name + ' ' + ($Arguments -join ' '))
    Push-Location -LiteralPath $Directory
    try {
        & $application @Arguments
        if ($LASTEXITCODE -ne 0) { throw "$Name exited with code $LASTEXITCODE." }
    } finally {
        Pop-Location
    }
}

function Show-Workspace {
    Invoke-Checked git @('--no-optional-locks', 'status', '--short', '--branch')
    Invoke-Checked git @('log', '-1', '--format=%h %s')
    Invoke-Checked git @('rev-parse', '--show-object-format')
    Invoke-Checked git @('worktree', 'list')
    if (Test-Path -LiteralPath (Join-Path $root 'docs/STATUS.md') -PathType Leaf) {
        Write-Output 'Project status: docs/STATUS.md'
    }
    Write-Output "Engine output [$Profile] $built"
    Write-Output "Lab $lab"
    if (Test-Path -LiteralPath (Join-Path $lab '.git')) {
        Invoke-Checked git @('--no-optional-locks', 'status', '--short', '--branch') $lab
        Invoke-Checked git @('log', '-1', '--format=%h %s') $lab
        Invoke-Checked git @('worktree', 'list') $lab
    }
    foreach ($name in 'rustup', 'cargo', 'dotnet', 'node', 'python') {
        $located = Find-Application $name
        if (!$located) { $located = 'unavailable' }
        Write-Output "$name $located"
    }
}

function Invoke-ProductBuild {
    $manifestExists = Test-Path -LiteralPath (Join-Path $engine 'Cargo.toml') -PathType Leaf
    if (!$manifestExists -and $Area -eq 'Engine') { throw 'Engine/Cargo.toml is missing.' }

    if ($manifestExists) {
        Invoke-Checked rustup @('show', 'active-toolchain') $engine
        $scope = if ($Area -eq 'Launcher') { @('--package', 'sxng-engine') } else { @('--workspace') }
        $options = @($scope) + @('--locked', '--target', $target, '--target-dir', $targetDir)
        if ($Profile -eq 'Release') { $options += '--release' }
        if ($Action -eq 'verify') {
            Invoke-Checked cargo @('fmt', '--all', '--', '--check') $engine
        }
        Invoke-Checked cargo (@('build') + $options) $engine
        if ($Action -eq 'verify') {
            Invoke-Checked cargo (@('clippy') + $options + @('--', '-D', 'warnings')) $engine
        }
    }

    if ($Area -ne 'Engine') {
        Invoke-Checked dotnet @('--version')
        $options = @('build', $launcher, '-p:Platform=x64', '-c', $Profile, '--nologo')
        if ($manifestExists) {
            $runner = Join-Path $built 'sxng-runner.exe'
            if (!(Test-Path -LiteralPath $runner -PathType Leaf)) { throw "Built runner is missing at $runner." }
            $options += @('-p:SxngUsePrebuiltRunner=true', "-p:SxngRunnerExe=$runner")
        }
        Invoke-Checked dotnet $options
    }
}

function Invoke-LabSuite {
    if ($Suite -eq 'Metadata') {
        $previousRoot = $env:SXNG_ROOT
        try {
            $env:SXNG_ROOT = $root
            Invoke-Checked node @('--test', (Join-Path $lab 'automation/roadmap.test.mjs'))
        } finally {
            $env:SXNG_ROOT = $previousRoot
        }
    } elseif ($Suite -eq 'Library') {
        $catalog = Join-Path $lab 'kits/library-catalog/LibraryCatalogCheck.csproj'
        Invoke-Checked dotnet @('run', '--project', $catalog, '-c', $Profile, "-p:SxngRoot=$root")
    } elseif ($Suite -eq 'Guest') {
        $runner = Join-Path $built 'sxng-runner.exe'
        foreach ($kit in 'pe-inspection', 'guest-execution') {
            Invoke-Checked python @('-B', (Join-Path $lab "kits/$kit/check.py"), $runner)
        }
    } elseif ($Suite -eq 'State') {
        $kit = Join-Path $lab 'kits/session-state/check.py'
        Invoke-Checked python @('-B', $kit, (Join-Path $built 'sxng-runner.exe'), '--engine', $engine)
    } elseif ($Suite -eq 'Memory') {
        $kit = Join-Path $lab 'kits/compat-abi/check_xmem.py'
        Invoke-Checked python @('-B', $kit, (Join-Path $built 'xmem.dll'))
    } elseif ($Suite -eq 'CommandState') {
        & (Join-Path $lab 'kits/command-state/check.ps1') -SxngRoot $root
        if ($LASTEXITCODE -ne 0) { throw 'Command state verification failed.' }
    } elseif ($Suite -eq 'Graphics') {
        $kit = Join-Path $lab 'kits/compat-abi'
        foreach ($check in 'check_abi', 'check_device', 'check_descriptors', 'check_gpu_copy', 'check_views', 'check_gpu_readback') {
            Invoke-Checked python @('-B', (Join-Path $kit "$check.py"), $built)
        }
        Invoke-Checked python @('-B', (Join-Path $kit 'check_xmem.py'), (Join-Path $built 'xmem.dll'))
    }
}

function Assert-RegularPath([IO.FileSystemInfo] $Item) {
    if ($Item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Reparse point in a cleanup path: $($Item.FullName)"
    }
}

function Measure-GeneratedTree([IO.DirectoryInfo] $Directory) {
    $bytes = 0L
    $pending = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
    $pending.Push($Directory)
    while ($pending.Count -gt 0) {
        foreach ($item in $pending.Pop().EnumerateFileSystemInfos()) {
            Assert-RegularPath $item
            if ($item -is [IO.DirectoryInfo]) {
                $pending.Push($item)
            } else {
                $bytes += $item.Length
            }
        }
    }
    return $bytes
}

function Clear-BuildOutputs {
    $paths = @()
    if ($Area -ne 'Launcher') { $paths += 'Engine/target' }
    if ($Area -ne 'Engine') {
        $paths += 'UI/SXNG.Launcher/bin', 'UI/SXNG.Launcher/obj', 'UI/SXNG.Library/bin', 'UI/SXNG.Library/obj'
    }
    $remove = @()
    foreach ($path in $paths) {
        $cursor = $root
        $entry = $null
        foreach ($part in $path.Split('/')) {
            $cursor = Join-Path $cursor $part
            $entry = Get-Item -LiteralPath $cursor -Force -ErrorAction SilentlyContinue
            if ($null -eq $entry) { break }
            Assert-RegularPath $entry
            if ($entry -isnot [IO.DirectoryInfo]) { throw "Expected a directory at $cursor." }
        }
        if ($null -eq $entry) { continue }
        if (Invoke-Checked git @('ls-files', '--', "$path/")) { throw "$path contains tracked files." }
        if ($path -eq 'Engine/target') {
            $marker = Get-Item -LiteralPath (Join-Path $cursor 'CACHEDIR.TAG') -Force -ErrorAction SilentlyContinue
            if (!$marker) { throw "Cargo marker is missing at $cursor." }
            Assert-RegularPath $marker
            if ((Get-Content -LiteralPath $marker.FullName -TotalCount 1) -cne 'Signature: 8a477f597d28d172789f06886806bc55') {
                throw "The Cargo marker at $cursor is invalid."
            }
        }
        $bytes = Measure-GeneratedTree $entry
        Write-Output "$path $bytes bytes"
        $remove += $entry
    }
    if ($Apply) {
        foreach ($entry in $remove) {
            Remove-Item -LiteralPath $entry.FullName -Recurse -Force
            Write-Output "Removed $($entry.FullName)"
        }
    }
}

if ($Apply -and $Action -ne 'clean') { throw '-Apply is supported only with clean.' }
if ($Suite -and $Action -ne 'verify') { throw '-Suite is supported only with verify.' }
if ($Suite -in 'Guest', 'State', 'Memory', 'CommandState', 'Graphics' -and $Area -eq 'Launcher') { throw 'The suite requires the full engine.' }
if ($Suite -and !(Test-Path -LiteralPath $lab -PathType Container)) { throw "Could not find the lab at $lab." }

if ($Action -eq 'status') {
    Show-Workspace
    return
}
if ($Action -eq 'clean' -and !$Apply) {
    Clear-BuildOutputs
    return
}

$gitDir = (Invoke-Checked git @('rev-parse', '--absolute-git-dir')).Trim().ToUpperInvariant()
$identity = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($gitDir)))
$mutex = [Threading.Mutex]::new($false, "SXNG-workflow-$identity")
$locked = $false
try {
    try {
        $locked = $mutex.WaitOne(0)
    } catch [Threading.AbandonedMutexException] {
        $locked = $true
    }
    if (!$locked) {
        Write-Warning 'This checkout is already building, verifying, or cleaning.'
        exit 3
    }
    if ($Action -eq 'clean') {
        Clear-BuildOutputs
    } else {
        if ($Action -eq 'verify') {
            Invoke-Checked node @('--check', '.github/scripts/roadmap.mjs')
            Invoke-Checked node @('.github/scripts/roadmap.mjs', 'validate')
        }
        Invoke-ProductBuild
        if ($Suite) { Invoke-LabSuite }
    }
} finally {
    if ($locked) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
