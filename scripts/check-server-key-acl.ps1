<#
.SYNOPSIS
  scada-server の置き場の鍵ファイルを読み書きできる相手を調べる（読むだけ。何も変えない）。

.DESCRIPTION
  許してよい相手は、server を動かすユーザー・SYSTEM・Administrators だけ。置き場の
  フォルダーと鍵のファイルの許可と所有者を SID で照合し、ほかがあれば終了コード 1。
  ファイルの中身は読まない。親のフォルダーは、置き場ごと差し替えられる
  許可（削除・許可の変更・所有権の取得）だけをドライブの直下まで調べる。
  ここが稼働中の server の置き場かどうかは確かめない。手順は docs/project/browser-terminal-acceptance.md §4。

.PARAMETER Directory
  server の置き場の絶対パス。省略すると、これを実行するユーザーの既定の置き場。

.PARAMETER ServerUser
  server を動かすユーザー（例 PC\operator）。省略すると、これを実行するユーザー。
  指定するときは -Directory も要る（既定の置き場は実行する人のもので、server のものではない）。
#>
param(
  [string]$Directory,
  [string]$ServerUser
)
$ErrorActionPreference = 'Stop'

if (-not $Directory) {
  if ($ServerUser) {
    Write-Host 'NG: -ServerUser を指定するときは、server の実際の置き場を -Directory で指定してください'
    exit 1
  }
  $Directory = Join-Path $env:LOCALAPPDATA 'temp-scada\server'
}
if ($Directory -notmatch '^[A-Za-z]:\\') {
  Write-Host "NG: -Directory はこの PC のドライブの絶対パスで指定してください: $Directory"
  exit 1
}

$Directory = [IO.Path]::GetFullPath($Directory)

# ネットワークや subst のドライブでは、実際の親のフォルダーと共有の許可が見えない。
# 固定ディスクで、ボリュームがそのドライブ文字に直接付いているときだけ調べる。
$drive = $Directory.Substring(0, 2)
$kind = try { ([IO.DriveInfo]$drive).DriveType } catch { 'Unknown' }
$volume = ''
if ($kind -eq 'Fixed') {
  $volume = "$(& "$env:SystemRoot\System32\mountvol.exe" "$drive\" /L)".Trim()
}
if ($volume -notmatch '^\\\\\?\\Volume\{[0-9a-fA-F-]+\}\\$') {
  Write-Host "NG: $drive がこの PC の固定ディスクだと確かめられません（種別 $kind）。ネットワークや subst のドライブは調べられません"
  exit 1
}

$sidType = [Security.Principal.SecurityIdentifier]
$user = if ($ServerUser) {
  ([Security.Principal.NTAccount]$ServerUser).Translate($sidType).Value
} else {
  [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
}
# 最後の 2 つ（CREATOR OWNER・OWNER RIGHTS）は所有者のこと。所有者は別に照合する。
$allowed = @($user, 'S-1-5-18', 'S-1-5-32-544', 'S-1-3-0', 'S-1-3-4')

function Get-AccountName([Security.Principal.SecurityIdentifier]$Sid) {
  try { $Sid.Translate([Security.Principal.NTAccount]).Value } catch { $Sid.Value }
}

Write-Host "検査先: $Directory"
Write-Host "server を動かすユーザー: $(Get-AccountName $user)"

$required = Join-Path $Directory 'browser-ca.json'
if (-not (Test-Path -LiteralPath $required -PathType Leaf)) {
  Write-Host "NG: $required がありません（LAN の待ち受けを始めると作られます）"
  exit 1
}
# 置き場に書ける相手は、ファイルを差し替えられる。
$targets = @($Directory, $required)
$lan = Join-Path $Directory 'lan-certificate.json'
if (Test-Path -LiteralPath $lan -PathType Leaf) { $targets += $lan }

$bad = 0
foreach ($target in $targets) {
  Write-Host $target
  $acl = Get-Acl -LiteralPath $target
  $owner = $acl.GetOwner($sidType)
  $ok = $allowed -contains $owner.Value
  if (-not $ok) { $bad++ }
  Write-Host ('  {0} 所有者 {1}' -f $(if ($ok) { 'OK' } else { 'NG' }), (Get-AccountName $owner))
  $rules = @($acl.GetAccessRules($true, $true, $sidType) |
    Where-Object { $_.AccessControlType -eq 'Allow' })
  if ($rules.Count -eq 0) {
    $bad++
    Write-Host '  NG 許可の一覧がありません'
  }
  foreach ($rule in $rules) {
    $ok = $allowed -contains $rule.IdentityReference.Value
    if (-not $ok) { $bad++ }
    Write-Host ('  {0} {1}: {2}' -f $(if ($ok) { 'OK' } else { 'NG' }),
      (Get-AccountName $rule.IdentityReference), $rule.FileSystemRights)
  }
}
# 親を差し替えられる相手は、自分で読める置き場を作り、次に作られる鍵を読める。
# TrustedInstaller は Windows のもの。S-1-15- はアプリのサンドボックスの識別子で、
# そのアプリを動かすユーザー自身の許可も要るため、ほかのユーザーには何も許さない。
$above = $allowed + 'S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464'
$change = 0x40 -bor 0x40000 -bor 0x80000 -bor 0x10000000
for ($item = Get-Item -LiteralPath $Directory -Force; $item; $item = $item.Parent) {
  if ($item.Parent -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    $bad++
    Write-Host "$($item.FullName)`n  NG リンクです。実体のパスを指定してください"
  }
  if ($item.FullName -eq (Get-Item -LiteralPath $Directory -Force).FullName) { continue }
  Write-Host "$($item.FullName)（差し替えの許可だけ）"
  # ドライブの直下そのものは消せない。
  $mask = if ($item.Parent) { $change -bor 0x10000 } else { $change }
  $acl = Get-Acl -LiteralPath $item.FullName
  $found = @()
  $owner = $acl.GetOwner($sidType)
  if ($above -notcontains $owner.Value) { $found += "所有者 $(Get-AccountName $owner)" }
  $found += @($acl.GetAccessRules($true, $true, $sidType) | Where-Object {
      $_.AccessControlType -eq 'Allow' -and
      -not ($_.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly) -and
      ([int]$_.FileSystemRights -band $mask) -and
      $_.IdentityReference.Value -notlike 'S-1-15-*' -and
      $above -notcontains $_.IdentityReference.Value
    } | ForEach-Object { "$(Get-AccountName $_.IdentityReference): $($_.FileSystemRights)" })
  if ($found) {
    $bad += $found.Count
    $found | ForEach-Object { Write-Host "  NG $_" }
  } else {
    Write-Host '  OK'
  }
}

if ($bad) {
  Write-Host "不合格: NG が $bad 件あります"
  exit 1
}
Write-Host '合格: 鍵を読み書きできる、または置き場を差し替えられるのは、server のユーザー・SYSTEM・Administrators だけです'
