# VC v14 is a user-installed prerequisite, never part of a Mori archive.
function Get-MoriVcContract {
    $vc=Get-MoriVisualCppRoot
    $compiler=Get-ChildItem -Path "$vc/Tools/MSVC/*/bin/Hostx64/x64/link.exe" -File |
        Sort-Object { [version]$_.Directory.Parent.Parent.Parent.Name } -Descending | Select-Object -First 1
    if(!$compiler){throw 'Install the licensed Visual Studio x64 C++ tools.'}
    # Do not lower the tested baseline when using an older compiler. Include
    # the default redist version if the toolset specifies a newer servicing build.
    $versions=@([version]'14.44.35207',[version]$compiler.Directory.Parent.Parent.Parent.Name)
    $versionFile="$vc/Auxiliary/Build/Microsoft.VCRedistVersion.default.txt"
    if(Test-Path -LiteralPath $versionFile){$versions += [version]([IO.File]::ReadAllText($versionFile).Trim())}
    $min=$versions | Sort-Object -Descending | Select-Object -First 1
    [pscustomobject]@{
        linker=$compiler.FullName
        minimum=$min
        names=@('msvcp140.dll','msvcp140_1.dll','vcruntime140.dll','vcruntime140_1.dll')
    }
}

function Assert-MoriExternalVc([string]$Image,[string]$Dll,$Contract) {
    if($Image -eq 'Mori.exe' -or $Dll -notin $Contract.names){
        throw "Unexpected VC runtime import in $Image - $Dll"
    }
}
