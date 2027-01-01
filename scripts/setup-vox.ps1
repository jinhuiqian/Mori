# Build the pinned MIT-licensed CPU runtime. No model files or user data.
[CmdletBinding()]
param([switch]$Offline)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/setup/download.ps1"
$root = Split-Path $PSScriptRoot -Parent
$src = Join-Path $root 'apps/rust/mori-windows/native/vox'
$base = Join-Path $root '.tools/mori-vox'
$archive = Join-Path $base 'voxnexus-0.1.3.tar.gz'
$hash = 'DB880616624EB57C338C309EA1C93D1D9FDA62A09EAAF265B73ECBB536E74E5D'
$patch = Join-Path $src 'memory.patch'
$revision = (Get-FileHash -LiteralPath $patch).Hash.Substring(0,16)
$vendor = "voxnexus-mt.cpp-0.1.3"
New-Item -ItemType Directory -Path $base -Force | Out-Null
$upstream='https://codeload.github.com/VoxNexusAI/voxnexus-mt.cpp/tar.gz'
Get-MoriDownload $root $archive "$upstream/v0.1.3" $hash -Fallback "$upstream/refs/tags/v0.1.3" -Offline:$Offline
$vswhere = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Microsoft Visual Studio/Installer/vswhere.exe'
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 Microsoft.VisualStudio.Component.VC.CMake.Project -property installationPath
if (!$vs) {throw 'Install the Visual Studio x64 C++ tools with CMake and Ninja.'}
$docs = Join-Path $root 'assets/native/Translation/VoxNexus'
$terms = @('README.txt','LICENSE','GEMMA_TERMS','NOTICE') | ForEach-Object {
    [IO.File]::ReadAllText((Join-Path $docs $_),[Text.Encoding]::UTF8)
}
[IO.File]::WriteAllText((Join-Path $base 'VoxNexus-Model.txt'),($terms -join ("`r`n" * 2)),[Text.UTF8Encoding]::new($true))
Push-Location $root
try {
    $rel = ".tools/mori-vox/src-$revision"
    $tree = Join-Path $root "$rel/$vendor"
    $stamp = Join-Path $tree '.patched'
    if (!(Test-Path -LiteralPath $stamp)){
        New-Item -ItemType Directory -Force -Path $rel|Out-Null
        & tar.exe -xf $archive -C $rel
        if ($LASTEXITCODE) {throw 'Could not extract translation sources.'}
        & git apply --whitespace=nowarn "--directory=$rel/$vendor" $patch
        if ($LASTEXITCODE) {throw 'Could not apply translation memory patch.'}
        Set-Content -LiteralPath $stamp -Value $revision -Encoding ascii
    }
    foreach ($arch in @('avx2','portable')) {
        $fast = $arch -eq 'avx2'
        $flag = if ($fast) { 'ON' } else { 'OFF' }
        $name = if ($fast) { 'MoriVox-avx2.dll' } else { 'MoriVox.dll' }
        $out = Join-Path $base "build-$revision-$arch"
        $log = Join-Path $base "$arch.log"
        & "$src/build.cmd" $vs $src $out $tree $flag *> $log
        if ($LASTEXITCODE) {throw "Failed to build $arch translation engine. See $log"}
        $binary = Join-Path $out $name
        $dest = Join-Path $base $name
        if (!(Test-Path -LiteralPath $dest) -or (Get-FileHash -LiteralPath $binary).Hash -ne (Get-FileHash -LiteralPath $dest).Hash) {
            Copy-Item -LiteralPath $binary -Destination $dest -Force
        }
        Write-Output "Ready: $name"
    }
} finally {Pop-Location}
