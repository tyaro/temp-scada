# S9b-4c の B（共有の端末）用の Hyper-V の VM を作る。
# 管理者の PowerShell で実行する（手順と記録の表は docs/project/s9b-4c-two-terminal-acceptance.md §2.2）:
#   新しく作る:       powershell -ExecutionPolicy Bypass -File scripts\s9b-4c-create-vm.ps1 -IsoPath D:\iso\Win11.iso
#   途中で止まった:   ... -IsoPath D:\iso\Win11.iso -Resume   （作りかけの VM を消さずに、残りの設定から続ける）
#   ISO から起動し直す: ... -BootOnly                        （Boot Summary が出たときなど。設定は変えない）
# 新しく作るとき、同じ名前の VM・同じ置き場のディスクが既にあれば何も変えずに止める。
param(
    [string]$IsoPath,
    [string]$VmName = "temp-scada-B",
    [string]$Root = "D:\Hyper-V",
    [string]$SwitchName = "Default Switch",
    [int64]$MemoryStartupBytes = 4GB,
    [int64]$MemoryMaximumBytes = 6GB,
    [int]$ProcessorCount = 4,
    [int64]$DiskBytes = 80GB,
    [switch]$Resume,
    [switch]$BootOnly
)
$ErrorActionPreference = "Stop"

# ゲスト サービス（Copy-VMFile で host から VM へファイルを写すのに要る統合サービス）。
# 名前は表示言語で訳される（日本語は「ゲスト サービス インターフェイス」）ので ID で探す。
$GuestServiceId = "6C09BB55-D683-4DA0-8931-C9BF705F6480"

$principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "管理者の PowerShell で実行してください"
}
if ($Resume -and $BootOnly) { throw "-Resume と -BootOnly は一緒に使えません" }

$vmDir = Join-Path $Root $VmName
$vhdPath = Join-Path $vmDir "Virtual Hard Disks\$VmName.vhdx"
$existing = Get-VM -Name $VmName -ErrorAction SilentlyContinue

function Start-FromIso {
    # ISO の「Press any key to boot from CD or DVD」は数秒で消え、vmconnect のキーが届かないことが多い。
    # 起動してすぐホストから VM のキーボードへ Enter を送り続ける（余った Enter は言語の画面を既定のまま進めるだけ）。
    if ((Get-VM -Name $VmName).State -ne "Off") { Stop-VM -Name $VmName -TurnOff -Force }
    Start-VM -Name $VmName
    Start-Process vmconnect.exe -ArgumentList "localhost", $VmName
    $cs = Get-CimInstance -Namespace root\virtualization\v2 -ClassName Msvm_ComputerSystem -Filter "ElementName='$VmName'"
    $kb = Get-CimAssociatedInstance -InputObject $cs -ResultClassName Msvm_Keyboard
    1..30 | ForEach-Object {
        Invoke-CimMethod -InputObject $kb -MethodName TypeKey -Arguments @{ keyCode = [uint32]0x0D } | Out-Null
        Start-Sleep -Milliseconds 300
    }
    Write-Host "起動しました。Windows のセットアップに進まず 'Virtual Machine Boot Summary' が出たら、次で起動し直す:"
    Write-Host "  powershell -ExecutionPolicy Bypass -File $PSCommandPath -VmName '$VmName' -BootOnly"
}

if ($BootOnly) {
    if (-not $existing) { throw "VM '$VmName' がありません" }
    if (-not (Get-VMDvdDrive -VMName $VmName | Where-Object { $_.Path })) { throw "VM '$VmName' に ISO が入っていません（-Resume で入れる）" }
    Start-FromIso
    return
}

if (-not $IsoPath) { throw "-IsoPath を指定してください" }
if (-not (Test-Path -LiteralPath $IsoPath -PathType Leaf)) { throw "ISO がありません: $IsoPath" }
$IsoPath = (Resolve-Path -LiteralPath $IsoPath).Path
if (-not (Get-VMSwitch -Name $SwitchName -ErrorAction SilentlyContinue)) { throw "スイッチ '$SwitchName' がありません" }

