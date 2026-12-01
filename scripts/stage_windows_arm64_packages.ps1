# Run the same native ARM64 build and package checks in CI and release builds.
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$install = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.ARM64 -property installationPath
if (-not $install) { throw 'The runner lacks the Visual C++ ARM64 toolset' }
& (Join-Path $install 'Common7\Tools\Launch-VsDevShell.ps1') -Arch arm64 -HostArch arm64 -SkipAutomaticLocation
& bash scripts/stage_windows_arm64_packages.sh
