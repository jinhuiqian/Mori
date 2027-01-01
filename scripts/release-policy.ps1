function Assert-ReleaseVersion($Candidate,$Previous){
 if($null -eq $Previous){return}
 if($Previous.signerSha256 -and $Previous.signerSha256 -ne $Candidate.signerSha256){throw 'Android signing certificate changed'}
 if($Previous.packageName -and $Previous.packageName -ne $Candidate.packageName){throw 'Android application ID changed'}
 if([long]$Candidate.versionCode -lt [long]$Previous.versionCode){throw 'Android versionCode must not decrease'}
 if([long]$Candidate.versionCode -eq [long]$Previous.versionCode -and $Candidate.sha256 -ne $Previous.sha256){throw 'Changed APK requires a higher Android versionCode so installed devices can update'}
}

function Assert-WindowsReleaseVersion($Version,$Manifest,$Previous){
    if(!$Previous){return}
    if([long]$Version.buildNumber -lt [long]$Previous.buildNumber){throw 'Windows build number must not decrease. Use restore-release for rollback.'}
    if([long]$Version.buildNumber -ne [long]$Previous.buildNumber){return}
    if($Version.versionName -ne $Previous.versionName -or $Manifest.Count -ne $Previous.hashes.Count){
        throw 'Changed Windows package requires a higher build number.'
    }
    foreach($name in $Manifest.Keys){
        if($Manifest[$name] -ne $Previous.hashes[$name]){throw 'Changed Windows files require a higher build number.'}
    }
}
