# Build the KSS VST3 worker on Windows (MSVC, audio-only build; X11 editor unsupported).
#
# Usage (Developer PowerShell for VS or after ilammy/msvc-dev-cmd):
#   pwsh native/vst3-worker/build-windows.ps1
#   pwsh native/vst3-worker/build-windows.ps1 -Out path\to\kss-vst3-worker.exe
#
# Requirements: Visual Studio MSVC (cl.exe), git, network on first run.
# The VST3 SDK is fetched at the pinned commit into native/vst3-worker/.sdk/vst3sdk
# (git-ignored) unless KSS_VST3_SDK_DIR points at an existing checkout.
# No X11 headers/libraries are needed on Windows; OPEN_EDITOR returns an explicit error.
param(
    [string]$Out = (Join-Path $PSScriptRoot "kss-vst3-worker.exe"),
    [string]$SdkDir = $env:KSS_VST3_SDK_DIR
)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot
$SdkRepo = "https://github.com/steinbergmedia/vst3sdk.git"
$SdkCommit = "3cdf9ca5d1f5b1b21e0a86832aa4abe55607bd96"
$BaseCommit = "fcf9da0bd27a16f7f03773a3a39822f28f5c8477"
$PlugCommit = "4f547e8e102b47de4a8b8aaf343c73b700786372"
$PubSdkCommit = "586dc5e6c8012c3e4b01c79389375cbe96bdb1da"

if ([string]::IsNullOrEmpty($SdkDir)) {
    $SdkDir = Join-Path $Root ".sdk\vst3sdk"
}

function Run-Checked {
    param([string]$Exe, [string[]]$Arguments)
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "command failed ($LASTEXITCODE): $Exe $($Arguments -join ' ')"
    }
}

$needFetch = -not (Test-Path (Join-Path $SdkDir "public.sdk\source\vst\hosting\module_win32.cpp"))
if ($needFetch) {
    if (-not (Test-Path (Join-Path $SdkDir ".git"))) {
        Run-Checked "git" @("clone", $SdkRepo, $SdkDir)
    }
    Run-Checked "git" @("-C", $SdkDir, "checkout", "--detach", $SdkCommit)
    Run-Checked "git" @("-C", $SdkDir, "submodule", "update", "--init", "--depth", "1", "base", "pluginterfaces", "public.sdk")
    $gotBase = (& git -C (Join-Path $SdkDir "base") rev-parse HEAD).Trim()
    $gotPlug = (& git -C (Join-Path $SdkDir "pluginterfaces") rev-parse HEAD).Trim()
    $gotPub = (& git -C (Join-Path $SdkDir "public.sdk") rev-parse HEAD).Trim()
    if ($gotBase -ne $BaseCommit -or $gotPlug -ne $PlugCommit -or $gotPub -ne $PubSdkCommit) {
        throw "VST3 SDK submodule commit mismatch: base=$gotBase pluginterfaces=$gotPlug public.sdk=$gotPub"
    }
}

$Cl = Get-Command cl.exe -ErrorAction SilentlyContinue
if (-not $Cl) {
    throw "cl.exe not found in PATH. Run from a Developer PowerShell for Visual Studio (or use ilammy/msvc-dev-cmd) so MSVC is available."
}

$SourceRoot = $SdkDir
$ObjDir = Join-Path $Root ".sdk\obj"
New-Item -ItemType Directory -Force -Path $ObjDir | Out-Null

$Sources = @(
    (Join-Path $Root "src\kss_vst3_worker.cpp"),
    (Join-Path $SourceRoot "base\source\fobject.cpp"),
    (Join-Path $SourceRoot "base\source\fstring.cpp"),
    (Join-Path $SourceRoot "base\source\baseiids.cpp"),
    (Join-Path $SourceRoot "base\source\fdebug.cpp"),
    (Join-Path $SourceRoot "base\source\fbuffer.cpp"),
    (Join-Path $SourceRoot "base\source\updatehandler.cpp"),
    (Join-Path $SourceRoot "base\thread\source\flock.cpp"),
    (Join-Path $SourceRoot "pluginterfaces\base\funknown.cpp"),
    (Join-Path $SourceRoot "pluginterfaces\base\coreiids.cpp"),
    (Join-Path $SourceRoot "pluginterfaces\base\ustring.cpp"),
    (Join-Path $SourceRoot "pluginterfaces\base\conststringtable.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\module.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\module_win32.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\plugprovider.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\hostclasses.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\connectionproxy.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\eventlist.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\parameterchanges.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\hosting\pluginterfacesupport.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\common\commonstringconvert.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\common\threadchecker_win32.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\utility\stringconvert.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\vst\vstinitiids.cpp"),
    (Join-Path $SourceRoot "public.sdk\source\common\commoniids.cpp")
)

$ClArgs = @(
    "/nologo", "/std:c++17", "/O2", "/EHsc", "/W3", "/utf-8",
    "/DRELEASE=1", "/DNDEBUG", "/DSMTG_OS_WINDOWS=1", "/D_CRT_SECURE_NO_WARNINGS",
    "/I$SourceRoot", "/I$SourceRoot\base", "/I$SourceRoot\public.sdk", "/I$SourceRoot\pluginterfaces",
    "/Fo$ObjDir\",
    "/Fe:$Out"
) + $Sources + @(
    "shell32.lib", "ole32.lib", "oleaut32.lib", "user32.lib", "advapi32.lib"
)

& $Cl @ClArgs
if ($LASTEXITCODE -ne 0) {
    throw "MSVC build failed ($LASTEXITCODE)"
}
if (-not (Test-Path $Out)) {
    throw "build did not produce $Out"
}
Write-Host "built: $Out"
