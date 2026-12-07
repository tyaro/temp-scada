# S9b-4c の B（共有の端末）用の Hyper-V の VM を作る。
# 管理者の PowerShell で実行する:
#   powershell -ExecutionPolicy Bypass -File scripts\s9b-4c-create-vm.ps1 -IsoPath D:\iso\Win11.iso
# 手順と記録の表は docs/project/s9b-4c-two-terminal-acceptance.md §2.2。
# 既に同じ名前の VM・同じ置き場のディスクがあれば何も変えずに止める。
param(
    [Parameter(Mandatory = $true)][string]$IsoPath,
    [string]$VmName = "temp-scada-B",
    [string]$Root = "D:\Hyper-V",
    [string]$SwitchName = "Default Switch",
    [int64]$MemoryStartupBytes = 4GB,
    [int64]$MemoryMaximumBytes = 6GB,
    [int]$ProcessorCount = 4,
    [int64]$DiskBytes = 80GB
)
$ErrorActionPreference = "Stop"

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "管理者の PowerShell で実行してください"
}
if (-not (Test-Path -LiteralPath $IsoPath -PathType Leaf)) { throw "ISO がありません: $IsoPath" }
if (Get-VM -Name $VmName -ErrorAction SilentlyContinue) { throw "VM '$VmName' が既にあります（中身を確かめてから人が判断する）" }
if (-not (Get-VMSwitch -Name $SwitchName -ErrorAction SilentlyContinue)) { throw "スイッチ '$SwitchName' がありません" }

$vmDir = Join-Path $Root $VmName
$vhdPath = Join-Path $vmDir "Virtual Hard Disks\$VmName.vhdx"
if (Test-Path -LiteralPath $vhdPath) { throw "ディスクが既にあります: $vhdPath" }
New-Item -ItemType Directory -Force -Path (Split-Path $vhdPath) | Out-Null

# 第 2 世代（UEFI・セキュアブート・TPM は Windows 11 の要件）
New-VM -Name $VmName -Generation 2 -Path $Root -MemoryStartupBytes $MemoryStartupBytes `
    -NewVHDPath $vhdPath -NewVHDSizeBytes $DiskBytes -SwitchName $SwitchName | Out-Null
Set-VM -Name $VmName -ProcessorCount $ProcessorCount -DynamicMemory `
    -MemoryMinimumBytes 2GB -MemoryMaximumBytes $MemoryMaximumBytes `
    -AutomaticCheckpointsEnabled $false -CheckpointType Standard `
    -AutomaticStartAction Nothing -AutomaticStopAction ShutDown
Set-VMFirmware -VMName $VmName -EnableSecureBoot On -SecureBootTemplate MicrosoftWindows
Set-VMKeyProtector -VMName $VmName -NewLocalKeyProtector
Enable-VMTPM -VMName $VmName
# 拡張セッション（クリップボードで exe を写す）に要るゲストサービス
# 名前は表示言語で訳される（日本語は「ゲスト サービス インターフェイス」）ので ID で探す
Get-VMIntegrationService -VMName $VmName |
    Where-Object { $_.Id -like "*6C09BB55-D683-4DA0-8931-C9BF705F6480" } |
    Enable-VMIntegrationService

$dvd = Add-VMDvdDrive -VMName $VmName -Path $IsoPath -Passthru
Set-VMFirmware -VMName $VmName -FirstBootDevice $dvd

Get-VM -Name $VmName | Format-List Name, State, Path, Generation, ProcessorCount, MemoryStartup
# ISO の「Press any key to boot from CD or DVD」は数秒で消え、vmconnect のキーが届かないことが多い。
# 起動してすぐホストから VM のキーボードへ Enter を送り続ける（余った Enter は言語の画面を既定のまま進めるだけ）。
Start-VM -Name $VmName
Start-Process vmconnect.exe -ArgumentList "localhost", $VmName
$cs = Get-CimInstance -Namespace root\virtualization\v2 -ClassName Msvm_ComputerSystem -Filter "ElementName='$VmName'"
$kb = Get-CimAssociatedInstance -InputObject $cs -ResultClassName Msvm_Keyboard
1..30 | ForEach-Object {
    Invoke-CimMethod -InputObject $kb -MethodName TypeKey -Arguments @{ keyCode = [uint32]0x0D } | Out-Null
    Start-Sleep -Milliseconds 300
}

Write-Host "起動しました。Windows のセットアップに進まず 'Virtual Machine Boot Summary' が出たら、このスクリプトの Start-VM 以降を Stop-VM -TurnOff の後に繰り返す。"
Write-Host "セットアップ: 'プロダクト キーがありません' → Windows 11 Pro → カスタム。アカウントの画面で Shift+F10 → 'start ms-cxh:localonly' でローカルの利用者を作れる。"
Write-Host "入れ終えたら（ホストの管理者の PowerShell）:"
Write-Host "  Set-VMDvdDrive -VMName '$VmName' -Path `$null"
Write-Host "  Checkpoint-VM -Name '$VmName' -SnapshotName clean-os"
Write-Host "  Copy-VMFile -Name '$VmName' -SourcePath <banto-scada-desktop.exe> -DestinationPath C:\temp-scada\banto-scada-desktop.exe -CreateFullPath -FileSource Host"
Write-Host "  Checkpoint-VM -Name '$VmName' -SnapshotName clean-<コミット>"
