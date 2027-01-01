# Official signing state contains public identifiers only. It advances after
# publication, never when building, testing, signing, or maintaining the LAN app.
function ConvertFrom-MoriReleaseLine([string]$Text,[switch]$PreviousRevision){
    $line=ConvertFrom-Json -InputObject $Text -ErrorAction Stop
    # Only the comparison side of CI can carry an earlier application ID.
    # No package identity can be replaced after the first distribution.
    $unpublishedBase=$PreviousRevision -and $line.packageName -is [string] -and
        $line.packageName -cmatch '^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z][A-Za-z0-9_]*)+\z' -and
        $null -eq $line.android.published -and $null -eq $line.windows.published
    if($line.schema -ne 1 -or ($line.packageName -cne 'dev.mori' -and !$unpublishedBase) -or
       @($line.PSObject.Properties).Count -ne 5){throw 'Invalid Mori release line.'}
    Assert-MoriAndroidIdentity $line.androidCertificateSha256
    $versions=@{}
    foreach($platform in 'windows','android'){
        $state=$line.$platform
        $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
        if(!$state -or @($state.PSObject.Properties).Count -ne 3 -or !$state.PSObject.Properties['published']){
            throw "Missing $platform release state."
        }
        $versions[$platform]=@{versionName=$state.versionName;$field=$state.$field}
        $record=$state.published
        if($null -eq $record){continue}
        if($record.commit -cnotmatch '^[a-f0-9]{40}\z' -or $record.checksum -notmatch '^[a-f0-9]{64}\z' -or
           ($platform -eq 'android' -and $record.signer -ne $line.androidCertificateSha256) -or
           ($platform -eq 'windows' -and $record.signer -cne 'unsigned' -and $record.signer -notmatch '^[a-f0-9]{40}\z')){
            throw "Invalid published $platform identity."
        }
    }
    $null=ConvertFrom-MoriVersions ($versions|ConvertTo-Json -Depth 4)
    return $line
}

function Get-MoriReleaseLine {
    ConvertFrom-MoriReleaseLine ([IO.File]::ReadAllText("$PSScriptRoot/../release-line.json"))
}

function Assert-MoriLineProgress($Line,$Versions,$Before){
    $null=Get-MoriVersionChanges $Line $Versions
    if(!$Before){return}
    if($Line.androidCertificateSha256 -ne $Before.androidCertificateSha256){
        throw 'The Android signing identity changed. Do not silently switch installed users to another certificate.'
    }
    $advanced=@(Get-MoriVersionChanges $Before $Line)
    foreach($platform in 'windows','android'){
        $was=$Before.$platform.published
        $now=$Line.$platform.published
        if($platform -eq 'windows' -and $was -and $was.signer -cne 'unsigned' -and $now.signer -ceq 'unsigned'){
            throw 'A signed Windows channel cannot return to unsigned packages.'
        }
        if($platform -in $advanced){
            if(!$now -or ($was -and $was.checksum -eq $now.checksum)){throw "Missing new $platform release proof."}
        }elseif($was.checksum -ne $now.checksum -or $was.signer -ne $now.signer -or $was.commit -ne $now.commit){
            throw "Rewriting the existing $platform release is not supported."
        }
    }
}

function Assert-MoriNextRelease($Line,$Versions,[string]$Target,[bool]$First,
                                [string]$AndroidPin,[string]$WindowsPin,[string]$OldWindowsPin){
    foreach($platform in 'windows','android'){
        if($Target -notin @('all',$platform)){continue}
        $prior=$Line.$platform
        if($First -ne ($null -eq $prior.published)){
            throw "The $platform release history does not match -FirstRelease. Use separate runs for mixed channels."
        }
        Assert-MoriUpgradeStep $platform $Versions.$platform $prior
        if($platform -eq 'android'){
            if($AndroidPin -ne $Line.androidCertificateSha256){throw 'Android signing identity differs from release-line.json.'}
        }elseif(!$First -and $prior.published.signer -cne 'unsigned'){
            $previous=if($OldWindowsPin){$OldWindowsPin}else{$WindowsPin}
            if($WindowsPin -eq 'unsigned' -or $previous -ne $prior.published.signer){
                throw 'Keep Windows code signing and confirm the previous certificate before renewal.'
            }
        }
    }
}

function Update-MoriPublishedLine($Line,$Index,[string]$Digest,[string]$WindowsPin){
    if($Index.channel -cne 'distribution' -or !$Index.packages -or $Digest -notmatch '^[a-f0-9]{64}\z'){
        throw 'A verified distribution is required.'
    }
    $next=ConvertFrom-MoriReleaseLine ($Line|ConvertTo-Json -Depth 6)
    foreach($item in $Index.packages){
        $platform=$item.platform
        if($platform -cnotin @('windows','android')){throw 'Unknown release platform.'}
        $state=$next.$platform
        $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
        $version=@{versionName=$item.versionName;$field=$item.build}
        Assert-MoriUpgradeStep $platform $version $state
        $state.versionName=$version.versionName
        $state.$field=$version.$field
        $signer=if($platform -eq 'windows'){$WindowsPin}else{$Line.androidCertificateSha256}
        $identity=if($signer -ceq 'unsigned'){'unsigned'}else{$signer.ToUpperInvariant()}
        $state.published=[ordered]@{commit=$Index.commit;checksum=$Digest.ToUpperInvariant();signer=$identity}
    }
    return ConvertFrom-MoriReleaseLine ($next|ConvertTo-Json -Depth 6)
}
