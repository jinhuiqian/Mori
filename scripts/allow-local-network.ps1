# Explicit, reversible LAN access for one portable installation only.
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$Program = (Join-Path (Split-Path $PSScriptRoot -Parent) 'artifacts\windows\Mori.exe'),
    [switch]$PrivateReceiverOnly,
    [switch]$IncludePublic,
    [switch]$Remove
)
$ErrorActionPreference = 'Stop'
$exe = [IO.Path]::GetFullPath($Program, (Get-Location).Path)
if ([IO.Path]::GetFileName($exe) -ine 'Mori.exe' -or [Management.Automation.WildcardPattern]::ContainsWildcardCharacters($exe)) {
    throw 'Specify a literal path to Mori.exe.'
}
if (!$Remove -and !(Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Mori.exe not found.' }
if ($IncludePublic -and ($PrivateReceiverOnly -or $Remove)) { throw 'Incompatible network profile options.' }
$profiles = if ($IncludePublic) { @('Private','Public') } else { 'Private' }
$rules = @(
    @{Name='Mori-LAN-v2'; Protocol='TCP'; LocalPort=32641},
    @{Name='Mori-LAN-Discovery'; Protocol='UDP'; LocalPort=32642}
)
$legacy = @{Name='Mori-LAN'; Protocol='TCP'; LocalPort=32641}
if ($PrivateReceiverOnly) { $rules = @($legacy) }
elseif ($Remove) { $rules += $legacy }
foreach ($rule in $rules) {
    $name = $rule.Name
    $current = Get-NetFirewallRule -Name $name -PolicyStore PersistentStore -ErrorAction SilentlyContinue
    if ($current) {
        $filter = @($current | Get-NetFirewallApplicationFilter)
        if ($filter.Count -ne 1 -or $filter[0].Program -ine $exe) {
            throw "Rule $name belongs to another installation. No change to this rule."
        }
    }
    if ($Remove) {
        if ($current -and $PSCmdlet.ShouldProcess("$name ($exe)",'Remove Mori firewall rule')) {
            $current | Remove-NetFirewallRule -Confirm:$false
        }
        continue
    }
    $common = @{Direction='Inbound'; Action='Allow'; Program=$exe; Profile=$profiles; RemoteAddress='LocalSubnet'; Enabled='True'}
    if ($PSCmdlet.ShouldProcess("$name ($exe) on $profiles",'Allow Mori on the local subnet')) {
        if ($current) { Set-NetFirewallRule @rule @common -PolicyStore PersistentStore }
        else { New-NetFirewallRule @rule @common -DisplayName $name -PolicyStore PersistentStore }
    }
}
