# Standalone library for Win32 native regression fixtures. The release runner
# includes the same crate as a dependency of the Windows static library.
[CmdletBinding()]
param([switch]$Offline, [switch]$Test)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$tools = Join-Path $root '.tools/mori-rust'
$target = Join-Path $tools 'island-target'
$oldHome = $env:CARGO_HOME
$oldPath = $env:PATH
Push-Location -LiteralPath "$root/apps/rust/mori-island"
try {
    if (Test-Path -LiteralPath "$tools/toolchain/bin/cargo.exe") {
        $env:PATH = "$tools/toolchain/bin;$env:PATH"
        $env:CARGO_HOME = "$tools/cargo"
    }
    $flags = @('--locked','--release','--target-dir',$target)
    if ($Offline) { $flags += '--offline' }
    if ($Test) {
        & cargo test @flags | Out-Host
        if ($LASTEXITCODE -ne 0) { throw 'Taskbar island Rust tests failed' }
    }
    & cargo build @flags | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Taskbar island Rust build failed' }
    (Get-Item -LiteralPath "$target/release/mori_island.lib").FullName
} finally {
    $env:PATH = $oldPath
    $env:CARGO_HOME = $oldHome
    Pop-Location
}
