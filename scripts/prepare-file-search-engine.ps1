param([string]$Directory='', [switch]$VerifyOnly)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/setup/download.ps1"
$root=[IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$target=if($Directory){[IO.Path]::GetFullPath($Directory)}else{Join-Path $root '.tools/file-search-engine/1.4.1.1032'}
Import-Module "$PSScriptRoot/release-core.psm1" -Force
Assert-ReleasePath $root $target
$hash='F191F756996A14A11E5445FA7103D302EFD510CF2FBF920E6C0C8ED51D512E36'
$exe=Join-Path $target 'Everything.exe'
$lang=Join-Path $target 'Everything.lng'
$langHash='84E0AE09A9E268424CE85A85135C704C534FF60F92E150413B9DF05A88979BE7'
if(!(Test-Path -LiteralPath $exe) -or (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $hash -or
   !(Test-Path -LiteralPath $lang) -or (Get-FileHash -LiteralPath $lang).Hash -ne $langHash){
 if($VerifyOnly){throw 'Bundled file search engine is missing or corrupt'}
 $zip=Join-Path $root '.tools/everything/Everything-1.4.1.1032.x64.zip'
 New-Item -ItemType Directory -Force (Split-Path $zip -Parent),$target | Out-Null
 Get-MoriDownload $root $zip 'https://www.voidtools.com/Everything-1.4.1.1032.x64.zip' '698DF475EC44E638F66F1B6A32D28FEA613CEC78D3B6310E6ABE53431EEB940C'
 Expand-Archive -LiteralPath $zip -DestinationPath $target -Force
 if((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $hash){throw 'File search executable integrity check failed'}
 if((Get-FileHash -LiteralPath $lang).Hash -ne $langHash){throw 'File search language pack integrity check failed'}
}
if(!$VerifyOnly){
 $signature=Get-AuthenticodeSignature -LiteralPath $exe
 if($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'CN=voidtools PTY LTD'){throw 'File search signature verification failed'}
}
# The pinned portable ZIP has no standalone notice. Compare the full MIT
# and PCRE text embedded in the actual executable, also on offline upgrades.
$license=Join-Path $root 'assets/native/FileSearch/License.txt'
$bytes=[Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
$anchor=$bytes.IndexOf('Permission is hereby granted',[StringComparison]::Ordinal)
if($anchor -lt 0){throw 'Review the new Everything license format.'}
$start=$bytes.LastIndexOf([char]0,$anchor)+1
$end=$bytes.IndexOf([char]0,$anchor)
if($end -le $start -or ($bytes.Substring($start,$end-$start).Trim() -replace '\s+',' ') -cne
    ([IO.File]::ReadAllText($license).Trim() -replace '\s+',' ')){
 throw 'The bundled Everything and PCRE notices differ from the selected executable.'
}
if(!$VerifyOnly){Copy-Item -LiteralPath $license -Destination (Join-Path $target 'License.txt') -Force}
[pscustomobject]@{directory=$target;version='1.4.1.1032'}
