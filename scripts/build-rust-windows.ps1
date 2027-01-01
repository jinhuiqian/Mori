# All environment changes are scoped to the build.
[CmdletBinding()]
param([switch]$Offline, [switch]$Test, [switch]$Core, [switch]$Desktop, [switch]$Optimized)
$ErrorActionPreference = 'Stop'
if ($Desktop -and $Core) { throw 'Choose one Windows target.' }
function Invoke-MoriRustBuild([scriptblock]$Work) {
    $previous = @{}
    foreach ($key in @('PATH','LIB','INCLUDE','CARGO_HOME','CARGO_TARGET_DIR','CARGO_TERM_COLOR','CARGO_ENCODED_RUSTFLAGS','MORI_VC_MIN')) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key,'Process')
    }
    $root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
    $component = if ($Core) { 'mori-core' } else { 'mori-windows' }
    $project = Join-Path $root "apps/rust/$component"
    Push-Location -LiteralPath $project
    try {
        $tools = Join-Path $root '.tools/mori-rust'
        if (Test-Path -LiteralPath "$tools/toolchain/bin/cargo.exe") {
            $env:PATH = "$tools/toolchain/bin;$env:PATH"
            $env:CARGO_HOME = "$tools/cargo"
        }
        $env:CARGO_TARGET_DIR = if ($Core) { "$tools/service-target" } else { "$tools/windows-target" }
        if (!(Get-Command cargo -ErrorAction SilentlyContinue)) {
            throw 'The Windows host requires Rust x86_64-pc-windows-msvc. See README.md.'
        }
        $env:CARGO_TERM_COLOR = 'never'
        if ($Optimized) {
            # Rust embeds panic locations and the MSVC linker embeds the PDB
            # path. Keep basenames for diagnostics without the build account.
            $flags = @()
            if ($env:CARGO_ENCODED_RUSTFLAGS) { $flags += $env:CARGO_ENCODED_RUSTFLAGS.Split([char]31) }
            elseif ($env:RUSTFLAGS) { $flags += $env:RUSTFLAGS.Split(' ',[StringSplitOptions]::RemoveEmptyEntries) }
            $flags += @("--remap-path-prefix=$root=Mori",'-C','link-arg=/PDBALTPATH:%_PDB%')
            if ($Desktop) {
                . "$root/scripts/native-package.ps1"
                $env:MORI_VC_MIN=(Get-MoriVcContract).minimum.ToString()
                # The main executable also handles prerequisites on clean systems.
                $flags += @('-C','target-feature=+crt-static')
            }
            $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
        }
        $programs = [Environment]::GetFolderPath('ProgramFilesX86')
        $vswhere = Join-Path $programs 'Microsoft Visual Studio/Installer/vswhere.exe'
        if (Test-Path -LiteralPath $vswhere) {
            $components = @('Microsoft.VisualStudio.Component.VC.Tools.x86.x64')
            if ($Desktop) { $components += 'Microsoft.VisualStudio.Component.VC.CMake.Project' }
            $vs = & $vswhere -latest -products '*' -requires @components -property installationPath
            if (!$vs) { throw 'Visual Studio x64 C++ tools required' }
            $vc = (Get-ChildItem -LiteralPath "$vs/VC/Tools/MSVC" -Directory | Sort-Object Name -Descending | Select-Object -First 1).FullName
            $sdk = Join-Path $programs 'Windows Kits/10'
            $ver = (Get-ChildItem -LiteralPath "$sdk/Include" -Directory | Sort-Object Name -Descending | Select-Object -First 1).Name
            $env:PATH = "$vc/bin/Hostx64/x64;$sdk/bin/$ver/x64;$env:PATH"
            $env:LIB = "$vc/lib/x64;$sdk/Lib/$ver/ucrt/x64;$sdk/Lib/$ver/um/x64"
            $env:INCLUDE = "$vc/include;$sdk/Include/$ver/shared;$sdk/Include/$ver/um;$sdk/Include/$ver/ucrt;$sdk/Include/$ver/winrt"
        }
        & $Work
    } finally {
        Pop-Location
        foreach ($key in $previous.Keys) {
            if ($null -eq $previous[$key]) {
                # PS 7.5+ may coerce $null to an empty string when binding
                # the .NET string overload. Cargo rejects empty color values.
                [Environment]::SetEnvironmentVariable($key,[System.Management.Automation.Language.NullString]::Value,'Process')
            } else {
                [Environment]::SetEnvironmentVariable($key,$previous[$key],'Process')
            }
        }
    }
}
Invoke-MoriRustBuild {
    $options = @('--locked')
    if ($Offline) { $options += '--offline' }
    # This path only builds native Rust targets. Packaging runs separately.
    if ($Desktop) {
        if (!$Test) { & "$root/scripts/setup-vox.ps1" -Offline:$Offline }
        if ($Test) {
            & cargo test --lib @options 'workspace::desktop::'
            if ($LASTEXITCODE -ne 0) { throw 'Rust desktop checks failed' }
        }
        if($Optimized){ $options += @('--release','--target','x86_64-pc-windows-msvc') }
        & cargo build --bin mori @options
        if ($LASTEXITCODE -ne 0) { throw 'Rust desktop build failed' }
        $profile=if($Optimized){'x86_64-pc-windows-msvc/release'}else{'debug'}
        $out=Join-Path $env:CARGO_TARGET_DIR $profile
        if(!$Optimized){
            . "$root/scripts/native-package.ps1"
            Copy-MoriRuntimeFiles -Root $root -Destination $out
        }
        Write-Output (Get-Item -LiteralPath "$out/mori.exe").FullName
        return
    }
    if ($Test) {
        if (!$Core) {
            & cargo test --manifest-path "$root/apps/rust/mori-workspace/Cargo.toml" --lib @options 2>&1 | ForEach-Object { Write-Host "$_" }
            if ($LASTEXITCODE -ne 0) { throw 'Rust workspace navigation checks failed' }
        }
        & cargo test --lib @options 2>&1 | ForEach-Object { Write-Host "$_" }
        if ($LASTEXITCODE -ne 0) { throw 'Rust Windows component checks failed' }
    }
    & cargo build --release --lib @options 2>&1 | ForEach-Object { Write-Host "$_" }
    if ($LASTEXITCODE -ne 0) { throw 'Rust Windows component build failed' }
    $library = if ($Core) { 'mori_core.dll' } else { 'mori_windows.lib' }
    $lib = Join-Path $env:CARGO_TARGET_DIR "release/$library"
    if (!(Test-Path -LiteralPath $lib -PathType Leaf)) { throw "Rust library missing: $library" }
    Write-Output ([IO.Path]::GetFullPath($lib))
}
