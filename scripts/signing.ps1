# Shared verification for local upgrades and independent distribution artifacts.
# Only the original private channel may use this historical debug certificate.
$script:MoriLegacySigner='61EB3127792656EECA14B426695122A9F2345157CEAA28B8EBA0DB227523DA70'

function Assert-MoriAndroidIdentity([string]$Expected,[switch]$Legacy) {
    if($Expected -notmatch '^[A-Fa-f0-9]{64}\z'){throw 'Provide the SHA-256 fingerprint of the Android signing certificate.'}
    if(($Expected -eq $script:MoriLegacySigner) -ne [bool]$Legacy){
        throw 'Private and distribution signing certificates must remain separate.'
    }
}

function Get-MoriApkSigner([string]$Apk,[string]$Expected,[switch]$Legacy) {
    Assert-MoriAndroidIdentity $Expected -Legacy:$Legacy
    $sdk=Get-MoriAndroidSdk
    $java=Get-MoriJavaHome
    $report=& "$java/bin/java.exe" '-Duser.language=en' '-Duser.country=US' -jar "$sdk/build-tools/35.0.0/lib/apksigner.jar" verify --verbose --print-certs $Apk
    if($LASTEXITCODE -ne 0){throw 'APK signature verification failed.'}
    $fingerprints=@(foreach($line in $report){
        if($line -match '^Signer #\d+ certificate SHA-256 digest:\s*([a-f0-9]{64})\s*$'){$Matches[1].ToUpperInvariant()}
    })
    if($fingerprints.Count -ne 1 -or $fingerprints[0] -ne $Expected){
        throw 'The APK must have exactly one signer matching the selected certificate.'
    }
    if(!$Legacy -and ($report -match '^Signer #\d+ certificate DN:.*CN\s*=\s*Android Debug(?:,|$)')){
        throw 'Android Debug certificates cannot sign a distribution package.'
    }
    if(!$Legacy -and !($report -match '^Verified using v[23](?:\.\d+)? scheme .*:\s*true\s*$')){
        throw 'The Android distribution requires an APK v2 or v3 signature.'
    }
    return $fingerprints[0]
}

