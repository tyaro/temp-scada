# 部 C の VM（SCADA-TEST）の画面で使う。パスワードは入力だけで受け、表示も保存もしない。
#   -Step Hub    管理者の Windows PowerShell で 1 回
#   -Step HubRest  Hub がタグと利用者の作成の後で止まったときの続き（管理者）
#   -Step Scada  いつもの（昇格しない）Windows PowerShell で 1 回
#   -Step On / Off / Reset / Audit  試験用の警報の信号、値の初期化、書込みの監査
param([Parameter(Mandatory)][ValidateSet('Hub', 'HubRest', 'Scada', 'On', 'Off', 'Reset', 'Audit')][string]$Step)
$ErrorActionPreference = 'Stop'
if ($env:COMPUTERNAME -ne 'SCADA-TEST') { throw '部 C の VM（SCADA-TEST）で実行してください。' }
$exe = Join-Path $PSScriptRoot 'browser-acceptance-guest.exe'
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if ($Step -in 'Hub', 'HubRest' -and !$admin) { throw '管理者として開いた PowerShell で実行してください。' }
if ($Step -eq 'Scada' -and $admin) { throw '昇格していない PowerShell で実行してください。' }

function Read-Password([string]$Label) {
    $plain = [Net.NetworkCredential]::new('', (Read-Host $Label -AsSecureString)).Password
    if ($plain.Length -lt 8 -or $plain -cnotmatch '^[\x21-\x7e]+$') { throw '半角で 8 文字以上を入れてください。' }
    $plain
}
function Read-NewPassword([string]$Label) {
    $first = Read-Password $Label
    if ((Read-Password "$Label（もう一度）") -cne $first) { throw '2 回の入力が違います。' }
    $first
}
function Wait-Port([int]$Port) {
    for ($i = 0; $i -lt 60; $i++) {
        if (Get-NetTCPConnection -State Listen -LocalPort $Port -ErrorAction SilentlyContinue) { return }
        Start-Sleep -Milliseconds 500
    }
    throw "ポート $Port が待ち受けを始めません。"
}

$lines = @()
if ($Step -in 'Hub', 'HubRest') {
    Start-Service BantoHub
    Wait-Port 8723
}
if ($Step -eq 'Hub') {
    $lines += Read-Password 'Hub の管理者 i8admin のパスワード'
    $lines += Read-NewPassword '新しい利用者 partc-view（閲覧だけ）に付けるパスワード'
    $lines += Read-NewPassword '新しい利用者 partc-op（機器操作・ACK）に付けるパスワード'
} else {
    $lines += Read-Password 'Hub の管理者 i8admin のパスワード'
}
if ($Step -eq 'Scada') {
    if (Get-Process -Name 'banto-scada-desktop' -ErrorAction SilentlyContinue) { throw 'SCADA を閉じてから実行してください。' }
    $store = Join-Path $env:LOCALAPPDATA 'temp-scada'
    if (Test-Path -LiteralPath $store) {
        $aside = 'temp-scada-before-partc-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
        Rename-Item -LiteralPath $store -NewName $aside
        "前の置き場は $aside に残しました。"
    }
}
$OutputEncoding = [Text.Encoding]::ASCII
$lines | & $exe $Step.ToLowerInvariant()
$code = $LASTEXITCODE
$lines = $null
if ($code) { throw "途中で止まりました（$code）。上の最後の行を知らせてください。" }
if ($Step -in 'Hub', 'HubRest') {
    Start-Service BantoAlarmServer
    Wait-Port 8725
    'PASS 警報サーバー'
}
'完了しました。'
