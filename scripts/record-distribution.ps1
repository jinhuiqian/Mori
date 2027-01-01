#Requires -Version 7.2
# Local acknowledgement AFTER a release. Never publish, install, commit or push.
[CmdletBinding(SupportsShouldProcess,ConfirmImpact='High')]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}\z')][string]$ExpectedCommit,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}\z')][string]$ExpectedChecksumHash,
    [switch]$UnsignedWindows,[string]$WindowsThumbprint,[string]$PreviousWindowsThumbprint
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/package-integrity.ps1"
. "$PSScriptRoot/signing.ps1"
. "$PSScriptRoot/distribution.ps1"
. "$PSScriptRoot/release-line.ps1"
if($env:GITHUB_ACTIONS -eq 'true'){throw 'Record published releases locally.'}
$head=Get-MoriCleanRevision $root
if(!$head){throw 'Record a release from a clean checkout.'}
$line=Get-MoriReleaseLine
$versions=Get-MoriVersions
$index=Test-MoriDistribution -Directory $Directory -ExpectedCommit $ExpectedCommit `
    -ExpectedChecksumHash $ExpectedChecksumHash -WindowsThumbprint $WindowsThumbprint `
    -AndroidCertificateSha256 $line.androidCertificateSha256 -UnsignedWindows:$UnsignedWindows
if('windows' -in $index.packages.platform -and $line.windows.published -and $line.windows.published.signer -cne 'unsigned'){
    $old=if($PreviousWindowsThumbprint){$PreviousWindowsThumbprint}else{$WindowsThumbprint}
    if($old -ne $line.windows.published.signer){throw 'Unconfirmed Windows signer change.'}
}
$lineSigner=if($UnsignedWindows){'unsigned'}else{$WindowsThumbprint}
$updated=Update-MoriPublishedLine $line $index $ExpectedChecksumHash $lineSigner
Assert-MoriLineProgress $updated $versions $line
$names=$index.packages.file -join ', '
if(!$PSCmdlet.ShouldProcess($names,'Confirm these files were published and advance their release baselines')){return}
if((Get-MoriCleanRevision $root) -ne $head){throw 'Checkout changed. Start again.'}
$file=Join-Path $root 'release-line.json'
if((Get-Item -LiteralPath $file).Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Linked release record.'}
$temp=$file+'.'+[guid]::NewGuid().ToString('N')+'.tmp'
try {
    $text=($updated|ConvertTo-Json -Depth 6).Replace("`r`n","`n")+"`n"
    [IO.File]::WriteAllText($temp,$text,[Text.UTF8Encoding]::new($false))
    [IO.File]::Move($temp,$file,$true)
} finally {
    if([IO.File]::Exists($temp)){[IO.File]::Delete($temp)}
}
Write-Output "Recorded $names. Review and commit release-line.json before signing the next version."
