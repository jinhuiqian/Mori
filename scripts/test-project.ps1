param([switch]$Android,[switch]$GpuSoak,[string]$OutputDirectory='')
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Import-Module "$PSScriptRoot/release-core.psm1" -Force
$output = if($OutputDirectory){[IO.Path]::GetFullPath($OutputDirectory)}else{Join-Path $root ('artifacts/qa/regression/' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))}
Assert-ReleasePath $root $output
if(Test-Path -LiteralPath $output){throw 'Regression output directory must be new'}
New-Item -ItemType Directory -Path $output -Force | Out-Null
$sourceHash=Get-ReleaseSourceHash $root
$result=@{passed=$false;at=(Get-Date).ToString('o');sourceHash=$sourceHash;androidUnitTests=[bool]$Android;coreSpecialists=$false;gpuSoak=[bool]$GpuSoak;limitations='Controlled checks only; physical device, reboot, battery and audio/video acceptance remain separate'}
Push-Location $root
try {
    & "$PSScriptRoot/check-release.ps1"
    . "$PSScriptRoot/project-config.ps1"
    . "$PSScriptRoot/native-package.ps1"
    . "$PSScriptRoot/native-regression.ps1"
    & "$root/tests/ReleasePipeline/check.ps1" *> (Join-Path $output 'release-pipeline.log')
    Invoke-MoriNativeRegression -Root $root -OutputDirectory $output -Android:$Android -GpuSoak:$GpuSoak
    $result['native']=1
    $result.coreSpecialists=$true
    if((Get-ReleaseSourceHash $root) -ne $sourceHash){throw 'Sources changed during regression; run again on the final sources'}
    $result.passed=$true
    Write-Output "Regression passed: $output"
} catch { $result.error=$_.Exception.Message; throw }
finally { Write-ReleaseJson (Join-Path $output 'result.json') $result; Pop-Location }
