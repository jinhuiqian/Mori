#Requires -Version 7.2
# Keep the event policy independent of GitHub's expression language.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateSet('push','pull_request','workflow_dispatch')][string]$Event,
    [string]$BaseCommit,
    [string]$Requested
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/signing.ps1"
. "$PSScriptRoot/release-line.ps1"
$root=Split-Path $PSScriptRoot -Parent
$versions=Get-MoriVersions
$line=Get-MoriReleaseLine
$priorLine=$null
$targets=@()
# A forced push of a new root has no predecessor in a full checkout.
# Apply first-push checks only for that event. Normal pushes still require the base.
if($Event -eq 'push' -and $env:GITHUB_EVENT_NAME -eq 'push' -and $env:GITHUB_EVENT_PATH -and
   $BaseCommit -cmatch '^[a-f0-9]{40}$'){
    $push=Get-Content -LiteralPath $env:GITHUB_EVENT_PATH -Raw | ConvertFrom-Json
    if($push.forced -and $push.before -ceq $BaseCommit -and $push.after -ceq $env:GITHUB_SHA -and
       (git -C $root rev-parse --is-shallow-repository) -ceq 'false' -and
       (git -C $root rev-list --parents -1 HEAD) -ceq $push.after){
        $BaseCommit=$null
    }
}
if($Event -eq 'workflow_dispatch'){
    if($Requested -cnotin @('all','windows','android')){throw 'Select windows, android or all.'}
    $targets=@('windows','android' | Where-Object {$Requested -in @('all',$_)})
}elseif($BaseCommit -and $BaseCommit -notmatch '^0{40}$'){
    if($BaseCommit -cnotmatch '^[a-f0-9]{40}$'){throw 'Invalid base commit.'}
    $anchor=git -C $root ls-tree --name-only $BaseCommit -- release-line.json
    if($LASTEXITCODE){throw 'Unable to check the previous signing history.'}
    if($anchor){
        $history=git -C $root show "$($BaseCommit):release-line.json"
        if($LASTEXITCODE){throw 'Unable to read the previous signing history.'}
        $priorLine=ConvertFrom-MoriReleaseLine ($history -join ' ') -PreviousRevision
    }
    # Use the push's prior tip, not HEAD^ (a push can contain multiple commits).
    $existed=git -C $root ls-tree --name-only $BaseCommit -- release-versions.json
    if($LASTEXITCODE){throw 'Missing base commit. Fetch the complete push history.'}
    if($existed){
        $prior=git -C $root show "$($BaseCommit):release-versions.json"
        if($LASTEXITCODE){throw 'Cannot read the previous version catalog.'}
        $changed=@(Get-MoriVersionChanges (ConvertFrom-MoriVersions ($prior -join ' ')) $versions)
        if($Event -eq 'push'){$targets=$changed}
    }
}
Assert-MoriLineProgress $line $versions $priorLine
# Only these fixed values reach the job matrix. A first push just checks the tree.
ConvertTo-Json -InputObject $targets -Compress
