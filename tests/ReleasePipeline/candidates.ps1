#Requires -Version 7.2
# Small, offline watchpoints for the CI path. No SDK, certificate or deployment needed.
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
. "$root/scripts/project-config.ps1"
. "$root/scripts/package-integrity.ps1"
. "$root/scripts/signing.ps1"
. "$root/scripts/distribution.ps1"
. "$root/scripts/release-line.ps1"
$work=Join-Path $root ('.tools/candidate-tests/'+[guid]::NewGuid().ToString('N'))
function Require([bool]$ok,[string]$case){if(!$ok){throw "Failed: $case"}}
function Refuse([scriptblock]$task,[string]$why){
    try{& $task|Out-Null}catch{return}
    throw "Accepted $why"
}
$null=New-Item -ItemType Directory -Path "$work/scripts"
try {
    foreach($script in 'project-config','ci-plan','bump-version','release-line','signing'){
        Copy-Item -LiteralPath "$root/scripts/$script.ps1" -Destination "$work/scripts"
    }
    $catalog="$work/release-versions.json"
    $null=New-Item -ItemType Directory -Path "$work/docs"
    $badge="$work/docs/versions.svg"
    Copy-Item -LiteralPath "$root/docs/versions.svg" -Destination $badge
    $raw='{"windows":{"versionName":"1.9.0","buildNumber":9},"android":{"versionName":"1.0.0","versionCode":41}}'
    [IO.File]::WriteAllText($catalog,$raw)
    $pin='A'*64
    $baseline=ConvertFrom-MoriVersions $raw
    $initial=@{schema=1;packageName='dev.mori';androidCertificateSha256=$pin
        windows=@{versionName='1.9.0';buildNumber=9;published=$null}
        android=@{versionName='1.0.0';versionCode=41;published=$null}}|ConvertTo-Json -Depth 4
    $line=ConvertFrom-MoriReleaseLine $initial
    [IO.File]::WriteAllText("$work/release-line.json",$initial)
    git -C $work init -q
    if($LASTEXITCODE){throw 'Cannot create temporary tree'}
    git -C $work add -- release-versions.json release-line.json
    $base=git -C $work write-tree
    if($LASTEXITCODE -or !$base){throw 'Cannot read temporary tree'}
    $plan="$work/scripts/ci-plan.ps1"
    Require ((& $plan -Event push -BaseCommit $base) -ceq '[]') 'ordinary push'
    $unreleased=$initial.Replace('dev.mori','dev.example.preview')
    Refuse {ConvertFrom-MoriReleaseLine $unreleased} 'preview name in current release'
    $issued=$unreleased|ConvertFrom-Json
    $issued.android.published=@{commit='1'*40;checksum='2'*64;signer=$pin}
    Refuse {ConvertFrom-MoriReleaseLine ($issued|ConvertTo-Json -Depth 5) -PreviousRevision} 'renamed published package'
    [IO.File]::WriteAllText("$work/release-line.json",$unreleased)
    git -C $work add -- release-line.json
    $previewTree=git -C $work write-tree
    if($LASTEXITCODE -or !$previewTree){throw 'Missing pre-launch tree'}
    [IO.File]::WriteAllText("$work/release-line.json",$initial)
    Require ((& $plan -Event push -BaseCommit $previewTree) -ceq '[]') 'compare unpublished baseline'
    [IO.File]::WriteAllText("$work/release-line.json",$initial.Replace($pin,('B'*64)))
    Refuse {& $plan -Event push -BaseCommit $base} 'silent signing key change in CI'
    [IO.File]::WriteAllText("$work/release-line.json",$initial)
    & "$work/scripts/bump-version.ps1" -Target windows -Part minor -Confirm:$false | Out-Null
    $badgeXml=[xml][IO.File]::ReadAllText($badge)
    Require ($badgeXml.SelectSingleNode('//*[@id="windows"]').InnerText -eq '1.10.0' -and
             $badgeXml.SelectSingleNode('//*[@id="android"]').InnerText -eq '1.0.0') 'README shows both source versions'
    Require ((& $plan -Event push -BaseCommit $base) -ceq '["windows"]') 'one-platform push'
    Require ((& $plan -Event pull_request -BaseCommit $base) -ceq '[]') 'PR checks only'
    Require ((& $plan -Event workflow_dispatch -Requested android) -ceq '["android"]') 'manual selection'
    & "$work/scripts/bump-version.ps1" -Target android -Part build -Confirm:$false | Out-Null
    Require ((& $plan -Event push -BaseCommit $base) -ceq '["windows","android"]') 'multi-platform push'
    Require ((& $plan -Event push -BaseCommit $previewTree) -ceq '["windows","android"]') 'both builds on first package rename'
    $next=ConvertFrom-MoriVersions ([IO.File]::ReadAllText($catalog))
    Require ($next.windows.versionName -ceq '1.10.0' -and $next.android.versionCode -eq 42) 'version increments'
    $old=ConvertFrom-MoriVersions $raw
    Refuse {Get-MoriVersionChanges $next $old} 'downgrade'
    Refuse {Get-MoriVersionChanges $old (ConvertFrom-MoriVersions ($raw.Replace('1.9.0','1.9.1')))} 'version change without increment'
    Refuse {ConvertFrom-MoriVersions ($raw.Replace(':41',':1.5'))} 'non-integer code'

    $name='Mori-1.0.0-42-android-unsigned.apk'
    [IO.File]::WriteAllText("$work/$name",'candidate')
    $meta=@{file=$name;platform='android';version=$next.android;bytes=9;sha256=(Get-FileHash -LiteralPath "$work/$name").Hash}
    [IO.File]::WriteAllText("$work/android.json",($meta|ConvertTo-Json))
    Write-MoriChecksums $work $next android
    $digest=(Get-FileHash -LiteralPath "$work/SHA256SUMS").Hash
    $null=Test-MoriChecksums $work '' $digest
    Refuse {Test-MoriChecksums $work ('1'*40)} 'unrelated source commit'
    Refuse {Test-MoriChecksums $work '' ('0'*64)} 'incorrect independently supplied digest'
    [IO.File]::WriteAllText("$work/$name",'different')
    Refuse {Test-MoriChecksums $work} 'same-length alteration'
    [IO.File]::Delete("$work/$name")
    Refuse {Test-MoriChecksums $work} 'missing package'
    # Exercise distribution boundaries with metadata only. No signing key in CI.
    $client=[IO.File]::ReadAllText("$root/apps/android/app/src/main/java/dev/mori/UpdateManager.kt")
    Require ($client.Contains('"'+$script:MoriLegacySigner+'" in signatures(pkg)')) 'installed private channel matches release signer'
    Require ((Get-MoriPackageName @{versionName='1.10.0';platform='windows';build=10} distribution) -ceq
        'Mori-1.10.0-10-windows-x64.zip') 'stable Windows download name'
    Assert-MoriReleaseLine -Line $line -Target all -Versions $next -FirstRelease -AndroidCertificateSha256 $pin
    Refuse {Assert-MoriReleaseLine -Line $line -Target android -Versions $next -AndroidCertificateSha256 $pin} 'upgrade without baseline'
    Refuse {Assert-MoriReleaseLine -Line $line -Target windows -Versions $next -FirstRelease -PreviousDirectory $work} 'ambiguous first release'
    Refuse {Assert-MoriNextRelease $line $baseline android $true $pin} 'first build reuses a private version'
    Refuse {Assert-MoriNextRelease $line $next android $true ('B'*64)} 'wrong identity on first release'
    Assert-MoriAndroidIdentity $script:MoriLegacySigner -Legacy
    Refuse {Assert-MoriAndroidIdentity $script:MoriLegacySigner} 'private signer for distribution'
    Refuse {Assert-MoriAndroidIdentity ('A'*64) -Legacy} 'public signer for private upgrades'
    foreach($platform in 'windows','android'){
        Assert-MoriUpgradeStep $platform $next.$platform $old.$platform
        Refuse {Assert-MoriUpgradeStep $platform $next.$platform $next.$platform} 'reused build number'
        $backward=@{versionName='0.1.0';buildNumber=1000;versionCode=1000}
        Refuse {Assert-MoriUpgradeStep $platform $backward $old.$platform} 'version downgrade with higher build'
    }
    Refuse {Assert-MoriWindowsCredentials ('B'*40) 'http://timestamp.example.org'} 'insecure timestamp endpoint'
    $signed='Mori-1.0.0-42-android.apk'
    [IO.File]::WriteAllText("$work/$signed",'signed fixture')
    $details=[ordered]@{channel='distribution';sourceCommit=('a'*40);windows=$null;
        android=(New-MoriUpdateMetadata "$work/$signed" $next.android ('A'*64))}
    $details.android['file']=$signed
    [IO.File]::WriteAllText("$work/distribution.json",($details|ConvertTo-Json -Depth 6))
    Write-MoriChecksums $work $next android $details
    $index=Test-MoriChecksums $work ('a'*40)
    Assert-MoriDistributionRecord $index $details
    $digest=(Get-FileHash -LiteralPath "$work/SHA256SUMS").Hash
    $recorded=Update-MoriPublishedLine $line $index $digest
    Assert-MoriLineProgress $recorded $next $line
    Require ($null -eq $recorded.windows.published -and $recorded.android.versionCode -eq 42) 'separate mobile record'
    Assert-MoriNextRelease $recorded $next windows $true
    $later=ConvertFrom-MoriVersions ([IO.File]::ReadAllText($catalog))
    $later.android.versionCode++
    Assert-MoriNextRelease $recorded $later android $false $pin
    Refuse {Assert-MoriNextRelease $recorded $later android $true $pin} 'repeated first release'
    Refuse {Assert-MoriLineProgress $line $later $recorded} 'lost published anchor'
    Refuse {Update-MoriPublishedLine $recorded $index $digest} 'repeated release record'
    $pcIndex=@{channel='distribution';commit=('b'*40);packages=@(@{platform='windows';versionName='1.10.0';build=10})}
    $unsignedLine=Update-MoriPublishedLine $recorded $pcIndex ('C'*64) 'unsigned'
    Assert-MoriLineProgress $unsignedLine $next $recorded
    $both=Update-MoriPublishedLine $recorded $pcIndex ('C'*64) ('D'*40)
    $later.windows.buildNumber++
    Assert-MoriNextRelease $unsignedLine $later windows $false '' 'unsigned'
    Assert-MoriNextRelease $unsignedLine $later windows $false '' ('D'*40)
    Refuse {Assert-MoriNextRelease $both $later windows $false '' 'unsigned' ('D'*40)} 'signed Windows channel to unsigned'
    Refuse {Test-MoriDistribution -Directory $work -UnsignedWindows} 'unsigned Windows without an independent checksum'
    Refuse {Assert-MoriWindowsZip 'unused' @{signature='unsigned'} ''} 'unsigned Windows not explicitly selected'
    $pcIndex.packages[0].file='Mori-1.10.0-10-windows-x64.zip'
    $pcIndex.packages[0].sha256='E'*64
    $pcRecord=@{channel='distribution';sourceCommit=$pcIndex.commit;windows=@{
        file=$pcIndex.packages[0].file;versionName='1.10.0';buildNumber=10;sha256=('E'*64)
        signature='unsigned';thumbprint=$null;hashes=@{'Mori.exe'=('A'*64);'Mori-Setup.exe'=('B'*64)}
    }}
    Assert-MoriDistributionRecord $pcIndex $pcRecord
    $pcRecord.windows.hashes.Remove('Mori-Setup.exe')
    Assert-MoriDistributionRecord $pcIndex $pcRecord
    $pcRecord.windows.thumbprint='D'*40
    Refuse {Assert-MoriDistributionRecord $pcIndex $pcRecord} 'unsigned Windows with fake signer'
    Assert-MoriLineProgress $both $later $recorded
    Require ($both.android.published.checksum -ceq $digest) 'Windows update retains phone anchor'
    Refuse {Assert-MoriNextRelease $both $later windows $false '' ('E'*40)} 'silent Windows signer change'
    Assert-MoriNextRelease $both $later windows $false '' ('E'*40) ('D'*40)
    Refuse {Assert-MoriReleaseLine -Line $both -Target windows -Versions $later -PreviousDirectory $work -WindowsThumbprint ('D'*40)} 'unrelated signed batch'
    # Exercise the actual metadata and checksum path without a real signing key in CI.
    & {
        function Assert-MoriSignedAndroidPackage($Apk,$Package,$AndroidCertificateSha256) {
            if($Package.signerSha256 -ne $AndroidCertificateSha256){throw 'Wrong fixture identity'}
        }
        Assert-MoriReleaseLine -Line $both -Target android -Versions $later -PreviousDirectory $work -AndroidCertificateSha256 $pin
    }
    Refuse {Assert-MoriSignedAndroidPackage "$work/$signed" $details.android ('B'*64)} 'unexpected public Android signer'
    $details.android.packageName='dev.example.different'
    Refuse {Assert-MoriDistributionRecord $index $details} 'changed application ID'
    $details.android.packageName='dev.mori'
    $details.android.sha256='D'*64
    Refuse {Assert-MoriDistributionRecord $index $details} 'signed package digest mismatch'
    $details.android.sha256=$index.packages[0].sha256
    $details.sourceCommit='b'*40
    Refuse {Assert-MoriDistributionRecord $index $details} 'signed source mismatch'
    [IO.File]::AppendAllText("$work/distribution.json"," ")
    Refuse {Test-MoriChecksums $work} 'altered distribution manifest'
    Write-Output 'Offline version selection and checksum checks passed.'
} finally {
    $baseDir=[IO.Path]::GetFullPath((Join-Path $root '.tools/candidate-tests'))
    if((Split-Path (Resolve-Path -LiteralPath $work).Path -Parent) -ne $baseDir){throw 'Unexpected fixture directory.'}
    Remove-Item -LiteralPath $work -Recurse -Force
}
