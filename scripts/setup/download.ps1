# PowerShell 7, Windows x64. Keep incomplete downloads out of executable paths.
function Assert-MoriToolPath([string]$Root,[string]$Path) {
    $base=[IO.Path]::GetFullPath((Join-Path $Root '.tools'))
    $current=[IO.Path]::GetFullPath($Path)
    if(!$current.StartsWith($base+'\',[StringComparison]::OrdinalIgnoreCase)){
        throw "Expected a path below .tools: $current"
    }
    while($true){
        $entry=Get-Item -LiteralPath $current -Force -ErrorAction SilentlyContinue
        if($entry -and ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint)){
            throw "Refusing to write through a link: $current"
        }
        if($current -eq $base){break}
        $current=[IO.Path]::GetDirectoryName($current)
    }
}

function Get-MoriDownload {
    param([string]$Root,[string]$Path,[string]$Uri,[string]$Sha256,[switch]$Offline,[string]$Fallback)
    Assert-MoriToolPath $Root $Path
    if($Sha256 -notmatch '^[0-9a-f]{64}$' -or $Uri -notmatch '^https://'){
        throw "Invalid pinned download: $Path"
    }
    if((Test-Path -LiteralPath $Path -PathType Leaf) -and
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -eq $Sha256){return}
    if($Offline){throw "Missing or invalid offline file: $Path. Run scripts/setup.ps1 online."}
    $dir=[IO.Path]::GetDirectoryName($Path)
    [void][IO.Directory]::CreateDirectory($dir)
    $temp=Join-Path $dir ("download-"+[guid]::NewGuid().ToString('N')+'.part')
    Write-Host "Downloading $([IO.Path]::GetFileName($Path))"
    try {
        foreach($url in @($Uri,$Fallback)){
            if(!$url){break}
            & curl.exe --disable --proto '=https' --proto-redir '=https' -fsSL --connect-timeout 20 --speed-limit 1024 --speed-time 65 --max-time 900 --retry 2 --output $temp --url $url
            if(!$LASTEXITCODE){break}
        }
        if($LASTEXITCODE){throw "Download failed: $Uri (curl $LASTEXITCODE)"}
        if((Get-FileHash -LiteralPath $temp -Algorithm SHA256).Hash -ne $Sha256){
            throw "Checksum mismatch: $Uri. The downloaded file was not used."
        }
        [IO.File]::Move($temp,[IO.Path]::GetFullPath($Path),$true)
    } finally {
        if([IO.File]::Exists($temp)){[IO.File]::Delete($temp)}
    }
}

function Assert-MoriDistribution($Root,$Package,[string]$Destination){
    foreach($item in $Package.entries.PSObject.Properties){
        $path=Join-Path $Destination $item.Name
        Assert-MoriToolPath $Root $path
        if(!(Test-Path -LiteralPath $path -PathType Leaf) -or (Get-FileHash -LiteralPath $path).Hash -ne $item.Value){
            throw "Tool verification failed: $path. Move the tool directory aside and rerun setup."
        }
    }
}

function Expand-MoriDistribution($Root,$Package,[string]$Destination,[string]$Marker,[switch]$Offline){
    Assert-MoriToolPath $Root $Destination
    $stamp=Join-Path $Destination '.mori-archive-sha256'
    $file=Join-Path $Destination $Marker
    if(Test-Path -LiteralPath $Destination){
        if((Test-Path -LiteralPath $file -PathType Leaf) -and
            (!(Test-Path -LiteralPath $stamp) -or [IO.File]::ReadAllText($stamp).Trim() -eq $Package.sha256)){
            Assert-MoriDistribution $Root $Package $Destination
            return
        }
        throw "Existing tool directory is incomplete or out of date: $Destination. Preserve or move it before setup."
    }
    $archive=Join-Path $Root ('.tools/downloads/'+([uri]$Package.url).Segments[-1])
    Get-MoriDownload $Root $archive $Package.url $Package.sha256 -Offline:$Offline
    $tmp=Join-Path $Root ('.tools/unpack-'+[guid]::NewGuid().ToString('N'))
    [IO.Compression.ZipFile]::ExtractToDirectory($archive,$tmp)
    $folders=@(Get-ChildItem -LiteralPath $tmp -Force)
    if($folders.Count -ne 1 -or !$folders[0].PSIsContainer -or
       !(Test-Path -LiteralPath (Join-Path $folders[0].FullName $Marker) -PathType Leaf)){
        throw "Unexpected layout: $archive"
    }
    Assert-MoriDistribution $Root $Package $folders[0].FullName
    [IO.File]::WriteAllText((Join-Path $folders[0].FullName '.mori-archive-sha256'),$Package.sha256)
    [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Destination))
    [IO.Directory]::Move($folders[0].FullName,[IO.Path]::GetFullPath($Destination))
    [IO.Directory]::Delete($tmp)
}
