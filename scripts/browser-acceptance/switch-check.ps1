# 部 C の VM が、ホストにも外部にもつながらないスイッチだけを使っていることを確かめる。host.ps1 から読み込む。
function Assert-PrivateSwitch([string]$Name) {
    $found = @(Get-VMSwitch -Name $Name -ErrorAction SilentlyContinue)
    if ($found.Count -ne 1) { throw "スイッチ $Name が 1 つではありません（$($found.Count) 個）。" }
    if ("$($found[0].SwitchType)" -ne 'Private') { throw "スイッチ $Name の種類が Private ではありません（$($found[0].SwitchType)）。" }
    $found[0]
}
function Assert-Isolated([string]$Name, [string[]]$VMs) {
    $id = (Assert-PrivateSwitch $Name).Id
    foreach ($vm in $VMs) {
        $nics = @(Get-VMNetworkAdapter -VMName $vm)
        if (!$nics.Count -or @($nics | Where-Object { $_.SwitchId -ne $id }).Count) { throw "$vm が $Name だけにつながっていません。" }
    }
}
