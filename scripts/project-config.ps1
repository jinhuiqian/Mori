# Shared, read-only configuration. Dot-sourcing this file does not change the environment.
function ConvertFrom-MoriVersions([string]$Text) {
    # Reject ambiguous JSON (duplicate keys, quoted numbers, floats, missing platforms).
    $document=[Text.Json.JsonDocument]::Parse($Text,[Text.Json.JsonDocumentOptions]::new())
    try {
        $data=$document.RootElement
        if(@($data.EnumerateObject()).Count -ne 2){throw 'Expected windows and android versions.'}
        $result=[ordered]@{}
        foreach($platform in 'windows','android'){
            $win=$platform -eq 'windows'
            $key=if($win){'buildNumber'}else{'versionCode'}
            $item=$data.GetProperty($platform)
            if(@($item.EnumerateObject()).Count -ne 2){throw "Unexpected fields in $platform version."}
            $name=$item.GetProperty('versionName').GetString()
            $number=$item.GetProperty($key).GetInt32()
            if($name -cnotmatch '^(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}\z' -or
                $name.Length -gt 40 -or !($name -as [version]) -or
                ($win -and ($name.Split('.') | Where-Object {[long]$_ -gt 65535})) -or
                $number -lt 1 -or $number -gt 2100000000 -or ($win -and $number -gt 65535)){
                throw "Invalid $platform release version: check versionName and $key."
            }
            $result[$platform]=[pscustomobject][ordered]@{versionName=$name; $key=$number}
        }
        return [pscustomobject]$result
    } finally { $document.Dispose() }
}

function Get-MoriVersions {
    $file=Join-Path $PSScriptRoot '../release-versions.json'
    ConvertFrom-MoriVersions ([IO.File]::ReadAllText($file))
}

function Get-MoriVersionChanges($Previous,$Current) {
    foreach($platform in 'windows','android'){
        $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
        $old=$Previous.$platform
        $new=$Current.$platform
        if([version]$new.versionName -lt [version]$old.versionName -or $new.$field -lt $old.$field){
            throw "$platform release version must not decrease."
        }
        if($new.$field -gt $old.$field){ $platform }
        elseif($new.versionName -ne $old.versionName){ throw "Increase $platform $field with versionName." }
    }
}

function Get-MoriJavaHome {
    param([switch]$Optional)
    $candidates = @((Join-Path $PSScriptRoot '../.tools/jdk-21'), $env:JAVA_HOME)
    foreach ($javac in (Get-Command javac.exe -All -ErrorAction SilentlyContinue)) {
        $candidates += Split-Path (Split-Path $javac.Source -Parent) -Parent
    }
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath (Join-Path $candidate 'bin/javac.exe')) -and
                (Test-Path -LiteralPath (Join-Path $candidate 'bin/java.exe'))) {
            $release = Join-Path $candidate 'release'
            if (!(Test-Path -LiteralPath $release)) { continue }
            $text = Get-Content -LiteralPath $release -Raw
            $match = [regex]::Match($text, '(?m)^JAVA_VERSION="(\d+)')
            if ($match.Success -and [int]$match.Groups[1].Value -ge 17 -and [int]$match.Groups[1].Value -le 21) {
                return [IO.Path]::GetFullPath($candidate)
            }
        }
    }
    if(!$Optional){throw 'No JDK 17-21 found. Run ./scripts/setup.ps1 -Target android.'}
}

function Test-MoriAndroidSdk([string]$Path) {
    if(!$Path){return $false}
    foreach($file in @('platforms/android-36/android.jar','build-tools/35.0.0/zipalign.exe',
        'build-tools/35.0.0/aapt.exe','build-tools/35.0.0/apksigner.bat','build-tools/35.0.0/aapt2.exe',
        'ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64/bin/clang.exe',
        'ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64/bin/llvm-readelf.exe')){
        if(!(Test-Path -LiteralPath (Join-Path $Path $file) -PathType Leaf)){return $false}
    }
    return $true
}

function Get-MoriAndroidSdk([switch]$Optional) {
    $tools=Join-Path $PSScriptRoot '../.tools'
    $file=Join-Path $tools 'android-sdk.path'
    $saved=if(Test-Path -LiteralPath $file){[IO.File]::ReadAllText($file).Trim()}
    foreach($path in @($saved, (Join-Path $tools 'android-sdk'), $env:ANDROID_HOME,
            $env:ANDROID_SDK_ROOT, (Join-Path $env:LOCALAPPDATA 'Android/Sdk'))){
        if(Test-MoriAndroidSdk $path){return [IO.Path]::GetFullPath($path)}
    }
    if(!$Optional){throw 'Missing Android SDK 36, Build Tools 35.0.0 or NDK 28.2.13676358. Run ./scripts/setup.ps1 -Target android.'}
}
