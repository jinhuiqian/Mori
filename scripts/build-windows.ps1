[CmdletBinding()]
param([switch]$NoStart,[switch]$StageOnly,[string]$CandidateDirectory='')
$ErrorActionPreference='Stop'
if(!$StageOnly){
    & "$PSScriptRoot/release.ps1" -Target windows -NoStart:$NoStart
    return
}
$root=Split-Path $PSScriptRoot -Parent
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/native-package.ps1"
Import-Module "$PSScriptRoot/release-core.psm1" -Force
if(!$CandidateDirectory){$CandidateDirectory=New-MoriCandidateDirectory -Root $root}
Assert-ReleasePath $root $CandidateDirectory
& "$PSScriptRoot/build-rust-windows.ps1" -Desktop -Optimized -Offline
New-MoriWindowsPackage -Root $root -Directory $CandidateDirectory -Version (Get-MoriVersions).windows
