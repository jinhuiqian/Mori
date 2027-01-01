#Requires -Version 7.2
# Prepare a single unsigned artifact on a clean hosted runner. No network or signing.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidateSet('windows','android')][string]$Platform,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Commit
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
. "$PSScriptRoot/package-integrity.ps1"
. "$PSScriptRoot/project-config.ps1"
Import-Module "$PSScriptRoot/release-core.psm1" -Scope Local
$source=(Get-Item -LiteralPath $Directory).FullName
$dest=Join-Path $root 'artifacts/ci'
Assert-ReleasePath $root $source
Assert-ReleasePath $root $dest
if((Split-Path $source -Parent) -ne (Join-Path $root 'artifacts/native') -or (Test-Path -LiteralPath $dest)){
    throw 'A clean candidate and empty CI destination are required.'
}
$index=Test-MoriChecksums $source $Commit
$item=$index.packages[0]
$version=(Get-MoriVersions).$Platform
$build=if($Platform -eq 'windows'){$version.buildNumber}else{$version.versionCode}
if($index.channel -ne 'candidate' -or $index.packages.Count -ne 1 -or $item.platform -ne $Platform -or
    $item.versionName -ne $version.versionName -or $item.build -ne $build){
    throw 'The candidate must match the selected platform and version.'
}
$null=New-Item -ItemType Directory -Path $dest
foreach($name in @($item.file,'build.json','SHA256SUMS')){
    Copy-Item -LiteralPath (Join-Path $source $name) -Destination $dest -ErrorAction Stop
}
$checksum=(Get-FileHash -LiteralPath "$source/SHA256SUMS" -Algorithm SHA256).Hash
$null=Test-MoriChecksums $dest $Commit $checksum
& python "$PSScriptRoot/check-privacy.py" --packages-only --package "$dest/$($item.file)"
if($LASTEXITCODE){throw 'Candidate contains files or paths that require review.'}
$lines=@("### $($item.file)","", "Commit: $Commit", "", "Package SHA-256: $($item.sha256)", "", "SHA256SUMS SHA-256: $checksum")
if($env:GITHUB_STEP_SUMMARY){$lines | Add-Content -LiteralPath $env:GITHUB_STEP_SUMMARY -Encoding utf8}
$lines
