#Requires -Version 7.2
# Local upgrade channel only. The distribution signer has a separate output.
param([switch]$LegacyAndroid,[long]$VersionCode=0,[string]$VersionName='',[string]$SigningKey=(Join-Path ([Environment]::GetFolderPath('UserProfile')) '.android/debug.keystore'),[switch]$StageOnly,[string]$CandidateDirectory='')
$ErrorActionPreference='Stop'
if(!$LegacyAndroid){throw 'Use -LegacyAndroid only for private upgrades. For distribution use build-native.ps1 and sign-candidate.ps1.'}
. "$PSScriptRoot/signing.ps1"
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/native-package.ps1"
$releaseVersions=Get-MoriVersions
if(($VersionCode -and $VersionCode -ne $releaseVersions.android.versionCode) -or ($VersionName -and $VersionName -ne $releaseVersions.android.versionName)){throw 'Set release-versions.json and project versions before building'}
if(!$StageOnly){& "$PSScriptRoot/release.ps1" -Target android -LegacyAndroid -SigningKey $SigningKey; return}
if(!$VersionCode){$VersionCode=$releaseVersions.android.versionCode}
if(!$VersionName){$VersionName=$releaseVersions.android.versionName}
$projectRoot=Split-Path $PSScriptRoot -Parent
$previousEnvironment=@{}
foreach($key in @('JAVA_HOME','ANDROID_HOME','ANDROID_SDK_ROOT','GRADLE_USER_HOME')){$previousEnvironment[$key]=[Environment]::GetEnvironmentVariable($key,'Process')}
try {
$env:JAVA_HOME=Get-MoriJavaHome
$env:ANDROID_HOME=Get-MoriAndroidSdk
$env:ANDROID_SDK_ROOT=$env:ANDROID_HOME
$env:GRADLE_USER_HOME="$projectRoot\.tools\gradle-cache"
if(!(Test-Path -LiteralPath $SigningKey)){throw 'Original signing key is required; existing release retained'}
if(!$CandidateDirectory){$CandidateDirectory=New-MoriCandidateDirectory -Root $projectRoot}
$stageDirectory=Join-Path $CandidateDirectory 'android'
Import-Module "$PSScriptRoot/release-core.psm1" -Force
Assert-ReleasePath $projectRoot $stageDirectory
New-Item -ItemType Directory -Force $stageDirectory | Out-Null
Invoke-MoriAndroidBuild -Root $projectRoot -Version $releaseVersions.android
$source=Join-Path $projectRoot 'apps/android/app/build/native-candidate/outputs/apk/release/app-release-unsigned.apk'
$stage=Join-Path $stageDirectory 'Mori.apk'
# The legacy debug credentials are Android SDK defaults. Never use them for distribution.
$legacyPassword=ConvertTo-SecureString -String 'android' -AsPlainText -Force
try {
    $signer=New-MoriSignedApk -Source $source -Destination $stage -KeyStore $SigningKey -KeyAlias 'androiddebugkey' -Expected $script:MoriLegacySigner -StorePassword $legacyPassword -Legacy
} finally { $legacyPassword.Dispose() }
$null=Test-MoriNativeApk -Root $projectRoot -Apk $stage -Version $releaseVersions.android
$metadata=New-MoriUpdateMetadata $stage $releaseVersions.android $signer
. "$PSScriptRoot/release-policy.ps1"
$previousPath=Join-Path $projectRoot 'artifacts/release.json'
$previous=if(Test-Path -LiteralPath $previousPath){Get-Content -Raw -LiteralPath $previousPath | ConvertFrom-Json}else{$null}
$previousApk=Join-Path $projectRoot 'artifacts/Mori.apk'
if((Test-Path -LiteralPath $previousApk) -ne ($null -ne $previous)){throw 'Incomplete previous Android package. Retain it for recovery.'}
if($previous){
    if($previous.sha256 -ne (Get-FileHash -LiteralPath $previousApk).Hash){throw 'Previous Android APK and metadata disagree.'}
    $null=Get-MoriApkSigner $previousApk $script:MoriLegacySigner -Legacy
}
Assert-ReleaseVersion $metadata $previous
$metadata | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $stageDirectory 'release.json') -Encoding utf8
if($StageOnly){
 Write-Output "Verified signed Android candidate prepared: $stage"
 Write-Output 'Published APK, release metadata and installed devices were not changed.'
 return
}
} finally {
    foreach($key in $previousEnvironment.Keys){[Environment]::SetEnvironmentVariable($key,$previousEnvironment[$key],'Process')}
}
