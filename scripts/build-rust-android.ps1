# Invoked by the Android Gradle plugin for JNI packaging and JVM unit tests.
# All compiler environment changes are local to this process and restored.
[CmdletBinding()]
param(
    [string]$Abis = 'arm64-v8a,armeabi-v7a',
    [string]$OutputDirectory = '',
    [string]$NdkVersion = '28.2.13676358',
    [switch]$Offline,
    [switch]$Test
)
$ErrorActionPreference='Stop'
$root = Split-Path $PSScriptRoot -Parent
$project = Join-Path $root 'apps/rust/mori-android'
$tools = Join-Path $root '.tools/mori-rust'
$windows = [Environment]::OSVersion.Platform -eq [PlatformID]::Win32NT
$ext = if ($windows) { '.exe' } else { '' }
if (!$OutputDirectory) { $OutputDirectory = Join-Path $project 'build/jni' }
$out=[IO.Path]::GetFullPath($OutputDirectory)
$targets = @{
    'arm64-v8a' = @('aarch64-linux-android','aarch64-linux-android29')
    'armeabi-v7a' = @('armv7-linux-androideabi','armv7a-linux-androideabi29')
    'x86_64' = @('x86_64-linux-android','x86_64-linux-android29')
}
$old=@{}
function Set-MoriAndroidCompilerEnv([string]$Key,[string]$Value) {
    if (!$old.ContainsKey($Key)) { $old[$Key]=[Environment]::GetEnvironmentVariable($Key,'Process') }
    [Environment]::SetEnvironmentVariable($Key,$Value,'Process')
}
Push-Location -LiteralPath $project
try {
    if (Test-Path -LiteralPath "$tools/toolchain/bin/cargo$ext") {
        Set-MoriAndroidCompilerEnv 'PATH' ("$tools/toolchain/bin"+[IO.Path]::PathSeparator+$env:PATH)
        Set-MoriAndroidCompilerEnv 'CARGO_HOME' "$tools/cargo"
    }
    Set-MoriAndroidCompilerEnv 'CARGO_TARGET_DIR' "$tools/android-target"
    Set-MoriAndroidCompilerEnv 'CARGO_TERM_COLOR' 'never'
    # Preserve arguments with spaces in checkout paths. Cargo's encoded
    # flags override target RUSTFLAGS, so include the ABI linker flags here.
    $flags=@()
    if ($env:CARGO_ENCODED_RUSTFLAGS) { $flags += $env:CARGO_ENCODED_RUSTFLAGS.Split([char]31) }
    elseif ($env:RUSTFLAGS) { $flags += $env:RUSTFLAGS.Split(' ',[StringSplitOptions]::RemoveEmptyEntries) }
    $flags+="--remap-path-prefix=$root=Mori"
    $mode=@('--locked')
    if ($Offline) { $mode+='--offline' }
    if ($Test) {
        & cargo test @mode
        if ($LASTEXITCODE -ne 0) {throw 'Rust Android tests failed'}
    }

    $requested=$Abis.Split(',') | ForEach-Object { $_.Trim() } | Sort-Object -Unique
    foreach ($abi in $requested) {
        if ($abi -eq 'host') {
            Set-MoriAndroidCompilerEnv 'CARGO_ENCODED_RUSTFLAGS' ($flags -join [char]31)
            & cargo build --release @mode
            if ($LASTEXITCODE -ne 0) { throw 'Rust JVM test build failed' }
            $library = if ($windows) { 'mori_android.dll' } elseif ($IsMacOS) { 'libmori_android.dylib' } else { 'libmori_android.so' }
            New-Item -ItemType Directory -Force -Path $out | Out-Null
            Copy-Item -LiteralPath "$env:CARGO_TARGET_DIR/release/$library" -Destination $out -Force
            continue
        }
        if (!$targets.ContainsKey($abi)) { throw "Unsupported Mori Android ABI $abi" }
        $triple, $clangTarget = $targets[$abi]
        $sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } elseif ($env:ANDROID_SDK_ROOT) { $env:ANDROID_SDK_ROOT } else { Join-Path $root '.tools/android-sdk' }
        $hostTag = if ($windows) { 'windows-x86_64' } elseif ($IsMacOS) { 'darwin-x86_64' } else { 'linux-x86_64' }
        $bin=Join-Path $sdk "ndk/$NdkVersion/toolchains/llvm/prebuilt/$hostTag/bin"
        $clang=Join-Path $bin "clang$ext"
        if (!(Test-Path -LiteralPath $clang)) { throw "Android NDK $NdkVersion not found in $sdk" }
        $prefix='CARGO_TARGET_'+$triple.ToUpperInvariant().Replace('-','_')
        Set-MoriAndroidCompilerEnv ($prefix+'_LINKER') $clang
        # Use the .exe driver on Windows and avoid passing cargo response files
        # through a command shell. Android 15+ may use a 16 KiB system page.
        $linkFlags=@('-C',"link-arg=--target=$clangTarget",'-C','link-arg=-Wl,-z,max-page-size=16384','-C','link-arg=-Wl,-z,common-page-size=16384')
        Set-MoriAndroidCompilerEnv 'CARGO_ENCODED_RUSTFLAGS' (($flags+$linkFlags) -join [char]31)
        & cargo build --release --target $triple @mode
        if ($LASTEXITCODE -ne 0) {throw "Rust Android $abi build failed. Check rustup target add $triple"}
        $source="$env:CARGO_TARGET_DIR/$triple/release/libmori_android.so"
        $headers=@(& "$bin/llvm-readelf$ext" -lW $source)
        if ($LASTEXITCODE -ne 0) { throw "Cannot read $abi ELF headers" }
        $segments=@($headers | Where-Object { $_ -match '^\s*LOAD\s' })
        if (!$segments.Count) {throw "No load segments in $abi ELF"}
        foreach($line in $segments) {
            if ($line -notmatch '\s0x([0-9a-fA-F]+)\s*$' -or [Convert]::ToInt32($Matches[1],16) -lt 16384) {
                throw "Invalid $abi 16 KiB segment alignment"
            }
        }
        $destination=Join-Path $out $abi
        New-Item -ItemType Directory -Force -Path $destination | Out-Null
        Copy-Item -LiteralPath $source -Destination $destination -Force
        Write-Output "Mori Rust Android $abi $((Get-Item -LiteralPath $source).Length) bytes"
    }
} finally {
    Pop-Location
    foreach($key in $old.Keys) { [Environment]::SetEnvironmentVariable($key,$old[$key],'Process') }
}
