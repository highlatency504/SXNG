param(
    [Parameter(Mandatory)] [string] $Archive,
    [Parameter(Mandatory)] [string] $BuildRoot,
    [Parameter(Mandatory)] [string] $VcVars64,
    [Parameter(Mandatory)] [string] $MsysBash,
    [ValidateRange(1, 16)] [int] $Jobs = 4
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$version = '8.1.4'
$sourceHash = '8155BDAF6640BFCEC206D543A152832D1737A225EB64EDF7D9E4F912F0F04BAC'
$archivePath = (Resolve-Path -LiteralPath $Archive).Path
$vcVarsPath = (Resolve-Path -LiteralPath $VcVars64).Path
$bashPath = (Resolve-Path -LiteralPath $MsysBash).Path
$build = [IO.Path]::GetFullPath($BuildRoot)
$product = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../../../..')))
if ($build -eq $product -or $build.StartsWith($product + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'BuildRoot must be outside the product checkout.'
}
$ancestor = $build
while ($ancestor) {
    if (Test-Path -LiteralPath (Join-Path $ancestor '.git')) {
        throw 'BuildRoot must be outside Git checkouts.'
    }
    $parent = [IO.Directory]::GetParent($ancestor)
    $ancestor = if ($parent) { $parent.FullName } else { $null }
}
if ($build -match '[\s%!]') {
    throw 'BuildRoot must not contain whitespace or batch expansion characters.'
}
foreach ($path in @($vcVarsPath, $bashPath, $PSScriptRoot)) {
    if ($path -match '[\r\n%!]') { throw 'Unsupported toolchain or source path.' }
}
if ((Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash -ne $sourceHash) {
    throw 'FFmpeg source archive does not match the pinned, signature-verified release.'
}
if (Test-Path -LiteralPath $build) {
    throw 'Use a new BuildRoot; the script never overwrites an existing build.'
}

New-Item -ItemType Directory -Path $build | Out-Null
& tar.exe -xf $archivePath -C $build
if ($LASTEXITCODE -ne 0) { throw 'Extracting FFmpeg failed.' }
$source = Join-Path $build "ffmpeg-$version"
if ((Get-Content -LiteralPath (Join-Path $source 'VERSION') -Raw).Trim() -ne $version) {
    throw 'FFmpeg release version mismatch.'
}
foreach ($name in @('msvc-cl.sh', 'build-ffmpeg.sh')) {
    $script = Get-Content -LiteralPath (Join-Path $PSScriptRoot $name) -Raw
    [IO.File]::WriteAllText((Join-Path $build $name), $script.Replace("`r`n", "`n"), [Text.UTF8Encoding]::new($false))
}
$compile = Join-Path $build 'ffmpeg-compile'
$runtime = Join-Path $build 'runtime'
New-Item -ItemType Directory -Path $compile, $runtime | Out-Null
$ffmpegBatch = Join-Path $build 'build-ffmpeg.cmd'
@"
@echo off
call "$vcVarsPath"
if errorlevel 1 exit /b 1
set "MSYS2_PATH_TYPE=inherit"
cd /d "%~dp0ffmpeg-compile"
"$bashPath" --noprofile --norc ../build-ffmpeg.sh $Jobs
exit /b %errorlevel%
"@ | Set-Content -LiteralPath $ffmpegBatch -Encoding ascii
& cmd.exe /d /c $ffmpegBatch
if ($LASTEXITCODE -ne 0) { throw 'FFmpeg shared build failed.' }

$config = Get-Content -LiteralPath (Join-Path $compile 'config.h') -Raw
$components = Get-Content -LiteralPath (Join-Path $compile 'config_components.h') -Raw
foreach ($setting in @('ARCH_X86_64 1', 'CONFIG_GPL 0', 'CONFIG_NONFREE 0', 'CONFIG_VERSION3 0')) {
    if ($config -notmatch ('(?m)^#define ' + [regex]::Escape($setting) + '\s*$')) {
        throw "Unexpected FFmpeg configuration: $setting"
    }
}
if ($components -notmatch '(?m)^#define CONFIG_XMA2_DECODER 1\s*$') { throw 'XMA2 decoder is not enabled.' }

$ffmpeg = Join-Path $build 'ffmpeg-install'
foreach ($name in @('avcodec-62.dll', 'avutil-60.dll')) {
    Copy-Item -LiteralPath (Join-Path $ffmpeg "bin/$name") -Destination $runtime
}
$pluginBatch = Join-Path $runtime 'build-plugin.cmd'
@"
@echo off
call "$vcVarsPath"
if errorlevel 1 exit /b 1
cd /d "%~dp0"
cl.exe /nologo /std:c17 /O2 /W4 /WX /MT /LD /DSXNG_XMA_CODEC_BUILD /external:W0 /external:I"$ffmpeg\include" "$PSScriptRoot\sxng_xma_codec.c" /link /out:sxng-xma-codec.dll /libpath:"$ffmpeg\bin" avcodec.lib avutil.lib
exit /b %errorlevel%
"@ | Set-Content -LiteralPath $pluginBatch -Encoding ascii
& cmd.exe /d /c $pluginBatch
if ($LASTEXITCODE -ne 0) { throw 'XMA codec plugin build failed.' }

$notices = Join-Path $runtime 'ffmpeg-notices'
New-Item -ItemType Directory -Path $notices | Out-Null
foreach ($name in @('COPYING.LGPLv2.1', 'LICENSE.md')) {
    Copy-Item -LiteralPath (Join-Path $source $name) -Destination $notices
}
foreach ($name in @('build-ffmpeg.sh', 'msvc-cl.sh')) {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $notices
}
@"
FFmpeg release: $version
Source archive: https://ffmpeg.org/releases/ffmpeg-$version.tar.xz
SHA-256: $sourceHash
Release signing key fingerprint: FCF986EA15E6E293A5644F10B4322F04D67658D8
LGPL version 2.1 or later; source archive unmodified.
See build-ffmpeg.sh for the reproducible configure command and msvc-cl.sh for the localized compiler probe adapter.
"@ | Set-Content -LiteralPath (Join-Path $notices 'source-and-build.txt') -Encoding utf8
Get-FileHash -LiteralPath (Join-Path $runtime 'sxng-xma-codec.dll'), (Join-Path $runtime 'avcodec-62.dll'), (Join-Path $runtime 'avutil-60.dll') -Algorithm SHA256
