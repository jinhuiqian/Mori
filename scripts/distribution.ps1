#Requires -Version 7.2
# Distribution helpers. No access to the live installation or the LAN update directory.
# The caller loads project-config, signing and package-integrity.
function Assert-MoriCandidateRevision([string]$Root,[string]$Directory,[string]$Target,$Versions) {
    $commit=Get-MoriCleanRevision $Root
    if(!$commit){throw 'Use a clean Git checkout of the revision that produced this candidate.'}
    $catalog=Test-MoriChecksums $Directory $commit
    if($catalog.channel -cne 'candidate'){throw 'Only unsigned candidates may enter signing.'}
    foreach($platform in 'windows','android'){
        if($Target -notin @('all',$platform)){continue}
        $item=$catalog.packages | Where-Object platform -eq $platform
        $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
        if(!$item -or $item.versionName -cne $Versions.$platform.versionName -or
           $item.build -ne $Versions.$platform.$field){
            throw "Missing or stale $platform candidate. Rebuild from this checkout."
        }
    }
    return $catalog
}

function Assert-MoriUpgradeStep([string]$Platform,$Current,$Previous) {
    $field=if($Platform -eq 'windows'){'buildNumber'}else{'versionCode'}
    if(!$Previous -or $Previous.versionName -cnotmatch '^\d+\.\d+\.\d+\z' -or
       [version]$Current.versionName -lt [version]$Previous.versionName -or
       [long]$Previous.$field -le 0 -or [long]$Current.$field -le [long]$Previous.$field){
        throw "$Platform upgrade requires a higher build and a non-decreasing display version."
    }
}

function Assert-MoriDistributionRecord($Index,$Record) {
    if($Index.channel -cne 'distribution' -or $Record.channel -cne 'distribution' -or
       !$Index.commit -or $Record.sourceCommit -cne $Index.commit){
        throw 'Missing or inconsistent signed build provenance.'
    }
    foreach($platform in 'windows','android'){
        $item=$Index.packages | Where-Object platform -eq $platform
        $details=$Record.$platform
        if(!$item -and $null -eq $details){continue}
        $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
        if(!$item -or !$details -or $details.file -cne $item.file -or
           $details.sha256 -ne $item.sha256 -or $details.versionName -cne $item.versionName -or
           ($details.$field -isnot [long] -and $details.$field -isnot [int]) -or
           $details.$field -ne $item.build){
            throw "Distribution metadata does not match the $platform package."
        }
        if($platform -eq 'android'){
            Assert-MoriAndroidIdentity $details.signerSha256
            if($details.packageName -cne 'dev.mori' -or $details.sizeBytes -ne $item.bytes){
                throw 'Unexpected Android package name or size.'
            }
        }elseif($details.hashes -isnot [Collections.IDictionary] -or
                !$details.hashes.Contains('Mori.exe')){
            throw 'Windows signing record is incomplete.'
        }elseif($details.signature -ceq 'unsigned'){
            if($null -ne $details.thumbprint){throw 'Unsigned Windows package claims a signer.'}
        }elseif($details.thumbprint -notmatch '^[0-9a-f]{40}\z' -or
                ($null -ne $details.signature -and $details.signature -cne 'authenticode')){
            throw 'Invalid Windows signature record.'
        }
    }
}

function Assert-MoriWindowsZip([string]$Archive,$Package,[string]$WindowsThumbprint,[switch]$UnsignedWindows) {
    if($UnsignedWindows){
        if($WindowsThumbprint -or $Package.signature -cne 'unsigned'){throw 'Expected a strictly unsigned Windows package.'}
    }elseif(!$WindowsThumbprint -or $WindowsThumbprint -ne $Package.thumbprint){
        throw 'Supply the independently trusted Windows signer for this release.'
    }
    Assert-MoriZipContents $Archive $Package.hashes
    # Keep the previous two-executable release verifiable during upgrades.
    $executables=@('Mori.exe')
    if($Package.hashes.Contains('Mori-Setup.exe')){ $executables+='Mori-Setup.exe' }
    # Only copy these named PE streams to fixed filenames. Never unpack
    # arbitrary entry paths, execute a downloaded file or modify a trust store.
    $temp=Join-Path ([IO.Path]::GetTempPath()) ('mori-verify-'+[Guid]::NewGuid().ToString('N'))
    $null=New-Item -ItemType Directory -Path $temp -ErrorAction Stop
    $zip=$null
    try {
        $zip=[IO.Compression.ZipFile]::OpenRead($Archive)
        foreach($name in $executables){
            $entry=$zip.GetEntry($name)
            if(!$entry -or $entry.Length -le 0 -or $entry.Length -gt 256MB){throw "Invalid $name in ZIP."}
            $file=Join-Path $temp $name
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$file,$false)
            if((Get-FileHash -LiteralPath $file).Hash -ne $Package.hashes[$name]){throw "Unexpected $name content."}
            if($UnsignedWindows){
                if((Get-AuthenticodeSignature -LiteralPath $file).Status -ne 'NotSigned'){
                    throw "Unexpected signature state on $name."
                }
            }else{Assert-MoriWindowsSignature $file $WindowsThumbprint}
            if($name -eq 'Mori.exe' -and (Get-Item -LiteralPath $file).VersionInfo.FileVersion -ne
               "$($Package.versionName).$($Package.buildNumber)"){throw 'Unexpected Windows version.'}
        }
    } finally {
        if($zip){$zip.Dispose()}
        foreach($name in $executables){
            $file=Join-Path $temp $name
            if([IO.File]::Exists($file)){[IO.File]::Delete($file)}
        }
        [IO.Directory]::Delete($temp)
    }
}

