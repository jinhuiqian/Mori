param([switch]$Artifacts,[string]$WindowsDirectory='',[string]$AndroidDirectory='',
    [ValidateSet('windows','android','all')][string]$Target='all',[switch]$VerifySignature,
    [switch]$PublicReview,[string]$ModelArchive='')
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/project-config.ps1"
$root = Split-Path $PSScriptRoot -Parent
& "$PSScriptRoot/check-notices.ps1"
$versions = Get-MoriVersions
. "$PSScriptRoot/native-package.ps1"

function Assert-VersionText([string]$Path, [string]$Expected) {
    if (!(Get-Content -LiteralPath (Join-Path $root $Path) -Raw).Contains($Expected)) {
        throw "Version drift in $Path; expected $Expected"
    }
}

Assert-VersionText 'apps/rust/mori-windows/src/bin/mori.rs' 'mori_windows::run_desktop()'
# Public distribution review is read-only. It does not switch providers,
# contact any service, collect registration records or run the publisher.
if($ModelArchive -and (!$PublicReview -or $Target -eq 'android')){
    throw 'Use -ModelArchive with -PublicReview and -Target windows or all.'
}
if($PublicReview -and $Target -ne 'android'){
    $verify=@('--check')
    if($ModelArchive){
        $archive=Get-Item -LiteralPath $ModelArchive -ErrorAction Stop
        if($archive.PSIsContainer){throw 'Pass a local model ZIP file.'}
        $verify=@('--verify',$archive.FullName)
    }
    & python "$PSScriptRoot/prepare-vox-model.py" @verify
    if($LASTEXITCODE){throw 'The model asset or its notices do not match the reviewed revision.'}
    if(!$ModelArchive){Write-Output 'No model ZIP provided. Only the source notice and download contract were checked.'}

    # Inventory the actual HTTP targets. A new or missing provider is a
    # documentation review prompt, not a decision about the provider's rights.
    $online=[IO.File]::ReadAllText("$root/apps/rust/mori-windows/src/translation/online.rs")
    $hosts=@([regex]::Matches($online,'Request::get\(\s*"([^"]+)"') |
        ForEach-Object {$_.Groups[1].Value} | Sort-Object -Unique)
    Write-Output "Translation and lyrics hosts: $($hosts -join ', ')"
    $notes=[IO.File]::ReadAllText("$root/PRIVACY.md")
    foreach($name in $hosts){
        if(!$notes.Contains($name)){Write-Warning "Review the data and terms for $name in PRIVACY.md"}
    }
    Write-Output 'Review distributor eligibility and external service terms separately. See PRIVACY.md.'
}

if ($Artifacts) {
    if($Target -ne 'windows') {
    $androidRoot = if ($AndroidDirectory) { [IO.Path]::GetFullPath($AndroidDirectory) } else { Join-Path $root 'artifacts' }
    $metadata = Get-Content -LiteralPath (Join-Path $androidRoot 'release.json') -Raw | ConvertFrom-Json
    $apk = Get-Item -LiteralPath (Join-Path $androidRoot 'Mori.apk')
    $null=Test-MoriNativeApk -Root $root -Apk $apk.FullName -Version $versions.android
    if ($metadata.versionCode -ne $versions.android.versionCode -or
        $metadata.versionName -ne $versions.android.versionName -or
        $metadata.sizeBytes -ne $apk.Length -or
        $metadata.sha256 -ne (Get-FileHash -LiteralPath $apk.FullName -Algorithm SHA256).Hash) {
        throw 'Published Android artifact does not match source version or metadata'
    }
    if($VerifySignature) {
        $previousJava=[Environment]::GetEnvironmentVariable('JAVA_HOME','Process')
        try {
            $env:JAVA_HOME=Get-MoriJavaHome
            . "$PSScriptRoot/signing.ps1"
            $signer=Get-MoriApkSigner $apk.FullName $script:MoriLegacySigner -Legacy
            if($metadata.packageName -ne 'dev.mori' -or
               ($null -ne $metadata.signerSha256 -and $metadata.signerSha256 -ne $signer)){
                throw 'Private APK signer or package disagrees with the update offer.'
            }
            $badging=& "$(Get-MoriAndroidSdk)/build-tools/35.0.0/aapt.exe" dump badging $apk.FullName
            if($LASTEXITCODE -ne 0 -or !($badging -join "`n").Contains("package: name='dev.mori' versionCode='$($versions.android.versionCode)' versionName='$($versions.android.versionName)'")){throw 'APK embedded identity/version mismatch'}
        } finally {[Environment]::SetEnvironmentVariable('JAVA_HOME',$previousJava,'Process')}
    }
    }
    if($Target -ne 'android'){
        $windowsRoot=if($WindowsDirectory){[IO.Path]::GetFullPath($WindowsDirectory)}else{Join-Path $root 'artifacts/windows'}
        $null=Test-MoriNativeWindows -Root $root -Directory $windowsRoot -Version $versions.windows
    }
}
