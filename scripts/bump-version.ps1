#Requires -Version 7.2
# Keep the README badges in step with the catalog. Never stage, tag, build or publish.
[CmdletBinding(SupportsShouldProcess)]
param(
    [Parameter(Mandatory)][ValidateSet('windows','android','all')][string]$Target,
    [ValidateSet('build','patch','minor','major')][string]$Part='patch'
)
$ErrorActionPreference='Stop'
. "$PSScriptRoot/project-config.ps1"
$path=[IO.Path]::GetFullPath("$PSScriptRoot/../release-versions.json")
if((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint){
    throw 'Refusing a redirected release catalog.'
}
$text=[IO.File]::ReadAllText($path)
$before=ConvertFrom-MoriVersions $text
$next=ConvertFrom-MoriVersions $text
foreach($platform in 'windows','android'){
    if($Target -notin @('all',$platform)){continue}
    $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
    $item=$next.$platform
    $v=[version]$item.versionName
    $item.versionName=switch($Part){
        'major' { "$($v.Major+1).0.0" }
        'minor' { "$($v.Major).$($v.Minor+1).0" }
        'patch' { "$($v.Major).$($v.Minor).$($v.Build+1)" }
        'build' { $item.versionName }
    }
    $item.$field++
    Write-Output "$platform $($before.$platform.versionName)+$($before.$platform.$field) -> $($item.versionName)+$($item.$field)"
}
$json=($next | ConvertTo-Json -Depth 4).Replace("`r`n","`n")+"`n"
$null=Get-MoriVersionChanges $before (ConvertFrom-MoriVersions $json)
$badge=[IO.Path]::GetFullPath("$PSScriptRoot/../docs/versions.svg")
$changeBadge=$false
if(Test-Path -LiteralPath $badge -PathType Leaf){
    if((Get-Item -LiteralPath $badge).Attributes -band [IO.FileAttributes]::ReparsePoint){
        throw 'Refusing a redirected version badge.'
    }
    $original=[IO.File]::ReadAllText($badge)
    $updated=$original
    foreach($platform in 'windows','android'){
        $pattern=[regex]('(<text\b[^>]*\bid="'+$platform+'"[^>]*>)[0-9.]+(</text>)')
        if($pattern.Matches($updated).Count -ne 1){throw "Review $platform in docs/versions.svg"}
        $updated=$pattern.Replace($updated,{param($m) $m.Groups[1].Value+$next.$platform.versionName+$m.Groups[2].Value})
    }
    $changeBadge=$updated -cne $original
}
if($PSCmdlet.ShouldProcess($path,'Update release versions')){
    $temp=$path+'.'+[guid]::NewGuid().ToString('N')+'.tmp'
    try {
        [IO.File]::WriteAllText($temp,$json)
        if([IO.File]::ReadAllText($path) -cne $text){throw 'The release catalog changed. Review it before retrying.'}
        if($changeBadge){
            if([IO.File]::ReadAllText($badge) -cne $original){throw 'The version badge changed. Review it before retrying.'}
            [IO.File]::WriteAllText($badge,$updated)
        }
        try { [IO.File]::Move($temp,$path,$true) }
        catch {
            if($changeBadge -and [IO.File]::ReadAllText($badge) -ceq $updated){[IO.File]::WriteAllText($badge,$original)}
            throw
        }
    } finally { if([IO.File]::Exists($temp)){[IO.File]::Delete($temp)} }
}
