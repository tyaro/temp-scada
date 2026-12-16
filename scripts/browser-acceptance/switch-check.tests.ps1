# switch-check.ps1 の拒否の確認。Hyper-V の命令を同じ名前の関数で置き換えるので、管理者も VM も要らない。
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. "$PSScriptRoot\switch-check.ps1"
$script:switches = @()
$script:nics = @{}
function Get-VMSwitch { param($Name, $ErrorAction) $script:switches }
function Get-VMNetworkAdapter { param($VMName) $script:nics[$VMName] }
function New-Switch($Type, $Id = 'p') { [pscustomobject]@{ SwitchType = $Type; Id = $Id } }
function New-Nic($Id) { [pscustomobject]@{ SwitchId = $Id } }
$script:failed = 0
function Test-Case($Label, $Expected, $Switches, $A, $B) {
    $script:switches = @($Switches)
    $script:nics = @{ a = @($A); b = @($B) }
    $said = ''
    try { Assert-Isolated 's' 'a', 'b' } catch { $said = "$_" }
    $ok = if ($Expected) { $said -like "*$Expected*" } else { !$said }
    if (!$ok) { $script:failed++ }
    "$(if ($ok) { 'OK' } else { 'NG' }) $Label $said"
}
$p = New-Nic 'p'
Test-Case 'Private だけ' '' (New-Switch Private) $p $p
Test-Case 'External' 'Private ではありません' (New-Switch External) $p $p
Test-Case 'Internal' 'Private ではありません' (New-Switch Internal) $p $p
Test-Case 'スイッチなし' '1 つではありません' @() $p $p
Test-Case '同じ名前が 2 つ' '1 つではありません' @((New-Switch Private), (New-Switch External 'x')) $p $p
Test-Case '別のスイッチ' 'b が' (New-Switch Private) $p (New-Nic 'x')
Test-Case '2 枚目が別のスイッチ' 'a が' (New-Switch Private) @($p, (New-Nic 'x')) $p
Test-Case 'アダプターなし' 'b が' (New-Switch Private) $p @()
if ($script:failed) { exit 1 }
