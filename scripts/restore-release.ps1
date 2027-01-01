param([Parameter(Mandatory)][ValidatePattern('^[0-9]{8}-[0-9]{6}-[0-9]{3}-[a-f0-9]{8}$')][string]$ReleaseId,[switch]$NoStart)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
Import-Module "$PSScriptRoot/release-core.psm1" -Force
. "$PSScriptRoot/release-runtime.ps1"
$lock=Enter-ReleaseLock $root
try {
    $record=Join-Path $root ".tools/release-transactions/$ReleaseId/transaction.json"
    $journal=Get-Content -LiteralPath $record -Raw | ConvertFrom-Json
    $windows=@($journal.slots | Where-Object {$_.target -eq (Join-Path $root 'artifacts/windows')}).Count -gt 0
    Restore-ReleaseTransaction $root $record {if($windows){Stop-InstalledRelease $root}} {if($windows -and !$NoStart){Start-InstalledRelease $root}}
    if($windows -and !$NoStart){Test-InstalledRelease $root}
    Write-Output "Restored exact previous files from $record; source versions were not changed."
} finally {$lock.Dispose()}
