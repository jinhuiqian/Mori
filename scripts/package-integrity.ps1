#Requires -Version 7.2
# Never extract a package to inspect it. Compare each Windows ZIP entry with
# the exact staged bytes (including both post-signing PE files for distribution).
function Assert-MoriZipContents([string]$Zip,$Expected){
    $archive=[IO.Compression.ZipFile]::OpenRead($Zip)
    $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    try {
        foreach($entry in $archive.Entries){
            $key=$entry.FullName.Replace('/','\')
            if(!$seen.Add($key) -or !$Expected.Contains($key) -or $key -cnotin $Expected.Keys){
                throw "Unexpected or duplicate Windows archive path: $key"
            }
            $stream=$entry.Open()
            try { $digest=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
            finally { $stream.Dispose() }
            if($digest -ne $Expected[$key]){throw "Archive content mismatch: $key"}
        }
        if($seen.Count -ne $Expected.Count){throw 'The Windows ZIP is missing required files.'}
    } finally { $archive.Dispose() }
}

function Get-MoriPackageName($Package,[string]$Channel){
    $version=$Package.versionName
    if($version -isnot [string] -or $Package.platform -isnot [string] -or $version -cnotmatch '^(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}\z' -or
        ($Package.build -isnot [long] -and $Package.build -isnot [int]) -or $Package.build -lt 1){
        throw 'Invalid version in build.json.'
    }
    $prefix="Mori-$version-$($Package.build)"
    switch -CaseSensitive ($Package.platform){
        'windows' {return "$prefix-windows-x64.zip"}
        'android' {
            if($Channel -eq 'candidate'){return "$prefix-android-unsigned.apk"}
            return "$prefix-android.apk"
        }
        default { throw 'Unknown platform.' }
    }
}

function Get-MoriChecksumLines([string]$Directory,$Index){
    foreach($package in $Index.packages){
        "$($package.sha256.ToLowerInvariant())  $($package.file)"
    }
    "$((Get-FileHash -LiteralPath "$Directory/build.json" -Algorithm SHA256).Hash.ToLowerInvariant())  build.json"
    if($Index.channel -ceq 'distribution'){
        $record=Get-Item -LiteralPath "$Directory/distribution.json" -ErrorAction Stop
        if($record.PSIsContainer -or $record.Length -gt 1MB -or ($record.Attributes -band [IO.FileAttributes]::ReparsePoint)){
            throw 'Invalid distribution manifest.'
        }
        "$((Get-FileHash -LiteralPath $record.FullName -Algorithm SHA256).Hash.ToLowerInvariant())  distribution.json"
    }
}

function Get-MoriCleanRevision([string]$Root) {
    if(!(Test-Path -LiteralPath "$Root/.git")){return $null}
    $state=@(git -C $Root --no-optional-locks status --porcelain=v2 --branch --untracked-files=normal)
    if($LASTEXITCODE -ne 0){throw 'Cannot determine source revision.'}
    if(!($state -notmatch '^# ') -and $state[0] -cmatch '^# branch\.oid ([a-f0-9]{40})$'){
        return $Matches[1]
    }
}

function Write-MoriChecksums([string]$Directory,$Versions,[string]$Target,$Distribution=$null){
    $channel=if($Distribution){'distribution'}else{'candidate'}
    $root=Split-Path $PSScriptRoot -Parent
    $revision=$null
    if($Distribution){
        $revision=$Distribution.sourceCommit
        if($revision -cnotmatch '^[0-9a-f]{40}\z'){throw 'Signed packages require a clean source revision.'}
    }else{
        $revision=Get-MoriCleanRevision $root
    }
    $packages=@(foreach($platform in 'windows','android'){
        if($Target -notin @($platform,'all')){continue}
        $meta=if($Distribution){$Distribution[$platform]}else{
            Get-Content -LiteralPath "$Directory/$platform.json" -Encoding utf8 -Raw|ConvertFrom-Json
        }
        $ver=$Versions.$platform
        $build=if($platform -eq 'windows'){$ver.buildNumber}else{$ver.versionCode}
        $item=[ordered]@{platform=$platform;versionName=$ver.versionName;build=$build}
        $name=Get-MoriPackageName $item $channel
        if($meta.file -cne $name){throw "Unexpected $platform filename for this version."}
        $actualVersion=if($Distribution){$meta}else{$meta.version}
        $field=if($platform -eq 'windows'){'buildNumber'}else{'versionCode'}
        if($actualVersion.versionName -ne $item.versionName -or $actualVersion.$field -ne $build){
            throw "Version metadata mismatch: $name"
        }
        $item.file=$name
        $item.bytes=(Get-Item -LiteralPath "$Directory/$name").Length
        if(!$Distribution -and ($meta.platform -ne $platform -or $meta.bytes -ne $item.bytes)){
            throw "Candidate metadata mismatch: $name"
        }
        $item.sha256=(Get-FileHash -LiteralPath "$Directory/$name" -Algorithm SHA256).Hash
        if($meta.sha256 -ne $item.sha256){throw "Package was changed before checksumming: $name"}
        $item
    })
    if(!$packages.Count){throw 'No package selected.'}
    $index=[ordered]@{schema=1;channel=$channel;commit=$revision;packages=$packages}
    $json=($index|ConvertTo-Json -Depth 5).Replace("`r`n","`n")+"`n"
    [IO.File]::WriteAllText("$Directory/build.json",$json)
    $lines=Get-MoriChecksumLines $Directory $index
    [IO.File]::WriteAllText("$Directory/SHA256SUMS",($lines -join "`n")+"`n")
}

function Test-MoriChecksums([string]$Directory,[string]$ExpectedCommit,[string]$ExpectedChecksumHash){
    $Directory=(Get-Item -LiteralPath $Directory -ErrorAction Stop).FullName
    foreach($file in 'build.json','SHA256SUMS'){
        $item=Get-Item -LiteralPath "$Directory/$file" -ErrorAction Stop
        if($item.PSIsContainer -or $item.Length -gt 16384 -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){
            throw "Invalid metadata file: $file"
        }
    }
    $hash=(Get-FileHash -LiteralPath "$Directory/SHA256SUMS" -Algorithm SHA256).Hash
    if($ExpectedChecksumHash -and $hash -ne $ExpectedChecksumHash){throw 'Untrusted SHA256SUMS digest.'}
    $index=Get-Content -LiteralPath "$Directory/build.json" -Raw -Encoding utf8|ConvertFrom-Json
    if($index.schema -ne 1 -or $index.channel -isnot [string] -or $index.channel -cnotin @('candidate','distribution') -or
        $index.packages -isnot [array] -or $index.packages.Count -notin @(1,2) -or
        ($index.channel -ceq 'distribution' -and !$index.commit) -or
        ($null -ne $index.commit -and ($index.commit -isnot [string] -or $index.commit -cnotmatch '^[a-f0-9]{40}\z')) -or
        ($ExpectedCommit -and $index.commit -ne $ExpectedCommit)){
        throw 'Unexpected package catalog or source commit.'
    }
    $seen=@{}
    foreach($package in $index.packages){
        $name=Get-MoriPackageName $package $index.channel
        if($package.file -isnot [string] -or $package.sha256 -isnot [string] -or
            ($package.bytes -isnot [long] -and $package.bytes -isnot [int]) -or
            $package.file -cne $name -or $seen.ContainsKey($package.platform) -or
            $package.sha256 -notmatch '^[0-9a-f]{64}\z'){
            throw 'Invalid or repeated package entry.'
        }
        $seen[$package.platform]=$true
        $file=Get-Item -LiteralPath "$Directory/$name" -ErrorAction Stop
        if($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            !$file.Length -or $file.Length -ne $package.bytes -or
            (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ne $package.sha256){
            throw "Package size or SHA-256 mismatch: $name"
        }
    }
    $lines=Get-MoriChecksumLines $Directory $index
    if([IO.File]::ReadAllText("$Directory/SHA256SUMS") -cne (($lines -join "`n")+"`n")){
        throw 'Checksum entries do not match build.json.'
    }
    return $index
}
