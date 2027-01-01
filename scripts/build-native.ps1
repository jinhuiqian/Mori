# Assemble local, unsigned native candidates. This script never signs, starts,
# installs or publishes either application. It never copies an installed app.
[CmdletBinding()]
param([ValidateSet('all','windows','android')][string]$Target='all')
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
& "$PSScriptRoot/check-notices.ps1"
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/native-package.ps1"
$versions=Get-MoriVersions
$startCommit=Get-MoriCleanRevision $root
$dir=New-MoriCandidateDirectory -Root $root
if($Target -ne 'android'){
    & "$PSScriptRoot/build-rust-windows.ps1" -Desktop -Optimized -Offline
    New-MoriWindowsPackage -Root $root -Directory $dir -Version $versions.windows
}
if($Target -ne 'windows'){
    Invoke-MoriAndroidBuild -Root $root -Version $versions.android
    New-MoriAndroidPackage -Root $root -Directory $dir -Version $versions.android
}
if((Get-MoriCleanRevision $root) -cne $startCommit){
    throw 'Source changed while building. Rebuild the candidate before signing.'
}
Write-MoriChecksums $dir $versions $Target
Write-Output "Native candidate: $dir"
