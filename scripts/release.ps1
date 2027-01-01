#Requires -Version 7.2
param([ValidateSet('windows','android','all')][string]$Target='all',
    [switch]$LegacyAndroid,[switch]$PrepareOnly,[switch]$NoStart,[switch]$GpuSoak,[switch]$KeepBackups,
    [string]$SigningKey=(Join-Path ([Environment]::GetFolderPath('UserProfile')) '.android/debug.keystore'))
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
if($Target -ne 'windows' -and !$LegacyAndroid){
    throw 'Private phone upgrades require -LegacyAndroid. Use sign-candidate.ps1 for distribution.'
}
. "$PSScriptRoot/release-policy.ps1"
Import-Module "$PSScriptRoot/release-core.psm1" -Force
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/release-runtime.ps1"
$lock=Enter-ReleaseLock $root
$id=(Get-Date -Format 'yyyyMMdd-HHmmss-fff')+'-'+[guid]::NewGuid().ToString('N').Substring(0,8)
$run=Join-Path $root "artifacts/qa/releases/$id"
$windows=$Target -ne 'android'
$android=$Target -ne 'windows'
try {
    foreach($record in Get-ChildItem -Path "$root/.tools/release-transactions/*/transaction.json" -ErrorAction SilentlyContinue) {
        $old=Get-Content -LiteralPath $record.FullName -Raw | ConvertFrom-Json
        if($old.state -in @('publishing','rollback-failed')){throw "Unresolved release: $($record.FullName). Run restore-release.ps1 first."}
    }
    New-Item -ItemType Directory -Force $run | Out-Null
    $versions=Get-MoriVersions
    $sourceFiles=Get-ReleaseSourceManifest $root
    $hash=Get-ReleaseSourceHash $root $sourceFiles
    $mode='native'
    $regression=Join-Path $run 'regression'
    & "$PSScriptRoot/test-project.ps1" -Android:$android -GpuSoak:$GpuSoak -OutputDirectory $regression
    $gate=Get-Content -LiteralPath (Join-Path $regression 'result.json') -Raw | ConvertFrom-Json
    $validateGate={
        param([string]$sourceHash)
        Assert-ReleaseGate $gate $sourceHash $android
        if($gate.native -ne 1){throw 'Missing native build and test evidence.'}
    }
    $bundle=Join-Path $root ".tools/staging/native-$id"
    Assert-ReleasePath $root $bundle
    New-Item -ItemType Directory -Path $bundle -ErrorAction Stop | Out-Null
    & $validateGate (Get-ReleaseSourceHash $root)

    $slots=@()
    if($windows) {
        $buildLog=Join-Path $run 'windows-build.log'
        if($PSVersionTable.PSVersion.Major -ge 7){
            & "$PSScriptRoot/build-windows.ps1" -StageOnly -CandidateDirectory $bundle *> $buildLog
        } else {
            & "$PSScriptRoot/build-windows.ps1" -StageOnly -CandidateDirectory $bundle > $buildLog
        }
        $candidate=Join-Path $bundle 'windows'
        & "$PSScriptRoot/check-release.ps1" -Artifacts -Target windows -WindowsDirectory $candidate
        $manifest=Get-ReleaseManifest $candidate
        $priorPath=Join-Path $root 'artifacts/windows-release.json'
        if(Test-Path -LiteralPath $priorPath){
            Assert-WindowsReleaseVersion $versions.windows $manifest (Read-ReleaseJson $priorPath)
        }
        $metadata=Join-Path $run 'windows-release.json'
        Write-ReleaseJson $metadata @{versionName=$versions.windows.versionName;buildNumber=$versions.windows.buildNumber;builtAt=(Get-Date).ToString('o');releaseId=$id;hashes=$manifest}
        $slots+=@{source=$candidate;target=(Join-Path $root 'artifacts/windows');manifest=$manifest}
        $slots+=@{source=$metadata;target=(Join-Path $root 'artifacts/windows-release.json');manifest=(Get-ReleaseManifest $metadata)}
    }
    if($android) {
        $androidLog=Join-Path $run 'android-build.log'
        if($PSVersionTable.PSVersion.Major -ge 7){
            & "$PSScriptRoot/build-android.ps1" -StageOnly -LegacyAndroid -SigningKey $SigningKey -CandidateDirectory $bundle *> $androidLog
        } else {
            & "$PSScriptRoot/build-android.ps1" -StageOnly -LegacyAndroid -SigningKey $SigningKey -CandidateDirectory $bundle > $androidLog
        }
        $candidate=Join-Path $bundle 'android'
        & "$PSScriptRoot/check-release.ps1" -Artifacts -Target android -AndroidDirectory $candidate -VerifySignature
        foreach($name in @('Mori.apk','release.json')) {
            $source=Join-Path $candidate $name
            $slots+=@{source=$source;target=(Join-Path $root "artifacts/$name");manifest=(Get-ReleaseManifest $source)}
        }
    }
    $validate={
        & $validateGate (Get-ReleaseSourceHash $root)
        foreach($slot in $slots){Assert-ReleaseManifest $slot.source $slot.manifest}
    }
    & $validate
    $summary=@{
        releaseId=$id;target=$Target;mode=$mode;sourceHash=$hash;versions=$versions
        prepared=$true;published=$false;runtimeChecked=$false;phoneInstallation='not-verified'
        candidates=$slots;regression=(Join-Path $regression 'result.json')
    }
    if($windows){
        $summary.windowsSourceFiles=$sourceFiles
    }
    Write-ReleaseJson (Join-Path $run 'release.json') $summary
    if($PrepareOnly){Write-Output "Verified candidates only: $run";return}
    if($windows){
        # Keep the running installation intact when the system prerequisite is missing.
        $probe=Start-Process -FilePath "$bundle/windows/Mori.exe" -ArgumentList '--check-runtime' -WindowStyle Hidden -PassThru -Wait
        if($probe.ExitCode -ne 0){throw 'Install or update the Microsoft Visual C++ x64 runtime before replacing Mori. See docs/guide.md.'}
    }
    $firstInstall=$windows -and !(Test-Path -LiteralPath (Join-Path $root 'artifacts/windows/Mori.exe'))
    $stop={if($windows){Stop-InstalledRelease $root}}
    $start={if($windows -and !$NoStart){Start-InstalledRelease $root -FirstInstall:$firstInstall}}
    $health={if($windows -and !$NoStart){Test-InstalledRelease $root}}
    $transaction=Invoke-ReleaseTransaction -Root $root -Directory (Join-Path $root ".tools/release-transactions/$id") -Slots $slots -Validate $validate -Stop $stop -Start $start -Health $health
    $summary.published=$true
    $summary.runtimeChecked=$windows -and !$NoStart
    $summary.transaction=$transaction
    Write-ReleaseJson (Join-Path $run 'release.json') $summary
    Write-Output "Published $Target; evidence and retained backup: $run"
    if($summary.runtimeChecked -and !$KeepBackups){
        try { Remove-ReleaseExpiredBackups -Root $root -ReleaseId $id }
        catch { Write-Warning "Backup retention skipped: $($_.Exception.Message)" }
    }
} finally { $lock.Dispose() }
