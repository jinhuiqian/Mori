#Requires -Version 7.2
# Local checksums by default. Windows trust checks may contact a certificate authority.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [ValidatePattern('^[a-fA-F0-9]{64}$')][string]$ExpectedChecksumHash,
    [ValidatePattern('^[a-fA-F0-9]{40}$')][string]$ExpectedCommit,
    [switch]$VerifySignatures,[switch]$UnsignedWindows,[string]$WindowsThumbprint,[string]$AndroidCertificateSha256
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/package-integrity.ps1"
if($VerifySignatures -or $UnsignedWindows -or $WindowsThumbprint -or $AndroidCertificateSha256){
    . "$PSScriptRoot/project-config.ps1"
    . "$PSScriptRoot/signing.ps1"
    . "$PSScriptRoot/distribution.ps1"
    if($UnsignedWindows -and $VerifySignatures){throw 'Use -UnsignedWindows only when Windows has no publisher signature.'}
    $index=Test-MoriDistribution -Directory $Directory -WindowsThumbprint $WindowsThumbprint -UnsignedWindows:$UnsignedWindows `
        -AndroidCertificateSha256 $AndroidCertificateSha256 -ExpectedCommit $ExpectedCommit -ExpectedChecksumHash $ExpectedChecksumHash
    if($UnsignedWindows){
        Write-Output 'Windows is unsigned. Verified the trusted digest, file manifest and version.'
        if('android' -in $index.packages.platform){Write-Output 'Android signing identity verified.'}
    }else{Write-Output 'Verified platform signatures against the supplied publisher identities.'}
}else{
    $index=Test-MoriChecksums $Directory $ExpectedCommit $ExpectedChecksumHash
    Write-Output 'No signature checks requested.'
}
foreach($item in $index.packages){Write-Output "Verified $($index.channel): $($item.file) ($($item.bytes) bytes)"}
if(!$ExpectedChecksumHash){Write-Output 'No independent SHA256SUMS digest supplied. File checksums alone do not prove origin.'}
