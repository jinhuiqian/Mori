[CmdletBinding(SupportsShouldProcess)]
param()
$ErrorActionPreference='Stop'
$root=[IO.Path]::GetFullPath((Join-Path (Split-Path $PSScriptRoot -Parent) 'artifacts'))
if(!(Test-Path -LiteralPath (Join-Path $root 'Mori.apk')) -or !(Test-Path -LiteralPath (Join-Path $root 'windows\Mori.exe'))){throw 'Both current deliverables must exist before removing previous releases'}
$candidates=Get-ChildItem -LiteralPath $root -Force | Where-Object {
 (!$_.PSIsContainer -and $_.Name -match '^Mori-(?:test|\d+\.\d+\.\d+)\.apk$') -or
 ($_.PSIsContainer -and $_.Name -match '^windows-(?:next|final|\d+\.\d+(?:\.\d+)?-test)$')
}
foreach($item in $candidates){
 $target=[IO.Path]::GetFullPath($item.FullName)
 if(![string]::Equals([IO.Path]::GetDirectoryName($target),$root,[StringComparison]::OrdinalIgnoreCase)){throw "Outside release root: $target"}
 if($item.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Refusing linked path: $target"}
 if($item.PSIsContainer){
  if(Get-ChildItem -LiteralPath $target -Recurse -Force | Where-Object {$_.Attributes -band [IO.FileAttributes]::ReparsePoint}){throw "Refusing tree containing links: $target"}
  if(Get-Process -Name Mori -ErrorAction SilentlyContinue | Where-Object {$_.Path -and $_.Path.StartsWith($target+'\',[StringComparison]::OrdinalIgnoreCase)}){throw "Old build still running: $target"}
 }
 if($PSCmdlet.ShouldProcess($target,'Delete obsolete project release')){Remove-Item -LiteralPath $target -Recurse -Force;Write-Output "Removed $($item.Name)"}
}