if ($Resume) {
    # 作りかけの VM が、このスクリプトで作ったものと同じ形かを確かめてから続ける（別の VM を書き換えない）。
    if (-not $existing) { throw "VM '$VmName' がありません（-Resume を外して新しく作る）" }
    if ($existing.Generation -ne 2) { throw "VM '$VmName' は第 $($existing.Generation) 世代です（第 2 世代でない）" }
    if ($existing.Path.TrimEnd('\') -ne $vmDir.TrimEnd('\')) { throw "VM '$VmName' の置き場が $($existing.Path) です（$vmDir でない）" }
    $disks = @(Get-VMHardDiskDrive -VMName $VmName | ForEach-Object { $_.Path })
    if ($disks -notcontains $vhdPath) { throw "VM '$VmName' のディスクが $($disks -join ', ') です（$vhdPath でない）" }
    if ($existing.State -ne "Off") { throw "VM '$VmName' が動いています（$($existing.State)）。設定を続けるには先に止める: Stop-VM -Name '$VmName' -TurnOff" }
    Write-Host "作りかけの VM '$VmName' の続きから設定します。"
} else {
    if ($existing) { throw "VM '$VmName' が既にあります。作成の途中で止まったなら -Resume、ISO から起動し直すなら -BootOnly を付ける（中身を確かめてから人が判断する）" }
    if (Test-Path -LiteralPath $vhdPath) { throw "ディスクが既にあります: $vhdPath" }
    New-Item -ItemType Directory -Force -Path (Split-Path $vhdPath) | Out-Null
    # 第 2 世代（UEFI・セキュアブート・TPM は Windows 11 の要件）
    New-VM -Name $VmName -Generation 2 -Path $Root -MemoryStartupBytes $MemoryStartupBytes `
        -NewVHDPath $vhdPath -NewVHDSizeBytes $DiskBytes -SwitchName $SwitchName | Out-Null
}

# ここから下は、何度流しても同じ結果になる（-Resume で途中から続けられる）。
Set-VM -Name $VmName -ProcessorCount $ProcessorCount -DynamicMemory `
    -MemoryStartupBytes $MemoryStartupBytes -MemoryMinimumBytes 2GB -MemoryMaximumBytes $MemoryMaximumBytes `
    -AutomaticCheckpointsEnabled $false -CheckpointType Standard `
    -AutomaticStartAction Nothing -AutomaticStopAction ShutDown
Set-VMFirmware -VMName $VmName -EnableSecureBoot On -SecureBootTemplate MicrosoftWindows
if (-not (Get-VMSecurity -VMName $VmName).TpmEnabled) {
    Set-VMKeyProtector -VMName $VmName -NewLocalKeyProtector
    Enable-VMTPM -VMName $VmName
}
if (-not (Get-VMSecurity -VMName $VmName).TpmEnabled) { throw "vTPM を有効にできませんでした" }

$guestServiceOk = $false
$guestServices = @(Get-VMIntegrationService -VMName $VmName | Where-Object { $_.Id -like "*\$GuestServiceId" })
if ($guestServices.Count -ne 1) {
    Write-Warning "ゲスト サービスが $($guestServices.Count) 件見つかりました（1 件のはず）。Copy-VMFile は使えません。exe は拡張セッションのクリップボードか共有フォルダーで写す（§2.2）。"
} else {
    if (-not $guestServices[0].Enabled) { $guestServices[0] | Enable-VMIntegrationService }
    $after = @(Get-VMIntegrationService -VMName $VmName | Where-Object { $_.Id -like "*\$GuestServiceId" })
    if ($after.Count -eq 1 -and $after[0].Enabled) {
        $guestServiceOk = $true
    } else {
        Write-Warning "ゲスト サービスを有効にできませんでした。Copy-VMFile は使えません。exe は拡張セッションのクリップボードか共有フォルダーで写す（§2.2）。"
    }
}

$dvd = Get-VMDvdDrive -VMName $VmName | Where-Object { $_.Path -and ($_.Path -ieq $IsoPath) } | Select-Object -First 1
if (-not $dvd) {
    $empty = Get-VMDvdDrive -VMName $VmName | Select-Object -First 1
    if ($empty) {
        Set-VMDvdDrive -VMName $VmName -ControllerNumber $empty.ControllerNumber -ControllerLocation $empty.ControllerLocation -Path $IsoPath
        $dvd = Get-VMDvdDrive -VMName $VmName -ControllerNumber $empty.ControllerNumber -ControllerLocation $empty.ControllerLocation
    } else {
        $dvd = Add-VMDvdDrive -VMName $VmName -Path $IsoPath -Passthru
    }
}
Set-VMFirmware -VMName $VmName -FirstBootDevice $dvd

Get-VM -Name $VmName | Format-List Name, State, Path, Generation, ProcessorCount, MemoryStartup
Write-Host ("vTPM: 有効 / セキュアブート: {0} / ゲスト サービス（Copy-VMFile 用）: {1} / ISO: {2}" -f `
    (Get-VMFirmware -VMName $VmName).SecureBoot, $(if ($guestServiceOk) { "有効" } else { "使えない" }), $dvd.Path)

Start-FromIso

Write-Host "セットアップ: 'プロダクト キーがありません' → Windows 11 Pro → カスタム。アカウントの画面で Shift+F10 → 'start ms-cxh:localonly' でローカルの利用者を作れる。"
Write-Host "入れ終えたら（ホストの管理者の PowerShell）:"
Write-Host "  Set-VMDvdDrive -VMName '$VmName' -Path `$null"
Write-Host "  Checkpoint-VM -Name '$VmName' -SnapshotName clean-os"
if ($guestServiceOk) {
    Write-Host "  Copy-VMFile -Name '$VmName' -SourcePath <banto-scada-desktop.exe> -DestinationPath C:\temp-scada\banto-scada-desktop.exe -CreateFullPath -FileSource Host"
} else {
    Write-Host "  exe は拡張セッションのクリップボードか共有フォルダーで C:\temp-scada\ へ写す（ゲスト サービスが使えないため Copy-VMFile は使えない）"
}
Write-Host "  Checkpoint-VM -Name '$VmName' -SnapshotName clean-<コミット>"
