param([string]$Directory='', [switch]$VerifyOnly)
. "$PSScriptRoot/setup/download.ps1"
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$manifest=Get-Content "$root/assets/native/Ocr/models.json" -Raw | ConvertFrom-Json
if($manifest.version -notmatch '^[a-zA-Z0-9-]+$'){throw 'Invalid OCR model version'}
$target=if($Directory){[IO.Path]::GetFullPath($Directory)}else{Join-Path $root ".tools/ocr-models/$($manifest.version)"}
Import-Module "$PSScriptRoot/release-core.psm1" -Force
Assert-ReleasePath $root $target
if(!$VerifyOnly){New-Item -ItemType Directory -Force $target | Out-Null}
foreach($model in $manifest.models){
    if($model.name -notmatch '^[a-z-]+\.onnx$' -or $model.sha256 -notmatch '^[a-f0-9]{64}$' -or $model.revision -notmatch '^[a-f0-9]{40}$' -or $model.bytes -le 0){throw 'Invalid OCR model manifest'}
    $path=Join-Path $target $model.name
    $valid=(Test-Path -LiteralPath $path) -and (Get-Item -LiteralPath $path).Length -eq $model.bytes -and (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -eq $model.sha256
    if(!$valid){
        if($VerifyOnly){throw "Bundled OCR model missing or corrupt: $($model.name)"}
        # This download is build-time only. End-user installations never fetch models.
        $uri="https://huggingface.co/PaddlePaddle/$($model.repository)/resolve/$($model.revision)/inference.onnx"
        Get-MoriDownload $root $path $uri $model.sha256
        if((Get-Item -LiteralPath $path).Length -ne $model.bytes){throw "OCR model size mismatch: $($model.name)"}
    }
}
[pscustomobject]@{directory=$target;version=$manifest.version}