function Assert-MoriSignedAndroidPackage([string]$Apk,$Package,[string]$AndroidCertificateSha256) {
    Assert-MoriAndroidIdentity $AndroidCertificateSha256
    if($AndroidCertificateSha256 -ne $Package.signerSha256){throw 'Android signer differs from the trusted identity.'}
    $null=Get-MoriApkSigner $Apk $AndroidCertificateSha256
    $sdk=Get-MoriAndroidSdk
    $info=(& "$sdk/build-tools/35.0.0/aapt.exe" dump badging $Apk) -join [Environment]::NewLine
    if($LASTEXITCODE -ne 0 -or $info -cnotmatch "(?m)^package: name='dev\.mori' versionCode='(\d+)' versionName='([^']+)'" -or
       $Matches[1] -ne "$($Package.versionCode)" -or $Matches[2] -cne $Package.versionName){
        throw 'Signed APK package ID or version does not match its release record.'
    }
}

function Test-MoriDistribution {
    param([string]$Directory,[string]$WindowsThumbprint,[string]$AndroidCertificateSha256,
          [string]$ExpectedCommit,[string]$ExpectedChecksumHash,[switch]$UnsignedWindows,
          [ValidateSet('windows','android','all')][string]$Target='all')
    if($UnsignedWindows -and ($Target -eq 'android' -or $WindowsThumbprint -or
        $ExpectedChecksumHash -notmatch '^[a-f0-9]{64}\z' -or $ExpectedCommit -cnotmatch '^[a-f0-9]{40}\z')){
        throw 'Unsigned Windows verification requires a trusted commit and SHA256SUMS digest and no Windows signer.'
    }
    $Directory=(Get-Item -LiteralPath $Directory -ErrorAction Stop).FullName
    $index=Test-MoriChecksums $Directory $ExpectedCommit $ExpectedChecksumHash
    if($index.channel -cne 'distribution'){throw 'A verified release directory is required.'}
    if($UnsignedWindows -and 'windows' -notin $index.packages.platform){throw 'Windows package missing.'}
    $record=Get-Content -LiteralPath "$Directory/distribution.json" -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    Assert-MoriDistributionRecord $index $record
    foreach($item in $index.packages){
        if($Target -notin @('all',$item.platform)){continue}
        $path=Join-Path $Directory $item.file
        if($item.platform -eq 'windows'){
            Assert-MoriWindowsZip $path $record.windows $WindowsThumbprint -UnsignedWindows:$UnsignedWindows
        }else{
            Assert-MoriSignedAndroidPackage $path $record.android $AndroidCertificateSha256
        }
        if((Get-FileHash -LiteralPath $path).Hash -ne $item.sha256){throw 'Package changed during verification.'}
    }
    return $index
}

function Assert-MoriReleaseLine {
    param([string]$Target,$Versions,[switch]$FirstRelease,[string[]]$PreviousDirectory,
          [string]$WindowsThumbprint,[string]$PreviousWindowsThumbprint,[string]$AndroidCertificateSha256,
          [Parameter(Mandatory)]$Line)
    Assert-MoriNextRelease $Line $Versions $Target ([bool]$FirstRelease) `
        $AndroidCertificateSha256 $WindowsThumbprint $PreviousWindowsThumbprint
    if($FirstRelease){
        if($PreviousDirectory -or $PreviousWindowsThumbprint){throw 'First release and upgrade options cannot be combined.'}
        return
    }
    if(!$PreviousDirectory){throw 'Specify the trusted previous distribution, or explicitly select -FirstRelease for a new channel.'}
    if(!$PreviousWindowsThumbprint){$PreviousWindowsThumbprint=$WindowsThumbprint}
    # A joint batch may remain the current baseline on just one platform.
    # Match each anchor independently before verifying the selected signatures.
    $sources=@{}
    foreach($directory in $PreviousDirectory){
        $digest=(Get-FileHash -LiteralPath (Join-Path $directory 'SHA256SUMS') -Algorithm SHA256 -ErrorAction Stop).Hash
        $sources[$digest]=$directory
    }
    foreach($platform in 'windows','android'){
        if($Target -notin @('all',$platform)){continue}
        $proof=$Line.$platform.published
        $directory=$sources[$proof.checksum]
        if(!$directory){throw "Missing the last published $platform distribution. Check the SHA256SUMS digest."}
        $wasUnsigned=$platform -eq 'windows' -and $proof.signer -ceq 'unsigned'
        $trustedSigner=if(!$wasUnsigned){$PreviousWindowsThumbprint}
        $index=Test-MoriDistribution -Directory $directory -Target $platform -UnsignedWindows:$wasUnsigned `
            -WindowsThumbprint $trustedSigner -AndroidCertificateSha256 $AndroidCertificateSha256 `
            -ExpectedCommit $proof.commit -ExpectedChecksumHash $proof.checksum
        $item=$index.packages | Where-Object platform -eq $platform
        $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
        if(!$item -or $item.build -ne $Line.$platform.$field -or $item.versionName -cne $Line.$platform.versionName){
            throw "Published $platform version and package do not agree."
        }
    }
}
