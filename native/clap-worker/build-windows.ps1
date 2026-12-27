# Build the KSS CLAP worker on Windows (MSVC; no CMake needed).
#
# Usage (Developer PowerShell for VS or after ilammy/msvc-dev-cmd):
#   pwsh native/clap-worker/build-windows.ps1
#   pwsh native/clap-worker/build-windows.ps1 -Out path\to\kss-clap-worker.exe
#
# The source uses LoadLibraryA/GetProcAddress on Windows (no libdl/X11).
param(
    [string]$Out = (Join-Path $PSScriptRoot "kss-clap-worker.exe")
)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot
$Cl = Get-Command cl.exe -ErrorAction SilentlyContinue
if (-not $Cl) {
    throw "cl.exe not found in PATH. Run from a Developer PowerShell for Visual Studio (or use ilammy/msvc-dev-cmd) so MSVC is available."
}
$ObjDir = Join-Path $Root ".sdk\obj"
New-Item -ItemType Directory -Force -Path $ObjDir | Out-Null

& cl.exe /nologo /std:c++17 /O2 /EHsc /W3 /utf-8 `
    "/I$Root\vendor" "/Fo$ObjDir\" "/Fe:$Out" `
    (Join-Path $Root "src\kss_clap_worker.cpp")
if ($LASTEXITCODE -ne 0) {
    throw "MSVC build failed ($LASTEXITCODE)"
}
if (-not (Test-Path $Out)) {
    throw "build did not produce $Out"
}
Write-Host "built: $Out"
