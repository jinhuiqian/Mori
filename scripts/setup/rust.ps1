function Initialize-MoriRust($Root,$Packages,[string]$Target,[switch]$Offline) {
    $rustHome=Join-Path $Root '.tools/mori-rust'
    $chain=Join-Path $rustHome 'toolchain'
    Assert-MoriToolPath $Root $chain
    $hostTriple='x86_64-pc-windows-msvc'
    foreach($item in $Packages) {
        if($Target -eq 'windows' -and $item.target -ne $hostTriple){continue}
        $name=([uri]$item.url).Segments[-1]
        $stamp=Join-Path $chain ".$name.sha256"
        $component=$item.name
        if($component -eq 'rust-std'){$component+='-'+$item.target}
        $check=Join-Path $chain $item.entry
        Assert-MoriToolPath $Root $check
        if((Test-Path -LiteralPath $stamp) -and ([IO.File]::ReadAllText($stamp).Trim() -eq $item.sha256) -and
            (Test-Path -LiteralPath $check -PathType Leaf) -and (Get-FileHash -LiteralPath $check).Hash -eq $item.entrySha256){continue}
        $archive=Join-Path $rustHome $name
        Get-MoriDownload $Root $archive $item.url $item.sha256 -Offline:$Offline
        $top=$name.Replace('.tar.xz','')
        [void][IO.Directory]::CreateDirectory($chain)
        $members=@("$top/$component/lib")
        if($component -eq 'cargo'){$members=@("$top/cargo/bin")}
        if($component -eq 'rustc'){$members+="$top/rustc/bin","$top/rustc/share/doc/rust"}
        & tar.exe -xf $archive -C $chain --strip-components 2 @members
        if($LASTEXITCODE -or !(Test-Path -LiteralPath $check -PathType Leaf) -or (Get-FileHash -LiteralPath $check).Hash -ne $item.entrySha256){
            throw "Incomplete Rust toolchain: $name"
        }
        [IO.File]::WriteAllText($stamp,$item.sha256)
    }
    $env:PATH="$chain/bin;$env:PATH"
    $env:CARGO_HOME="$rustHome/cargo"
    $env:CARGO_TARGET_DIR="$rustHome/setup-target"
    $version=& "$chain/bin/rustc.exe" -vV
    if($LASTEXITCODE -or $version -notcontains "host: $hostTriple" -or $version -notcontains 'release: 1.91.1'){
        throw "Expected Rust 1.91.1 $hostTriple."
    }
    if((Get-FileHash "$chain/share/doc/rust/COPYRIGHT-library.html").Hash -ne
        (Get-FileHash "$Root/assets/notices/shared/Rust-stdlib.html").Hash){throw 'Rust library notices changed.'}
    Write-Host 'Rust 1.91.1: checking locked dependencies'
    $flags=@('--locked','--target',$hostTriple)
    if($Offline){$flags+='--offline'}
    $crates=@()
    if($Target -ne 'android'){$crates+='windows','core','island'}
    if($Target -ne 'windows'){$crates+='android'}
    $crates+='sync','workspace'
    foreach($crate in $crates){
        $targets=@()
        if($crate -eq 'android'){
            foreach($item in $Packages){
                if($item.name -eq 'rust-std' -and $item.target -ne $hostTriple){$targets+='--target',$item.target}
            }
        }
        & "$chain/bin/cargo.exe" fetch --manifest-path "$Root/apps/rust/mori-$crate/Cargo.toml" @flags @targets
        if($LASTEXITCODE){throw "Cannot prepare mori-$crate from Cargo.lock"}
    }
}
