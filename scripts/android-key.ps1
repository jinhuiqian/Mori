#Requires -Version 7.2
# Never run during a build. No secrets in parameters, logs or the source tree.
[CmdletBinding()]
param(
    [ValidateSet('Initialize','Check','Backup','Restore','Export')][string]$Action='Check',
    [string]$ExportPath
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/signing.ps1"
. "$PSScriptRoot/android-vault.ps1"
$locations=Get-MoriKeyLocations
$active=$locations.Active
$backup=$locations.Backup
$policy=Join-Path $PSScriptRoot '../release-line.json'
$pin=if(Test-Path -LiteralPath $policy){(Get-Content -Raw -LiteralPath $policy|ConvertFrom-Json).androidCertificateSha256}
foreach($dir in $active,$backup){Assert-MoriKeyLocation $dir}
if($Action -eq 'Initialize'){
    if($pin -or (Test-Path -LiteralPath $active) -or (Test-Path -LiteralPath $backup)){
        throw 'An identity already exists. Use Check or Restore, never generate a replacement for published apps.'
    }
    $temp=New-MoriKeyFolder $active
    $random=[Security.Cryptography.RandomNumberGenerator]::GetBytes(36)
    try { $pass=ConvertTo-SecureString -AsPlainText -Force -String ([Convert]::ToBase64String($random)) }
    finally { [Array]::Clear($random,0,$random.Length) }
    try {
        [IO.File]::WriteAllText("$temp/password.dpapi",(ConvertFrom-SecureString $pass))
        Invoke-MoriKeyTool -Password $pass -Options @(
            '-genkeypair','-keystore',"$temp/release.p12",'-storetype','PKCS12',
            '-storepass:env','MORI_KEY_PASSWORD','-alias','mori-release','-keyalg','RSA',
            '-keysize','3072','-sigalg','SHA256withRSA','-validity','18263','-dname','CN=Mori Android','-noprompt')
        $pin=(Test-MoriKeyPair "$temp/release.p12" $pass).CertificateSha256
        [IO.Directory]::Move($temp,$active)
    } finally { $pass.Dispose() }
}
Assert-MoriAndroidIdentity $pin
if($Action -in 'Initialize','Backup'){Copy-MoriKeyVault $active $backup $pin}
if($Action -eq 'Restore'){Copy-MoriKeyVault $backup $active $pin}
if($Action -eq 'Export'){
    if(!$ExportPath -or ![IO.Path]::IsPathFullyQualified($ExportPath) -or [IO.Path]::GetExtension($ExportPath) -ne '.p12'){
        throw 'Choose a new absolute .p12 file outside the checkout.'
    }
    $destination=[IO.Path]::GetFullPath($ExportPath)
    Assert-MoriKeyLocation $destination
    if(Test-Path -LiteralPath $destination){throw 'Export destination already exists.'}
    $from=Join-Path $active 'release.p12'
    $pass=Read-MoriSigningPassword $active
    $first=$null
    $second=$null
    try {
        $null=Test-MoriKeyPair $from $pass $pin
        $first=Read-Host 'New portable backup passphrase (at least 16 characters)' -AsSecureString
        $second=Read-Host 'Repeat portable backup passphrase' -AsSecureString
        if($first.Length -lt 16 -or ![string]::Equals([Net.NetworkCredential]::new('',$first).Password,
            [Net.NetworkCredential]::new('',$second).Password,[StringComparison]::Ordinal)){
            throw 'Backup passphrases differ or are too short.'
        }
        $pending=$destination+'.'+[guid]::NewGuid().ToString('N')+'.p12'
        Invoke-MoriKeyTool -Password $pass -ExportPassword $first -Options @(
            '-importkeystore','-srckeystore',$from,'-srcstoretype','PKCS12','-srcalias','mori-release',
            '-srcstorepass:env','MORI_KEY_PASSWORD','-destkeystore',$pending,'-deststoretype','PKCS12',
            '-deststorepass:env','MORI_EXPORT_PASSWORD','-destkeypass:env','MORI_EXPORT_PASSWORD','-noprompt')
        $null=Test-MoriKeyPair $pending $second $pin
        [IO.File]::Move($pending,$destination)
        Write-Output 'Verified portable PKCS12 export. Keep its passphrase separately.'
    } finally {
        $pass.Dispose()
        if($first){$first.Dispose()}
        if($second){$second.Dispose()}
    }
    return
}
foreach($entry in 'Active','Backup'){
    $store=Join-Path $locations[$entry] 'release.p12'
    $pass=Read-MoriSigningPassword $locations[$entry]
    try {
        $proof=Test-MoriKeyPair $store $pass $pin
        Invoke-MoriKeyTool -Password $pass -Options @('-list','-keystore',$store,'-storetype','PKCS12',
            '-alias','mori-release','-storepass:env','MORI_KEY_PASSWORD')
        Write-Output "$entry verified. SHA-256 $($proof.CertificateSha256) expires $($proof.Expires)"
    } finally { $pass.Dispose() }
}
