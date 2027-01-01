#Requires -Version 7.2
# Sign a verified, isolated candidate. Never install, launch or publish it.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [ValidateSet('windows','android','all')][string]$Target='all',
    [switch]$CheckOnly,[switch]$FirstRelease,[string[]]$PreviousDirectory,
    [switch]$UseLocalAndroidKey,[string]$AndroidKeyStore,[string]$AndroidAlias,[string]$AndroidCertificateSha256,
    [SecureString]$StorePassword,[SecureString]$KeyPassword,
    [switch]$UnsignedWindows,[string]$WindowsThumbprint,[string]$PreviousWindowsThumbprint,[string]$TimestampUrl
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
Import-Module "$PSScriptRoot/release-core.psm1" -Force
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/native-package.ps1"
. "$PSScriptRoot/signing.ps1"
. "$PSScriptRoot/distribution.ps1"
. "$PSScriptRoot/release-line.ps1"
$line=Get-MoriReleaseLine
$versions=Get-MoriVersions
$android=$Target -ne 'windows'
$windows=$Target -ne 'android'
if($UnsignedWindows -and (!$windows -or $WindowsThumbprint -or $PreviousWindowsThumbprint -or $TimestampUrl)){
    throw 'Unsigned Windows packaging cannot be combined with certificate parameters or an Android-only target.'
}
$lineSigner=if($UnsignedWindows){'unsigned'}else{$WindowsThumbprint}
if($UseLocalAndroidKey -and (!$android -or $AndroidKeyStore -or $AndroidAlias -or $StorePassword -or $KeyPassword)){
    throw 'Select either the local Android key or an explicit keystore.'
}
if($android -and !$AndroidCertificateSha256){$AndroidCertificateSha256=$line.androidCertificateSha256}
if($UseLocalAndroidKey){
    . "$PSScriptRoot/android-vault.ps1"
    $vault=(Get-MoriKeyLocations).Active
    $AndroidKeyStore=Join-Path $vault 'release.p12'
    $AndroidAlias='mori-release'
}
$inputDir=(Get-Item -LiteralPath $Directory).FullName
$native=[IO.Path]::GetFullPath("$root/artifacts/native")
if((Split-Path $inputDir -Parent) -ne $native){throw 'Select one build-native output folder in artifacts/native.'}
Assert-ReleasePath $root $inputDir
& "$PSScriptRoot/check-release.ps1" -Target $Target -PublicReview
$catalog=Assert-MoriCandidateRevision $root $inputDir $Target $versions
$sourceCommit=$catalog.commit
Assert-MoriReleaseLine -Line $line -Target $Target -Versions $versions -FirstRelease:$FirstRelease `
    -PreviousDirectory $PreviousDirectory -PreviousWindowsThumbprint $PreviousWindowsThumbprint `
    -WindowsThumbprint $lineSigner -AndroidCertificateSha256 $AndroidCertificateSha256

