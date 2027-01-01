#Requires -Version 7.2
# Assemble local launch materials and the verified upload set. Never publish or edit the live READMEs.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Directory,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}\z')][string]$ExpectedCommit,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}\z')][string]$ExpectedChecksumHash
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
. "$PSScriptRoot/package-integrity.ps1"
. "$PSScriptRoot/project-config.ps1"
. "$PSScriptRoot/signing.ps1"
. "$PSScriptRoot/distribution.ps1"
. "$PSScriptRoot/release-line.ps1"
Import-Module "$PSScriptRoot/release-core.psm1" -Force
$line=Get-MoriReleaseLine
$index=Test-MoriDistribution -Directory $Directory -ExpectedCommit $ExpectedCommit `
    -ExpectedChecksumHash $ExpectedChecksumHash -UnsignedWindows -AndroidCertificateSha256 $line.androidCertificateSha256
$catalog=Get-MoriVersions
$version=$catalog.windows.versionName
$base='https://github.com/jinhuiqian/Mori'
$links=@{}
$downloads=@{}
$checks=@()
foreach($key in 'windows','android'){
    $item=$index.packages|Where-Object platform -eq $key
    $field=if($key -eq 'windows'){'buildNumber'}else{'versionCode'}
    if(!$item -or $item.versionName -cne $version -or $catalog.$key.versionName -cne $version -or
        $catalog.$key.$field -ne $item.build){throw "Wrong $key build for v$version."}
    # Keep the verified input's internal build ID. Public names follow the tag.
    $downloads[$key]=if($key -eq 'windows'){"Mori-$version-windows-x64.zip"}else{"Mori-$version-android.apk"}
    $url="$base/releases/download/v$version/$($downloads[$key])"
    $size=([double]$item.bytes / 1MB).ToString('0.0',[cultureinfo]::InvariantCulture)
    $label=if($key -eq 'windows'){'Windows x64 · ZIP'}else{'Android 10+ · APK'}
    $links[$key]="[$label · $size MiB]($url)"
    $checks+="$($item.sha256.ToLowerInvariant())  $($downloads[$key])"
}
if((Get-MoriCleanRevision $root) -cne $ExpectedCommit){throw 'Use the clean commit that produced the packages.'}
$batch="v$version-$($catalog.windows.buildNumber)-$($catalog.android.versionCode)-$($ExpectedCommit.Substring(0,7))"
$folder=Join-Path $root "artifacts/launch/$batch"
Assert-ReleasePath $root $folder
$null=[IO.Directory]::CreateDirectory($folder)
function Write-MoriLaunchCopy([string]$Name,[string]$Text){
    [IO.File]::WriteAllText((Join-Path $folder $Name),$Text.Replace("`r`n","`n").TrimEnd()+"`n",[Text.UTF8Encoding]::new($false))
}
$body=@"
**$($links.windows)**　·　**$($links.android)**

Windows 请完整解压，双击 ``Mori.exe`` 即可启动。

<details>
<summary>SHA-256</summary>

``````text
$($checks -join [char]10)
``````

</details>
"@
Write-MoriLaunchCopy 'RELEASE.md' $body
foreach($locale in 'zh','en'){
    $isZh=$locale -eq 'zh'
    $file=if($isZh){'README.md'}else{'README.en.md'}
    $preview=[IO.File]::ReadAllText("$root/$file")
    $extra=if($isZh){
        "<a href=""#安装与更新"">安装说明</a> · <a href=""docs/guide.md"">使用指南</a> · <a href=""README.en.md"" lang=""en"">English</a>"
    }else{
        "<a href=""#install-and-update"">Install</a> · <a href=""docs/guide.md#quick-start"">Guide</a> · <a href=""README.md"" lang=""zh-CN"">中文</a>"
    }
    $buttons=foreach($key in 'windows','android'){
        $label=if($isZh){'下载'}else{'Download'}
        $platform=if($key -eq 'windows'){'Windows x64 ZIP'}else{'Android APK'}
        $hint=if($key -eq 'windows'){'Windows x64 · ZIP'}else{'Android 10+ · APK'}
        $asset=$downloads[$key]
        "<a href=""$base/releases/download/v$version/$asset"" title=""$label $hint""><img width=""158"" src=""docs/showcase/download-$key.svg"" alt=""$label $platform""></a>"
    }
    $blocks=@{
        install=('<p align="center">'+"`n  "+($buttons -join "`n  ")+"<br>`n  $extra`n</p>")
        availability=if($isZh){"[查看 Mori $version 发行说明与 SHA-256 校验值]($base/releases/tag/v$version)"}else{"[Mori $version release notes and SHA-256 checksums]($base/releases/tag/v$version)"}
    }
    foreach($key in $blocks.Keys){
        $rx=[regex]("(?s)<!-- mori:$($key):start -->.*?<!-- mori:$($key):end -->")
        if($rx.Matches($preview).Count -ne 1){throw "Missing or repeated $key in $file"}
        $preview=$rx.Replace($preview,"<!-- mori:$($key):start -->`n"+$blocks[$key]+"`n<!-- mori:$($key):end -->")
    }
    Write-MoriLaunchCopy $file $preview
}
# Preserve the full verification bundle locally. Only these two files go to GitHub.
$assets=Join-Path $folder 'packages'
Assert-ReleasePath $root $assets
$null=[IO.Directory]::CreateDirectory($assets)
$names=@($downloads.Values)
if($names.Count -ne 2 -or @(Get-ChildItem -Force -LiteralPath $assets |Where-Object {
    $_.Name -cnotin $names -or $_.PSIsContainer -or ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
}).Count){throw 'Unexpected entry in the upload folder.'}
foreach($item in $index.packages){
    $dest=Join-Path $assets $downloads[$item.platform]
    Copy-Item -LiteralPath (Join-Path $Directory $item.file) -Destination $dest -Force
    if((Get-ReleaseFileSha256 $dest) -ne $item.sha256){throw 'Copied package checksum mismatch.'}
}
if((Get-ReleaseFileSha256 "$Directory/SHA256SUMS") -ne $ExpectedChecksumHash){throw 'Wrong distribution manifest.'}
Write-Output "Local release materials: $folder. Upload only the ZIP and APK in $assets. No upload, tag or publication."
