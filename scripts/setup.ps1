#Requires -Version 7.2
# Prepare a private project toolchain. Never installs, runs or signs Mori.
[CmdletBinding()]
param(
    [ValidateSet('all','windows','android')][string]$Target='all',
    [string]$AndroidSdk,
    [switch]$Offline,
    [switch]$Build
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/setup/download.ps1"
. "$PSScriptRoot/setup/rust.ps1"
. "$PSScriptRoot/setup/windows.ps1"
. "$PSScriptRoot/setup/android.ps1"

if(!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64'){
    throw 'Use PowerShell 7.2 or newer on Windows x64.'
}
if($AndroidSdk -and $Target -eq 'windows'){throw '-AndroidSdk requires -Target android or all.'}
if($AndroidSdk -and !(Test-MoriAndroidSdk $AndroidSdk)){
    throw "The selected Android SDK is incomplete: $AndroidSdk. See docs/development.md."
}
foreach($program in 'git.exe','curl.exe','tar.exe'){
    if(!(Get-Command $program -CommandType Application -ErrorAction SilentlyContinue)){
        throw "Missing $program. See README.md for host prerequisites."
    }
}
$pf=[Environment]::GetFolderPath('ProgramFilesX86')
$finder=Join-Path $pf 'Microsoft Visual Studio/Installer/vswhere.exe'
if(!(Test-Path $finder)){throw 'Install a licensed Visual Studio toolchain with Desktop development with C++. See docs/development.md.'}
$requires=@('Microsoft.VisualStudio.Component.VC.Tools.x86.x64')
if($Target -ne 'android'){$requires+='Microsoft.VisualStudio.Component.VC.CMake.Project'}
$vs=& $finder -latest -products '*' -requires @requires -property installationPath
if(!$vs -or !(Test-Path "$pf/Windows Kits/10/bin/*/x64/rc.exe") -or
    !(Test-Path "$pf/Windows Kits/10/Lib/*/um/x64/user32.lib")){
    throw 'Check the x64 C++ tools and Windows SDK. Windows builds also need CMake and Ninja. See docs/development.md.'
}
& "$PSScriptRoot/check-notices.ps1"
$toolsDir=Join-Path $root '.tools'
$guard=Join-Path $toolsDir 'setup.lock'
Assert-MoriToolPath $root $guard
[void][IO.Directory]::CreateDirectory($toolsDir)
$lock=[IO.File]::Open($guard,'OpenOrCreate','ReadWrite','None')
$original=@{}
try{
    foreach($key in 'PATH','CARGO_HOME','CARGO_TARGET_DIR','JAVA_HOME','ANDROID_HOME','ANDROID_SDK_ROOT','GRADLE_USER_HOME','ANDROID_USER_HOME'){
        $original[$key]=[Environment]::GetEnvironmentVariable($key,'Process')
    }
    $pins=Get-Content "$PSScriptRoot/setup/tools.json" -Raw | ConvertFrom-Json
    Initialize-MoriRust $root $pins.rust $Target -Offline:$Offline
    if($Target -ne 'android'){
        Initialize-MoriWindows $root $pins -Offline:$Offline
    }
    if($Target -ne 'windows'){
        Initialize-MoriAndroid $root $pins -AndroidSdk $AndroidSdk -Offline:$Offline
    }
    Write-Host "Ready for offline builds ($Target)."
    if($Build){
        & "$PSScriptRoot/build-native.ps1" -Target $Target
    }else{
        Write-Host "Build: ./scripts/build-native.ps1 -Target $Target"
    }
}finally{
    foreach($key in $original.Keys){
        $value=$original[$key] ?? [System.Management.Automation.Language.NullString]::Value
        [Environment]::SetEnvironmentVariable($key,$value,'Process')
    }
    $lock.Dispose()
}