# Both inputs must match the local output of this exact revision.
$missing=@()
if($android){
    if($AndroidCertificateSha256){Assert-MoriAndroidIdentity $AndroidCertificateSha256}
    if($AndroidKeyStore){
        $key=Get-Item -LiteralPath $AndroidKeyStore
        if($key.PSIsContainer -or $key.PSProvider.Name -ne 'FileSystem'){throw 'Expected an Android key file.'}
        $AndroidKeyStore=$key.FullName
        for($entry=$key;$null -ne $entry;){
            if($entry.Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Do not redirect the signing key path.'}
            if($entry.FullName -eq $root){throw 'Store the long-term signing key outside the source tree.'}
            $entry=if($entry -is [IO.DirectoryInfo]){$entry.Parent}else{$entry.Directory}
        }
    }
    if(!$AndroidAlias -or !$AndroidKeyStore -or !$AndroidCertificateSha256){
        $missing+='Android keystore, alias and certificate SHA-256'
    }
    $av=$versions.android
    $apkName="Mori-$($av.versionName)-$($av.versionCode)-android-unsigned.apk"
    $apk=Join-Path $inputDir $apkName
    $built="$root/apps/android/app/build/native-candidate/outputs/apk/release/app-release-unsigned.apk"
    $meta=Read-ReleaseJson "$inputDir/android.json"
    $apkHash=Get-ReleaseFileSha256 $apk
    if($meta.signed -isnot [bool] -or $meta.signed -or $meta.file -cne $apkName -or
       $meta.sha256 -ne $apkHash -or $apkHash -ne (Get-ReleaseFileSha256 $built)){
        throw 'The unsigned APK does not match this build.'
    }
    $null=Test-MoriNativeApk $root $apk $av
}
if($windows){
    $wv=$versions.windows
    $win="$inputDir/windows"
    $main="$root/.tools/mori-rust/windows-target/x86_64-pc-windows-msvc/release/mori.exe"
    if((Get-ReleaseFileSha256 "$win/Mori.exe") -ne (Get-ReleaseFileSha256 $main)){
        throw 'Mori.exe does not match the current build.'
    }
    $null=Test-MoriNativeWindows $root $win $wv
    $winFiles=Get-ReleaseManifest $win
    $unsigned=$catalog.packages|Where-Object platform -eq 'windows'
    Assert-MoriZipContents "$inputDir/$($unsigned.file)" $winFiles
    if($UnsignedWindows){
        Write-Output 'Windows x64: unsigned portable ZIP. Publish its checksum separately.'
    }elseif($WindowsThumbprint -and $TimestampUrl){
        Assert-MoriWindowsCredentials $WindowsThumbprint $TimestampUrl
    }else{
        $missing+='Windows code signing certificate and HTTPS timestamp server'
    }
}
if($CheckOnly){
    Write-Output "Unsigned inputs verified for $Target at $sourceCommit. No signature created."
    if($missing){Write-Warning ("Not ready to sign. Required: "+($missing -join ', '))}
    else{Write-Output 'Credentials selected. Key access, timestamps and final trust are tested only when signing.'}
    return
}
if($missing){throw ("Missing distribution credentials: "+($missing -join ', '))}
if($env:GITHUB_ACTIONS -eq 'true'){throw 'Signing is a local operation. CI must remain unsigned.'}

$id=(Get-Date -Format 'yyyyMMdd-HHmmss')+'-'+[Guid]::NewGuid().ToString('N').Substring(0,10)
$stage=Join-Path $root ".tools/signing/$id"
$output=Join-Path $root "artifacts/signed/$id"
Assert-ReleasePath $root $stage
Assert-ReleasePath $root $output
$payload=Join-Path $stage 'files'
$report=[ordered]@{channel='distribution';sourceCommit=$sourceCommit;windows=$null;android=$null}
$prompted=$false
$null=New-Item -ItemType Directory -Path $stage
try {
    $null=New-Item -ItemType Directory -Path $payload
    if($android){
        if($UseLocalAndroidKey){
            $StorePassword=Read-MoriSigningPassword $vault
            $prompted=$true
            $null=Test-MoriKeyPair $AndroidKeyStore $StorePassword $line.androidCertificateSha256
        }elseif(!$StorePassword){
            $StorePassword=Read-Host 'Android keystore password' -AsSecureString
            $prompted=$true
        }
        $file="Mori-$($av.versionName)-$($av.versionCode)-android.apk"
        $signed=Join-Path $payload $file
        $signer=New-MoriSignedApk -Source $apk -Destination $signed -KeyStore $AndroidKeyStore `
            -KeyAlias $AndroidAlias -Expected $AndroidCertificateSha256 -StorePassword $StorePassword -KeyPassword $KeyPassword
        if((Get-ReleaseFileSha256 $apk) -ne $apkHash){throw 'APK changed during signing.'}
        $null=Test-MoriNativeApk $root $signed $av
        $report.android=New-MoriUpdateMetadata $signed $av $signer
        $report.android['file']=$file
    }
    if($windows){
        $file="Mori-$($wv.versionName)-$($wv.buildNumber)-windows-x64.zip"
        if($UnsignedWindows){
            Copy-Item -LiteralPath "$inputDir/$file" -Destination "$payload/$file"
            if((Get-ReleaseFileSha256 "$payload/$file") -ne $unsigned.sha256){throw 'Candidate ZIP changed during staging.'}
            $signature='unsigned'
            $thumbprint=$null
        }else{
            $copy="$stage/windows"
            Copy-Item -LiteralPath $win -Destination $copy -Recurse
            Assert-ReleaseManifest $copy $winFiles
            # Mori pins the exact engine DLL bytes. Sign only the desktop entry point.
            Set-MoriWindowsSignature "$copy/Mori.exe" $WindowsThumbprint $TimestampUrl
            $winFiles['Mori.exe']=Get-ReleaseFileSha256 "$copy/Mori.exe"
            Assert-ReleaseManifest $copy $winFiles
            [IO.Compression.ZipFile]::CreateFromDirectory($copy,"$payload/$file",[IO.Compression.CompressionLevel]::Fastest,$false)
            $signature='authenticode'
            $thumbprint=$WindowsThumbprint.ToUpperInvariant()
        }
        $report.windows=[ordered]@{file=$file;sha256=Get-ReleaseFileSha256 "$payload/$file";
            versionName=$wv.versionName;buildNumber=$wv.buildNumber;signature=$signature;thumbprint=$thumbprint;hashes=$winFiles}
    }
    Write-ReleaseJson "$payload/distribution.json" $report
    Write-MoriChecksums $payload $versions $Target $report
    $checksum=(Get-FileHash -LiteralPath "$payload/SHA256SUMS").Hash
    $final=Test-MoriDistribution -Directory $payload -WindowsThumbprint $WindowsThumbprint -UnsignedWindows:$UnsignedWindows `
        -AndroidCertificateSha256 $AndroidCertificateSha256 -ExpectedCommit $sourceCommit -ExpectedChecksumHash $checksum
    $scan=@('--packages-only')
    foreach($item in $final.packages){$scan+=@('--package',(Join-Path $payload $item.file))}
    & python "$root/scripts/check-privacy.py" @scan
    if($LASTEXITCODE){throw 'The distribution failed the privacy check.'}
    if((Get-MoriCleanRevision $root) -cne $sourceCommit){throw 'Checkout changed during signing.'}
    $null=Test-MoriChecksums $payload $sourceCommit $checksum
    Assert-ReleasePath $root $output
    [void][IO.Directory]::CreateDirectory((Split-Path $output -Parent))
    [IO.Directory]::Move($payload,$output)
    Write-Output "Verified distribution: $output"
    Write-Output "Source commit: $sourceCommit"
    Write-Output "SHA256SUMS SHA-256: $checksum"
} finally {
    if($prompted -and $StorePassword){$StorePassword.Dispose()}
    $base=[IO.Path]::GetFullPath("$root/.tools/signing")
    if((Split-Path (Resolve-Path -LiteralPath $stage).Path -Parent) -ne $base){throw 'Unexpected staging directory.'}
    Assert-ReleasePath $root $stage
    Remove-Item -LiteralPath $stage -Recurse -Force
}
