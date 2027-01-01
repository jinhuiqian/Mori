#Requires -Version 7.2
# Local, explicit use only. Never invoked by a build, CI or the private updater.
function Get-MoriKeyLocations {
    if(!$IsWindows -or $env:CI -eq 'true' -or $env:GITHUB_ACTIONS -eq 'true'){
        throw 'Signing storage requires an interactive Windows account outside CI.'
    }
    $local=[Environment]::GetFolderPath('LocalApplicationData')
    $profile=[Environment]::GetFolderPath('UserProfile')
    if(!$local -or !$profile){throw 'A persistent user profile is required.'}
    return @{
        Active=Join-Path $local 'MoriSigning/Android'
        Backup=Join-Path $profile '.mori-recovery/Android'
    }
}

function Assert-MoriKeyLocation([string]$Path) {
    $item=[IO.Path]::GetFullPath($Path)
    $root=[IO.Path]::GetFullPath("$PSScriptRoot/..")
    while($item){
        if($item -eq $root -or (Test-Path -LiteralPath (Join-Path $item '.git'))){
            throw 'Keep signing material outside any checkout.'
        }
        if((Test-Path -LiteralPath $item) -and
            ((Get-Item -LiteralPath $item -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)){
            throw 'Linked signing paths are not supported.'
        }
        $item=Split-Path -Parent $item
    }
}

function New-MoriKeyFolder([string]$Path) {
    Assert-MoriKeyLocation $Path
    if(Test-Path -LiteralPath $Path){throw 'Signing directory exists. Refusing to overwrite it.'}
    $parent=[IO.Directory]::CreateDirectory((Split-Path -Parent $Path))
    $dir=[IO.DirectoryInfo]::new((Join-Path $parent.FullName ('.pending-'+[guid]::NewGuid().ToString('N'))))
    $acl=[Security.AccessControl.DirectorySecurity]::new()
    $acl.SetAccessRuleProtection($true,$false)
    $sid=[Security.Principal.WindowsIdentity]::GetCurrent().User
    $acl.SetOwner($sid)
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        $sid,'FullControl','ContainerInherit,ObjectInherit','None','Allow'))
    [IO.FileSystemAclExtensions]::Create($dir,$acl)
    return $dir.FullName
}

function Invoke-MoriKeyTool([string[]]$Options,[securestring]$Password,[securestring]$ExportPassword) {
    $start=[Diagnostics.ProcessStartInfo]::new()
    $start.FileName=Join-Path (Get-MoriJavaHome) 'bin/keytool.exe'
    $start.UseShellExecute=$false
    $start.CreateNoWindow=$true
    $start.RedirectStandardInput=$true
    $start.RedirectStandardOutput=$true
    $start.RedirectStandardError=$true
    foreach($name in 'JAVA_TOOL_OPTIONS','JDK_JAVA_OPTIONS','_JAVA_OPTIONS','MORI_EXPORT_PASSWORD'){
        $null=$start.Environment.Remove($name)
    }
    foreach($option in $Options){$start.ArgumentList.Add($option)}
    $proc=$null
    try {
        $start.Environment['MORI_KEY_PASSWORD']=[Net.NetworkCredential]::new('',$Password).Password
        if($ExportPassword){
            $start.Environment['MORI_EXPORT_PASSWORD']=[Net.NetworkCredential]::new('',$ExportPassword).Password
        }
        $proc=[Diagnostics.Process]::Start($start)
        $proc.StandardInput.Close()
        $out=$proc.StandardOutput.ReadToEndAsync()
        $err=$proc.StandardError.ReadToEndAsync()
        $proc.WaitForExit()
        [void]$out.GetAwaiter().GetResult()
        [void]$err.GetAwaiter().GetResult()
        if($proc.ExitCode){throw 'Keytool could not complete the operation. Check key type, alias and credentials.'}
    } finally {
        $null=$start.Environment.Remove('MORI_KEY_PASSWORD')
        $null=$start.Environment.Remove('MORI_EXPORT_PASSWORD')
        if($proc){$proc.Dispose()}
    }
}

function Test-MoriKeyPair([string]$File,[securestring]$Password,[string]$Expected){
    Assert-MoriKeyLocation $File
    $cert=[Security.Cryptography.X509Certificates.X509Certificate2]::new(
        [IO.File]::ReadAllBytes($File),$Password,[Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet)
    $secret=$null
    $public=$null
    try {
        $pin=$cert.GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256)
        Assert-MoriAndroidIdentity $pin
        if(($Expected -and $pin -ne $Expected) -or !$cert.HasPrivateKey -or
           $cert.NotBefore -gt (Get-Date) -or $cert.NotAfter -le (Get-Date) -or $cert.Subject -match 'Android Debug'){
            throw 'Invalid, expired or unexpected Android release certificate.'
        }
        $secret=[Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($cert)
        $public=[Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPublicKey($cert)
        $message=[Security.Cryptography.RandomNumberGenerator]::GetBytes(32)
        $hash=[Security.Cryptography.HashAlgorithmName]::SHA256
        $padding=[Security.Cryptography.RSASignaturePadding]::Pkcs1
        $proof=$secret.SignData($message,$hash,$padding)
        if(!$public.VerifyData($message,$proof,$hash,$padding)){throw 'Android key proof failed.'}
        return [pscustomobject]@{CertificateSha256=$pin;Expires=$cert.NotAfter.ToString('yyyy-MM-dd')}
    } finally {
        if($secret){$secret.Dispose()}
        if($public){$public.Dispose()}
        $cert.Dispose()
    }
}

function Read-MoriSigningPassword([string]$Directory){
    $path=Join-Path $Directory 'password.dpapi'
    Assert-MoriKeyLocation $path
    return ConvertTo-SecureString -String ([IO.File]::ReadAllText($path))
}

function Copy-MoriKeyVault([string]$Source,[string]$Destination,[string]$Expected){
    Assert-MoriAndroidIdentity $Expected
    $from=Join-Path $Source 'release.p12'
    Assert-MoriKeyLocation $from
    $password=Read-MoriSigningPassword $Source
    try {
        $null=Test-MoriKeyPair $from $password $Expected
        $temp=New-MoriKeyFolder $Destination
        [IO.File]::Copy($from,"$temp/release.p12")
        [IO.File]::WriteAllText("$temp/password.dpapi",(ConvertFrom-SecureString $password))
        $restored=Read-MoriSigningPassword $temp
        try { $null=Test-MoriKeyPair "$temp/release.p12" $restored $Expected }
        finally { $restored.Dispose() }
        [IO.Directory]::Move($temp,$Destination)
    } finally { $password.Dispose() }
}
