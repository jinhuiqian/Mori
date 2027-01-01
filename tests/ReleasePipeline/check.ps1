$ErrorActionPreference='Stop'
$repo=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
Import-Module "$repo/scripts/release-core.psm1" -Force
. "$repo/scripts/release-policy.ps1"
. "$repo/scripts/release-runtime.ps1"
$sandbox=Join-Path $repo ('.tools/release-tests/'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $sandbox | Out-Null
$checks=0
function Check([bool]$Condition,[string]$Name){if(!$Condition){throw "FAIL $Name"};$script:checks++;Write-Output "PASS $Name"}
function Reject([scriptblock]$Action,[string]$Name){$failed=$false;try{& $Action | Out-Null}catch{$failed=$true};Check $failed $Name}
function Put([string]$Path,[string]$Text){New-Item -ItemType Directory -Force (Split-Path $Path -Parent) | Out-Null;[IO.File]::WriteAllText($Path,$Text)}
function Fixture {
    $root=Join-Path $sandbox ([guid]::NewGuid().ToString('N'))
    $slots=@()
    foreach($name in @('windows/app.bin','windows-release.json','Mori.apk','release.json')){Put (Join-Path $root "live/$name") "old-$name";Put (Join-Path $root "candidate/$name") "new-$name"}
    Put (Join-Path $root 'live/windows/obsolete.bin') 'old-only'
    Put (Join-Path $root 'profile/pairing.bin') 'untouched'
    foreach($name in @('windows','windows-release.json','Mori.apk','release.json')) {
        $source=Join-Path $root "candidate/$name"
        $slots+=@{source=$source;target=(Join-Path $root "live/$name");manifest=(Get-ReleaseManifest $source)}
    }
    return @{root=$root;slots=$slots;old=(Get-ReleaseManifest (Join-Path $root 'live'));transaction=(Join-Path $root 'transaction')}
}
function Publish-RetentionFixture([string]$Root,[string]$Id,[string]$Target) {
    $stage=Join-Path $Root 'candidate'
    $names=@()
    if($Target -ne 'android'){
        Put (Join-Path $stage 'windows/Mori.exe') "Windows $Id"
        Write-ReleaseJson (Join-Path $stage 'windows-release.json') @{releaseId=$Id;hashes=(Get-ReleaseManifest (Join-Path $stage 'windows'))}
        $names+=@('windows','windows-release.json')
    }
    if($Target -ne 'windows'){
        Put (Join-Path $stage 'Mori.apk') "Android $Id"
        Put (Join-Path $stage 'release.json') "Android metadata $Id"
        $names+=@('Mori.apk','release.json')
    }
    $slots=@(foreach($name in $names){
        $source=Join-Path $stage $name
        @{source=$source;target=(Join-Path $Root "artifacts/$name");manifest=(Get-ReleaseManifest $source)}
    })
    $batch=Join-Path $Root ".tools/release-transactions/$Id"
    $record=Invoke-ReleaseTransaction -Root $Root -Directory $batch -Slots $slots
    $report=Join-Path $Root "artifacts/qa/releases/$Id/release.json"
    Put $report (@{releaseId=$Id;target=$Target;published=$true;runtimeChecked=$false} | ConvertTo-Json)
    return @{id=$Id;record=$record;backup=(Join-Path $batch 'backup');report=$report}
}
try {
    foreach($phase in @('backed-up','installed-0','installed-1','installed-2','installed-3','healthy')) {
        $f=Fixture
        $script:phaseHit=$false
        Reject {Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots -Checkpoint {param($at) if($at -eq $phase){$script:phaseHit=$true;throw 'injected failure'}}} "failure at $phase propagates"
        Check $script:phaseHit "fault really reached $phase"
        Assert-ReleaseManifest (Join-Path $f.root 'live') $f.old
        Check $true "all artifacts and metadata restored after $phase"
        Check ((Get-Content (Join-Path $f.root 'profile/pairing.bin')) -eq 'untouched') 'profile unchanged'
    }
    $f=Fixture
    $script:starts=0
    Reject {Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots -Start {$script:starts++} -Health {throw 'startup failure'}} 'failed startup rejects release'
    Assert-ReleaseManifest (Join-Path $f.root 'live') $f.old
    Check ($script:starts -eq 2) 'failed new runtime triggers old runtime restart'

    $f=Fixture
    $record=Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots
    foreach($slot in $f.slots){Assert-ReleaseManifest $slot.target $slot.manifest}
    Check (!(Test-Path (Join-Path $f.root 'live/windows/obsolete.bin'))) 'new directory has no stale DLLs'
    Check ((Get-Content $record -Raw | ConvertFrom-Json).state -eq 'committed') 'successful transaction recorded'
    # A process crash leaves publishing on disk; next invocation can restore it.
    $journal=Read-ReleaseJson $record
    $journal.state='publishing';Write-ReleaseJson $record $journal
    Restore-ReleaseTransaction $f.root $record
    Assert-ReleaseManifest (Join-Path $f.root 'live') $f.old
    Check $true 'interrupted transaction restores complete old release'
    Reject {Restore-ReleaseTransaction $f.root $record} 'already restored record rejected'

    $f=Fixture
    Put (Join-Path $f.root 'candidate/windows/app.bin') 'tampered'
    Reject {Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots} 'candidate hash drift rejected before mutation'
    Assert-ReleaseManifest (Join-Path $f.root 'live') $f.old
    $f=Fixture
    Reject {Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots -Checkpoint {param($at) if($at -eq 'backed-up'){Put (Join-Path $f.root 'candidate/release.json') 'edited'}}} 'late candidate drift rejected before stop'
    Assert-ReleaseManifest (Join-Path $f.root 'live') $f.old
    $f=Fixture
    $record=Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots
    $new=Get-ReleaseManifest (Join-Path $f.root 'live')
    Put (Join-Path $f.transaction 'backup/0/app.bin') 'bad backup'
    Reject {Restore-ReleaseTransaction $f.root $record} 'corrupt backup rejected before restore'
    Assert-ReleaseManifest (Join-Path $f.root 'live') $new
    Check $true 'bad backup leaves installed files intact'

    $f=Fixture
    $f.slots[0].source=Join-Path $f.root 'missing'
    Reject {Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots} 'missing candidate rejected'
    $f=Fixture
    $f.slots[0].target=Join-Path $sandbox 'outside-fixture'
    Reject {Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots} 'outside target rejected'
    $f=Fixture
    $link=Join-Path $f.root 'linked'
    New-Item -ItemType Junction -Path $link -Target (Join-Path $f.root 'candidate') | Out-Null
    try{Reject {Assert-ReleasePath $f.root (Join-Path $link 'new/child')} 'junction ancestor rejected'}finally{[IO.Directory]::Delete($link)}

    $f=Fixture
    $lock=Enter-ReleaseLock $f.root
    try{Reject {$other=Enter-ReleaseLock $f.root;$other.Dispose()} 'concurrent publisher rejected'}finally{$lock.Dispose()}
    $lock=Enter-ReleaseLock $f.root;$lock.Dispose();Check $true 'lock released after completion'
    $gate=@{passed=$true;sourceHash='a';coreSpecialists=$true;androidUnitTests=$false}
    Assert-ReleaseGate $gate 'a' $false
    Reject {Assert-ReleaseGate $gate 'b' $false} 'stale source gate rejected'
    Reject {Assert-ReleaseGate $gate 'a' $true} 'Android requires JVM gate'
    $gate.passed=$false
    Reject {Assert-ReleaseGate $gate 'a' $false} 'failed gate rejected'
    $sourceRoot=Join-Path $sandbox 'source'
    foreach($name in @('apps','scripts','tests')){Put (Join-Path $sourceRoot "$name/source.txt") 'source'}
    Put (Join-Path $sourceRoot 'release-versions.json') '{}'
    $fingerprint=Get-ReleaseSourceHash $sourceRoot
    Put (Join-Path $sourceRoot 'apps/build/generated.txt') 'generated'
    Put (Join-Path $sourceRoot 'apps/rust/mori-android/target/debug/deps/cache.bin') 'generated'
    Check ((Get-ReleaseSourceHash $sourceRoot) -eq $fingerprint) 'build output does not invalidate source gate'
    Put (Join-Path $sourceRoot 'apps/source.txt') 'edited'
    Check ((Get-ReleaseSourceHash $sourceRoot) -ne $fingerprint) 'source edit invalidates gate'
    foreach($path in @('apps/rust/mori-windows/src/bin/mori.rs','apps/rust/mori-windows/native/vox/bridge.cpp','apps/rust/mori-windows/native/vox/memory.patch','assets/native/Ocr/models.json')){
        $previousHash=Get-ReleaseSourceHash $sourceRoot
        Put (Join-Path $sourceRoot $path) 'native input'
        Check ((Get-ReleaseSourceHash $sourceRoot) -ne $previousHash) "native source edit invalidates gate: $path"
    }

    Reject {Assert-ReleaseGate @{passed=$true;sourceHash='a';mode='windows-ui'} 'a' $false} 'UI-only evidence cannot satisfy full regression'

    Reject {Assert-ReleaseVersion @{versionCode=90;sha256='new'} @{versionCode=90;sha256='old'}} 'changed same-version APK rejected'
    Reject {Assert-ReleaseVersion @{versionCode=89;sha256='old'} @{versionCode=90;sha256='old'}} 'Android downgrade rejected'

    $f=Fixture
    foreach($slot in $f.slots){$slot.target=Join-Path $f.root ('fresh/'+(Split-Path $slot.target -Leaf))}
    Reject {Invoke-ReleaseTransaction -Root $f.root -Directory $f.transaction -Slots $f.slots -Health {throw 'first install fails'}} 'first install rollback supported'
    Check (@($f.slots | Where-Object {Test-Path -LiteralPath $_.target}).Count -eq 0) 'failed first install leaves no partial artifacts'

    Reject {Assert-ReleaseVersion @{versionCode=91;signerSha256='new'} @{versionCode=90;signerSha256='old'}} 'Android signer cannot silently change'
    $oldWin=@{buildNumber=9;versionName='1.0.0';hashes=@{'Mori.exe'='before'}}
    Reject {Assert-WindowsReleaseVersion @{buildNumber=8} @{} $oldWin} 'Windows downgrade rejected'
    Reject {Assert-WindowsReleaseVersion @{buildNumber=9;versionName='1.0.0'} @{'Mori.exe'='after'} $oldWin} 'Windows same-build replacement rejected'

    $refused=Fixture
    $script:stops=0
    Reject {Invoke-ReleaseTransaction $refused.root $refused.transaction $refused.slots -Stop {$script:stops++;throw 'busy'}} 'busy workspace refuses update'
    Check ($script:stops -eq 1 -and (Read-ReleaseJson (Join-Path $refused.transaction 'transaction.json')).state -eq 'stop-failed') 'a failed stop never attempts a second shutdown'
    Assert-ReleaseManifest (Join-Path $refused.root 'live') $refused.old
    $managed=Join-Path $sandbox 'managed'
    $app=Join-Path $managed 'artifacts/windows'
    $cand=Join-Path $managed 'candidate/windows'
    Put "$app/Mori.exe" 'old'
    Put "$app/msvcp140.dll" 'old runtime'
    Put "$app/assets/icon.png" 'old icon'
    $owned=Get-ReleaseManifest $app
    Write-ReleaseJson "$managed/artifacts/windows-release.json" @{hashes=$owned}
    Put "$app/MoriData/todo/list.bin" 'first task'
    Put "$app/user/favorite.txt" 'saved file'
    Put "$managed/artifacts/MoriData/Translation/model.gguf" 'weights'
    Put "$managed/profile/pairing.bin" 'phone'
    Put "$cand/Mori.exe" 'new'
    Put "$cand/Mori-Setup.exe" 'launcher'
    Put "$cand/assets/icon.png" 'new icon'
    $plan=@(@{source=$cand;target=$app;manifest=(Get-ReleaseManifest $cand)})
    Put "$app/Mori-Setup.exe" 'unmanaged collision'
    Reject {Invoke-ReleaseTransaction $managed "$managed/blocked" $plan} 'unknown files are not overwritten'
    Check ((Get-Content "$app/Mori-Setup.exe") -eq 'unmanaged collision') 'existing collision kept'
    [IO.File]::Delete("$app/Mori-Setup.exe")
    Reject {Invoke-ReleaseTransaction $managed "$managed/failed" $plan -Health {throw 'bad boot'}} 'failed managed update rolls back'
    Check ((Get-Content "$app/Mori.exe") -eq 'old' -and (Get-Content "$app/MoriData/todo/list.bin") -eq 'first task') 'failed startup keeps old app and tasks'
    $record=Invoke-ReleaseTransaction $managed "$managed/ok" $plan
    Check ((Get-Content "$app/Mori.exe") -eq 'new' -and !(Test-Path "$app/msvcp140.dll")) 'only managed obsolete VC files removed'
    Check (!(Test-Path "$managed/ok/backup/0/MoriData") -and !(Test-Path "$managed/ok/backup/0/user")) 'program backup excludes personal files'
    Put "$app/MoriData/todo/list.bin" 'task after upgrade'
    Restore-ReleaseTransaction $managed $record
    Check ((Get-Content "$app/MoriData/todo/list.bin") -eq 'task after upgrade' -and
        (Get-Content "$app/user/favorite.txt") -eq 'saved file' -and
        (Get-Content "$managed/artifacts/MoriData/Translation/model.gguf") -eq 'weights' -and
        (Get-Content "$managed/profile/pairing.bin") -eq 'phone') 'rollback preserves latest personal data and pairing'
    Check ((Get-Content "$app/msvcp140.dll") -eq 'old runtime' -and !(Test-Path "$app/Mori-Setup.exe")) 'rollback restores previous program files only'

    $retentionRoot=Join-Path $sandbox 'retention'
    foreach($name in @('windows/Mori.exe','Mori.apk','release.json')){
        Put (Join-Path $retentionRoot "artifacts/$name") "original $name"
    }
    Write-ReleaseJson (Join-Path $retentionRoot 'artifacts/windows-release.json') @{releaseId='original';hashes=(Get-ReleaseManifest (Join-Path $retentionRoot 'artifacts/windows'))}
    $sdk=Join-Path $retentionRoot '.tools/android-sdk/package.xml'
    Put $sdk 'retained SDK'
    $retentionLock=Enter-ReleaseLock $retentionRoot
    try {
        $batches=@()
        $sequence=@('all','windows','all','windows','android','windows')
        for($i=0;$i -lt $sequence.Count;$i++){
            $id='20261120-1200{0:00}-000-1234abcd' -f $i
            $batches+=Publish-RetentionFixture $retentionRoot $id $sequence[$i]
        }
        $latest=$batches[-1]
        Remove-ReleaseExpiredBackups $retentionRoot $latest.id
        Check (Test-Path -LiteralPath $batches[0].backup) 'no successful startup check means no retention'
        Remove-ReleaseExpiredBackups $retentionRoot $batches[4].id
        Check (Test-Path -LiteralPath $batches[0].backup) 'Android-only publication defers retention until a checked Windows release'
        $report=Read-ReleaseJson $latest.report
        $report.published=$false
        $report.runtimeChecked=$true
        Write-ReleaseJson $latest.report $report
        Remove-ReleaseExpiredBackups $retentionRoot $latest.id
        Check (Test-Path -LiteralPath $batches[0].backup) 'an unpublished report cannot prune backups'
        $report.published=$true
        Write-ReleaseJson $latest.report $report
        $incomplete=Join-Path $retentionRoot '.tools/release-transactions/20261119-120000-000-1234abcd'
        Put (Join-Path $incomplete 'backup/sentinel.bin') 'incomplete transaction backup'
        Write-ReleaseJson (Join-Path $incomplete 'transaction.json') @{state='preparing';slots=@()}
        $links=Join-Path $batches[1].backup '0/linked-sdk'
        $sdkDirectory=Split-Path $sdk -Parent
        New-Item -ItemType Junction -Path $links -Target $sdkDirectory | Out-Null
        $artifacts=Join-Path $retentionRoot 'artifacts'
        $currentFiles=Get-ReleaseManifest $artifacts
        $journals=@($batches|ForEach-Object {(Get-FileHash -LiteralPath $_.record).Hash})
        try{
            Remove-ReleaseExpiredBackups $retentionRoot $latest.id
            Check (!(Test-Path -LiteralPath $batches[0].backup)) 'old mixed backup is removed after the checked publish'
            Check ((Test-Path -LiteralPath $batches[1].backup) -and (Get-Content -LiteralPath $sdk) -eq 'retained SDK') 'a linked backup cannot reach the SDK'
        }finally{[IO.Directory]::Delete($links)}
        Remove-ReleaseExpiredBackups $retentionRoot $latest.id
        Check (!(Test-Path -LiteralPath $batches[1].backup)) 'old Windows backup is removed without its journal'
        Check (@($batches[2..5]|Where-Object {Test-Path -LiteralPath $_.backup}).Count -eq 4) 'two batches per platform survive with mixed transactions intact'
        $combined=Read-ReleaseJson $batches[2].record
        foreach($slot in $combined.slots){Assert-ReleaseManifest $slot.backup $slot.previous}
        Check $true 'all slots of a retained mixed batch remain restorable'
        Check (Test-Path -LiteralPath (Join-Path $incomplete 'backup/sentinel.bin')) 'cleanup keeps incomplete transactions'
        Reject {Restore-ReleaseTransaction $retentionRoot $batches[0].record} 'expired backup rejects restore before touching installed packages'
        Assert-ReleaseManifest $artifacts $currentFiles
        Check $true 'installed files and publication reports stay intact'
        Check (((@($batches|ForEach-Object {(Get-FileHash -LiteralPath $_.record).Hash})) -join ',') -eq ($journals -join ',')) 'all transaction journals stay intact'
    } finally { $retentionLock.Dispose() }
    Write-Output "$checks release pipeline checks passed"
} finally {
    Assert-ReleasePath $repo $sandbox
    Remove-Item -LiteralPath $sandbox -Recurse -Force
}
