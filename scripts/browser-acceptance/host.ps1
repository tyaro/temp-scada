# 部 C の VM と隔離した網を、ホスト（MSI-A13）の管理者の PowerShell 7 で用意する。
#   -Step Create     A のチェックポイント、専用スイッチ、before-browser-kit からの B の複製
#   -Step Files      ファイルの転送だけ（道具を直したとき）
#   -Step Cert       A の C:\PartC に保存した認証局の証明書（1 つ）を、B の C:\PartC へ運ぶ
#   -Step Configure  ゲストの IP・網の種類・ファイアウォール、ファイルの転送
# ホストの網・ファイアウォール・証明書は変えない。
# 先にゲストの道具を作る（リポジトリの直下、PowerShell）:
#   $env:CARGO_TARGET_DIR = 'target/browser-acceptance'
#   $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
#   cargo build --manifest-path scripts/browser-acceptance/Cargo.toml --target x86_64-pc-windows-msvc
param([Parameter(Mandatory)][ValidateSet('Create', 'Configure', 'Files', 'Cert')][string]$Step)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($env:COMPUTERNAME -ne 'MSI-A13') { throw 'MSI-A13 で実行してください。' }
$me = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
if (!$me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) { throw '管理者の PowerShell で実行してください。' }

$a = 'temp-scada-B'          # SCADA・Hub・警報サーバーの側
$b = 'temp-scada-partc-term' # ブラウザ端末の側
$switch = 'PartC-Private'
$base = 'before-browser-kit'
$mark = 'before-partc'
$place = 'D:\HyperV-PartC'
. "$PSScriptRoot\switch-check.ps1"