function New-MoriSignedApk {
    param([string]$Source,[string]$Destination,[string]$KeyStore,[string]$KeyAlias,
          [string]$Expected,[SecureString]$StorePassword,[SecureString]$KeyPassword,[switch]$Legacy)
    Assert-MoriAndroidIdentity $Expected -Legacy:$Legacy
    if(!$StorePassword -or !$StorePassword.Length -or !$KeyAlias){throw 'Android signing credentials required.'}
    if(!$KeyPassword){$KeyPassword=$StorePassword}
    $key=Get-Item -LiteralPath $KeyStore -ErrorAction Stop
    if($key.PSIsContainer -or ($key.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Invalid signing key file.'}
    if((Test-Path -LiteralPath $Destination) -or (Test-Path -LiteralPath "$Destination.idsig")){throw 'Signing output already exists.'}
    $sdk=Get-MoriAndroidSdk
    $java=Get-MoriJavaHome
    # Pass secrets only to apksigner, never to the compiler, shell or command line.
    $psi=[Diagnostics.ProcessStartInfo]::new()
    $psi.FileName="$java/bin/java.exe"
    $psi.UseShellExecute=$false
    $psi.CreateNoWindow=$true
    $psi.RedirectStandardError=$true
    $psi.RedirectStandardInput=$true
    foreach($item in @('-jar',"$sdk/build-tools/35.0.0/lib/apksigner.jar",'sign',
        '--ks',$key.FullName,'--ks-key-alias',$KeyAlias,'--ks-pass','env:MORI_SIGN_STORE',
        '--key-pass','env:MORI_SIGN_KEY','--v4-signing-enabled','false','--out',$Destination,$Source)){
        $psi.ArgumentList.Add($item)
    }
    $process=$null
    try {
        $psi.Environment['MORI_SIGN_STORE']=[Net.NetworkCredential]::new('',$StorePassword).Password
        $psi.Environment['MORI_SIGN_KEY']=[Net.NetworkCredential]::new('',$KeyPassword).Password
        $process=[Diagnostics.Process]::Start($psi)
        $process.StandardInput.Close()
        $null=$process.StandardError.ReadToEnd()
        $process.WaitForExit()
        if($process.ExitCode -ne 0){throw 'APK signing failed. Check the keystore, alias and passwords.'}
    } finally {
        $null=$psi.Environment.Remove('MORI_SIGN_STORE')
        $null=$psi.Environment.Remove('MORI_SIGN_KEY')
        if($process){$process.Dispose()}
    }
    return Get-MoriApkSigner $Destination $Expected -Legacy:$Legacy
}

function New-MoriUpdateMetadata([string]$Apk,$Version,[string]$Signer) {
    [ordered]@{packageName='dev.mori';versionCode=[long]$Version.versionCode;
        versionName=$Version.versionName;sha256=(Get-FileHash -LiteralPath $Apk -Algorithm SHA256).Hash;
        sizeBytes=(Get-Item -LiteralPath $Apk).Length;signerSha256=$Signer}
}

function Get-MoriSignTool {
    $sdk=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits/10/bin'
    $tool=Get-ChildItem "$sdk/*/x64/signtool.exe" -File |
        Where-Object { $_.Directory.Parent.Name -as [version] } |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
    if(!$tool){throw 'Install the Windows SDK signing tools.'}
    return $tool.FullName
}

function Assert-MoriWindowsSignature([string]$File,[string]$Thumbprint) {
    if($Thumbprint -notmatch '^[a-f0-9]{40}\z'){throw 'An independently trusted Windows signer is required.'}
    $tool=Get-MoriSignTool
    & $tool verify /pa /all /tw /q $File | Out-Null
    if($LASTEXITCODE -ne 0){throw 'Windows trust or timestamp verification failed.'}
    $sig=Get-AuthenticodeSignature -LiteralPath $File
    if($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or $sig.SignerCertificate.Thumbprint -ne $Thumbprint){
        throw 'Unexpected Windows signer or missing timestamp.'
    }
}

function Assert-MoriWindowsCredentials([string]$Thumbprint,[string]$TimestampUrl) {
    if($Thumbprint -notmatch '^[0-9a-f]{40}\z'){throw 'Provide the exact CurrentUser\My code signing certificate thumbprint.'}
    $uri=$TimestampUrl -as [uri]
    if(!$uri -or !$uri.IsAbsoluteUri -or $uri.Scheme -ne 'https' -or $uri.UserInfo -or !$uri.Host -or $uri.Fragment -or $uri.Query){
        throw 'Specify an HTTPS RFC 3161 timestamp server without embedded credentials.'
    }
    $cert=Get-Item -LiteralPath "Cert:\CurrentUser\My\$Thumbprint" -ErrorAction Stop
    $eku=$cert.Extensions | Where-Object {$_.Oid.Value -eq '2.5.29.37'}
    if(!$cert.HasPrivateKey -or $cert.NotBefore -gt (Get-Date) -or $cert.NotAfter -le (Get-Date) -or
       !$eku -or '1.3.6.1.5.5.7.3.3' -notin $eku.EnhancedKeyUsages.Value -or $cert.Subject -eq $cert.Issuer){
        throw 'A valid, non-self-signed Windows code signing certificate with private key is required.'
    }
    $null=Get-MoriSignTool
}

function Set-MoriWindowsSignature([string]$File,[string]$Thumbprint,[string]$TimestampUrl) {
    Assert-MoriWindowsCredentials $Thumbprint $TimestampUrl
    $uri=[uri]$TimestampUrl
    $tool=Get-MoriSignTool
    # /sha1 selects the certificate. Both signing digests are SHA-256.
    & $tool sign /q /s My /sha1 $Thumbprint /fd SHA256 /tr $uri.AbsoluteUri /td SHA256 $File
    if($LASTEXITCODE -ne 0){throw 'Windows code signing or timestamping failed.'}
    Assert-MoriWindowsSignature $File $Thumbprint
}