if ($Step -eq 'Create') {
    # 同じ名前の外部・内部スイッチがあれば、何も作る前に止まる。
    if (@(Get-VMSwitch -Name $switch -ErrorAction SilentlyContinue).Count) { Assert-PrivateSwitch $switch | Out-Null }
    if (Get-VM -Name $b -ErrorAction SilentlyContinue) { throw "$b は既にあります。" }
    if (Test-Path -LiteralPath $place) { throw "$place は既にあります。" }
    if (@(Get-VMSnapshot -VMName $a -Name $mark -ErrorAction SilentlyContinue).Count) { throw "$mark は既にあります。" }
    if (@(Get-VMSnapshot -VMName $a -Name $base).Count -ne 1) { throw "$base が 1 つではありません。" }
    if ((Get-PSDrive D).Free -lt 80GB) { throw 'D: の空きが 80 GB 未満です。' }
    "A のチェックポイント $mark を作ります。"
    Checkpoint-VM -Name $a -SnapshotName $mark
    if (!(Get-VMSwitch -Name $switch -ErrorAction SilentlyContinue)) { New-VMSwitch -Name $switch -SwitchType Private | Out-Null }
    Assert-PrivateSwitch $switch | Out-Null
    "$base を書き出します（数分かかります）。"
    Export-VMSnapshot -VMName $a -Name $base -Path "$place\export"
    $config = @(Get-ChildItem "$place\export" -Recurse -Filter *.vmcx)
    if ($config.Count -ne 1) { throw '書き出した構成が 1 つではありません。' }
    $vm = Import-VM -Path $config[0].FullName -Copy -GenerateNewId -VirtualMachinePath "$place\vm" `
        -SnapshotFilePath "$place\vm" -SmartPagingFilePath "$place\vm" -VhdDestinationPath "$place\vhd"
    Rename-VM -VM $vm -NewName $b
    if ((Get-VM -Name $b).State -ne 'Off') { Stop-VM -Name $b -TurnOff }
    Set-VM -Name $b -AutomaticCheckpointsEnabled $false
    Set-VMMemory -VMName $b -DynamicMemoryEnabled $true -StartupBytes 3GB -MinimumBytes 2GB -MaximumBytes 4GB
    # 複製は元の MAC を引き継ぐことがある。同じスイッチで重ならないように決めて付ける。
    Get-VMNetworkAdapter -VMName $b | Set-VMNetworkAdapter -StaticMacAddress '00155DC0C002'
    Assert-PrivateSwitch $switch | Out-Null
    foreach ($name in $a, $b) { Get-VMNetworkAdapter -VMName $name | Connect-VMNetworkAdapter -SwitchName $switch }
    Assert-Isolated $switch $a, $b
    Start-VM -Name $b
    Get-VM -Name $a, $b | Format-Table Name, State, MemoryAssigned
    Get-VMNetworkAdapter -VMName $a, $b | Format-Table VMName, SwitchName, MacAddress
    'PASS Create'
    return
}

Assert-Isolated $switch $a, $b
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$files = @(
    "$repo\apps\banto-scada\src-tauri\target\release\banto-scada-desktop.exe"
    "$repo\target\browser-acceptance\x86_64-pc-windows-msvc\debug\browser-acceptance-guest.exe"
    "$repo\scripts\browser-acceptance\guest.ps1"
    "$repo\scripts\check-server-key-acl.ps1"
)
if ((Get-FileHash $files[0]).Hash -ne 'AFDDE514D7546E1E028E5A8AD4505C0218AC178CE7DB6290EBD0DFF48D0B9FFF') { throw 'SCADA の実行ファイルが確かめた版と違います。' }

$network = {
    param($Address, $Name)
    $ErrorActionPreference = 'Stop'
    $nic = @(Get-NetAdapter | Where-Object Status -eq 'Up')
    if ($nic.Count -ne 1) { throw '有効なアダプターが 1 つではありません。' }
    $index = $nic[0].ifIndex
    Set-NetIPInterface -InterfaceIndex $index -AddressFamily IPv4 -Dhcp Disabled
    Get-NetIPAddress -InterfaceIndex $index -AddressFamily IPv4 -ErrorAction SilentlyContinue |
        Where-Object IPAddress -ne $Address | Remove-NetIPAddress -Confirm:$false
    if (!(Get-NetIPAddress -InterfaceIndex $index -IPAddress $Address -ErrorAction SilentlyContinue)) {
        New-NetIPAddress -InterfaceIndex $index -IPAddress $Address -PrefixLength 24 | Out-Null
    }
    for ($i = 0; $i -lt 30; $i++) {
        $net = Get-NetConnectionProfile -InterfaceIndex $index -ErrorAction SilentlyContinue
        if ($net -and $net.NetworkCategory -eq 'Private') { break }
        if ($net) { Set-NetConnectionProfile -InterfaceIndex $index -NetworkCategory Private -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 1
    }
    if (!$net -or $net.NetworkCategory -ne 'Private') { throw '網の種類をプライベートにできません。' }
    if ($env:COMPUTERNAME -ne $Name) { Rename-Computer -NewName $Name; "$Name へ改名しました（次の起動から）。" }
    "PASS $Address プライベート"
}
$credential = Get-Credential -UserName 'user' -Message 'VM の Windows の利用者 user'

if ($Step -eq 'Cert') {
    $temp = Join-Path ([IO.Path]::GetTempPath()) ('partc-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $temp | Out-Null
    $from = New-PSSession -VMName $a -Credential $credential
    $to = New-PSSession -VMName $b -Credential $credential
    try {
        $found = @(Invoke-Command -Session $from { Get-ChildItem C:\PartC -File | Where-Object Extension -in '.crt', '.cer', '.pem' | ForEach-Object FullName })
        if ($found.Count -ne 1) { throw "A の C:\PartC の証明書が 1 つではありません（$($found.Count) 個）。" }
        $name = Split-Path $found[0] -Leaf
        Copy-Item -Path $found[0] -Destination $temp -FromSession $from
        if ((Get-Content -LiteralPath "$temp\$name" -Raw) -match 'PRIVATE KEY') { throw '秘密鍵を含むファイルです。運びません。' }
        Invoke-Command -Session $to { New-Item -ItemType Directory -Force C:\PartC | Out-Null }
        Copy-Item -LiteralPath "$temp\$name" -Destination C:\PartC -ToSession $to
        "PASS Cert B の C:\PartC\$name"
    } finally {
        Remove-PSSession $from, $to
        Remove-Item -LiteralPath $temp -Recurse -Force
    }
    return
}

$session = New-PSSession -VMName $a -Credential $credential
try {
    if ($Step -eq 'Configure') { Invoke-Command -Session $session -ScriptBlock $network -ArgumentList '192.168.250.1', 'SCADA-TEST' }
    Invoke-Command -Session $session { New-Item -ItemType Directory -Force C:\PartC | Out-Null }
    foreach ($file in $files) {
        Copy-Item -LiteralPath $file -Destination C:\PartC -ToSession $session -Force
        $there = Invoke-Command -Session $session { param($n) (Get-FileHash (Join-Path C:\PartC $n)).Hash } -ArgumentList (Split-Path $file -Leaf)
        if ($there -ne (Get-FileHash -LiteralPath $file).Hash) { throw "転送したファイルが違います: $file" }
    }
    if ($Step -eq 'Files') { 'PASS Files'; return }
    Invoke-Command -Session $session {
        $exe = 'C:\PartC\banto-scada-desktop.exe'
        Get-NetFirewallRule -Group 'PartC' -ErrorAction SilentlyContinue | Remove-NetFirewallRule
        $common = @{ Group = 'PartC'; Direction = 'Inbound'; Action = 'Allow'; Program = $exe; Profile = 'Private'; RemoteAddress = '192.168.250.0/24' }
        New-NetFirewallRule @common -DisplayName 'PartC SCADA 8740' -Protocol TCP -LocalPort 8740 | Out-Null
        New-NetFirewallRule @common -DisplayName 'PartC mDNS' -Protocol UDP -LocalPort 5353 | Out-Null
        'PASS ファイルとファイアウォール'
    }
} finally { Remove-PSSession $session }

$session = New-PSSession -VMName $b -Credential $credential
try {
    Invoke-Command -Session $session -ScriptBlock $network -ArgumentList '192.168.250.2', 'SCADA-TERM'
    Invoke-Command -Session $session {
        'B: ' + [Environment]::OSVersion.Version + ' / Edge ' + (Get-Item 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe').VersionInfo.ProductVersion
    }
} finally { Remove-PSSession $session }
Restart-VM -Name $b -Force
'PASS Configure（B は改名のため起動し直しています）'
