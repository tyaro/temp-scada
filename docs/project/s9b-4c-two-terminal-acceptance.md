# S9b-4c 2 台の端末での確認（手順と記録）

作成: 2026-12-07（日本時間）。状態: **手順のみ、未実施**。確認は人が行い、結果をこの文書の「記録」に書く。

[scada-server core の設計](../design/runtime/scada-server-core.md) §3 の 5・12、§5.1、§7 の S9b-4 の受入を、実機の Windows 2 台で確かめる。S9b-4a（#496）・S9b-4b1〜4b3（#497〜#499）は自動の試験（模擬の IPC と loopback の TLS）だけで、別の計算機からの接続・ファイアウォール・トレイ・Windows の資格情報は確かめていない。

## 1. 構成

| 名前 | 役割                                                  | 実体                                                          |
| ---- | ----------------------------------------------------- | ------------------------------------------------------------- |
| A    | server の端末（ローカル、LAN の待ち受けを有効にする） | 開発の PC（ホスト）                                           |
| B    | 共有の端末（A の server に接続する）                  | A の上の Hyper-V の VM（Windows 11）でよい（2026-12-07 確認） |

- A と B は同じ版のビルドを使う（`work` の同じコミット。記録に書く）。
- 実 Hub は要らない（server の接続・登録・札の一覧だけを見る）。Hub が無い表示は気にしない。
- 認証は延期中なので、server のフェーズは開発・初期設定（`commissioning`）のまま。LAN の設定と証明書の作り直しはこのフェーズでだけできる。

## 2. 準備

### 2.1 配布版のビルド（A で）

```powershell
pnpm install
pnpm build
cd apps/banto-scada/src-tauri
cargo build --release --locked --features tauri/custom-protocol
```

- 出力は `apps/banto-scada/src-tauri/target/release/banto-scada-desktop.exe`（画面は exe に入る。`custom-protocol` を付けないと devUrl を読んで真っ白になる）。
- tauri の CLI・インストーラーは使わない（`bundle` は無効）。exe を 1 つ写せば動く。

### 2.2 Hyper-V の VM（B）

1. Hyper-V を有効にする（管理者の PowerShell で `Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All`、再起動）。
2. Windows 11 の VM を作る。Microsoft の Windows 11 のダウンロードのページから x64 のマルチエディション ISO（日本語）を落とし、ページに載っている SHA-256 と照合してから、管理者の PowerShell で次を実行する（既定: VM 名 `temp-scada-B`、置き場 `D:\Hyper-V`、第 2 世代・セキュアブート・vTPM、メモリ 4GB（動的・上限 6GB）、4 コア、ディスク 80GB（可変）、Default Switch）。

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\s9b-4c-create-vm.ps1 -IsoPath <ISO のパス>
   ```

   - 同じ名前の VM・ディスクが既にあれば何も変えずに止まる。
   - **作成の途中で止まったとき**（vTPM・ゲスト サービス・DVD・起動のどこかで誤り）は、VM を消さずに同じ命令に `-Resume` を付けて流し直す。作りかけの VM が第 2 世代で、置き場とディスクがこのスクリプトの既定と同じこと、止まっていることを確かめてから、残りの設定を続ける（どの設定も、何度流しても同じ結果になる）。違えば何も変えずに止まる。動いていれば `Stop-VM -Name temp-scada-B -TurnOff` で止めてから。
   - スクリプトは最後に VM を起動して vmconnect を開き、ホストから VM のキーボードへ Enter を送り続ける（ISO の「Press any key」は数秒で消え、vmconnect のキーが届かないことが多い。2026-12-08 の構築で確認）。**セットアップに進まず「Virtual Machine Boot Summary」が出たら**、`powershell -ExecutionPolicy Bypass -File scripts\s9b-4c-create-vm.ps1 -BootOnly` で起動し直す（設定は変えず、VM を電源から入れ直して Enter を送る）。
   - ゲスト サービス（`Copy-VMFile` 用）が見つからない・有効にできないときは、警告を出して続け、最後の案内で exe を拡張セッションのクリップボードか共有フォルダーで写すよう案内する（手順 4）。
   - セットアップは「プロダクト キーがありません」→ Windows 11 Pro → カスタム。アカウントの画面で `Shift+F10` → `start ms-cxh:localonly` でローカルの利用者を作れる。入れ終えたら DVD を外し、チェックポイント `clean-os` を取る（スクリプトの最後に命令を出す）。
   - Hyper-V マネージャーの「クイック作成」でもよい（評価版のイメージでよい）。

3. ネットワークのスイッチを選ぶ。
   - **Default Switch**（既定、設定が要らない）: VM は NAT の内側。A は `vEthernet (Default Switch)` のアドレスで VM から見える。**このアドレスはホストの再起動で変わる**ので、変わったら B の接続先の URL を入れ直す。
   - **外部スイッチ**（仮想スイッチ マネージャーで、A の物理の NIC に紐づけて作る）: VM が A と同じ LAN に出る。A の LAN の IP で接続する。アドレスが固定なら入れ直しは要らない。
4. VM に `banto-scada-desktop.exe` を写す。スクリプトがゲスト サービスを「有効」と出したときは、ホストの管理者の PowerShell で `Copy-VMFile -Name temp-scada-B -SourcePath <exe> -DestinationPath C:\temp-scada\banto-scada-desktop.exe -CreateFullPath -FileSource Host`。「使えない」と出たときは、拡張セッションのクリップボードか共有フォルダーで写す。写したらチェックポイント `clean-<コミット>` を取り、試験の後はそこへ戻す。
   - チェックポイントは動いている VM の状態ごと戻すので、IP も取った時点の割り当てのまま戻る（Default Switch のネットワークが変わっていると A に届かない。2026-12-08 に確認）。戻したら B で `ipconfig /release; ipconfig /renew` を行い、B の IP を調べ直す。
   - **B の IP が変わったら、疎通を確かめる前に §2.3 の「B の IP が変わったとき」で A の規則の接続元を照合する**（試験の規則は B の IP に絞っているので、古い IP のままでは新しい B から届かない）。
   - B の Windows は ping に応えるが、A は既定で ping に応えないことがあるので、疎通は ping でなく §2.3 の `Test-NetConnection <A の IP> -Port 8740` で確かめる。

5. VM の Windows 11 には WebView2 が入っている。起動時に `VCRUNTIME140.dll` が無いと出たら、Microsoft の Visual C++ 再頒布可能パッケージ（x64）を入れる。

### 2.3 A の IP アドレスとファイアウォール

A の管理者の PowerShell で:

```powershell
Get-NetIPAddress -AddressFamily IPv4 | Select-Object InterfaceAlias, IPAddress
```

- Default Switch なら `vEthernet (Default Switch)` の行、外部スイッチなら外部スイッチの `vEthernet (…)` の行の IP を使う（以下 `<A の IP>`）。`0.0.0.0` は待ち受けのアドレスで、接続先には使えない。

受信の許可は、**試験用の経路（A の `vEthernet` の NIC）と B の IP からの TCP 8740 だけ**にする（#500 オーナー）。待ち受けは既定の `0.0.0.0` のまま試すが、Windows の許可は絞る。loopback の 8731 は開けない。B の IP は B の PowerShell の `Get-NetIPAddress -AddressFamily IPv4` で調べる（以下 `<B の IP>`）。

```powershell
$ErrorActionPreference = "Stop"
$fwGroup = "temp-scada S9b-4c"
# 同じ名前の組が既にあれば止める（前回の残り。中身を確かめてから人が判断する）
if (Get-NetFirewallRule -Group $fwGroup -ErrorAction SilentlyContinue) { throw "$fwGroup の規則が既にあります" }
New-NetFirewallRule -Group $fwGroup -DisplayName "temp-scada server LAN (S9b-4c)" -Direction Inbound -Protocol TCP -LocalPort 8740 -Action Allow -InterfaceAlias "<A の vEthernet の名前>" -RemoteAddress <B の IP> -Profile Any
```

- `-InterfaceAlias` は上の `Get-NetIPAddress` の `InterfaceAlias`（例 `vEthernet (Default Switch)`）。NIC と接続元で絞るので、ネットワークの種類（Default Switch は「パブリック」になりやすい）によらず `-Profile Any` でよい。
- 外部スイッチを使うのは、隔離した試験用の LAN（他の機器の無いスイッチ）のときだけにする。会社・家庭の LAN に A の 8740 を出さない。
- 片付けは**この組の規則だけ**を消す: `Get-NetFirewallRule -Group "temp-scada S9b-4c"` で 1 件だけであることを確かめ、`Remove-NetFirewallRule -Group "temp-scada S9b-4c"`。名前で検索して消さない（既存の運用の規則を巻き込むため、#500 オーナー）。
- 初めて待ち受けたときに Windows の「アクセスを許可する」の窓が出たら、**許可せずに**閉じる。誤って許可してしまったときは、その旨と時刻を記録に書き、規則は消さずにオーナーに相談する（名前が似ているだけの既存の規則と見分けられないため）。

**B の IP が変わったとき**（チェックポイントへ戻した、`ipconfig /renew` をした、ホストを再起動した）は、疎通を確かめる前に次の 3 つを照合する（#501 オーナー）。物理の LAN へ開いたり、接続元を広げたりはしない。

1. A の今の IP（A で `Get-NetIPAddress -AddressFamily IPv4 -InterfaceAlias "vEthernet (Default Switch)"`）と、B の接続の設定の URL（`https://<A の IP>:8740`）が合っている。合わなければ B の Editor で URL を直す。
2. B の今の IP（B で `Get-NetIPAddress -AddressFamily IPv4`）を調べる。
3. A の試験の規則の接続元を見て、B の今の IP と違えば、**試験の組の 1 件だけ**を書き換える（A の管理者の PowerShell）:

   ```powershell
   $fwGroup = "temp-scada S9b-4c"
   $rules = @(Get-NetFirewallRule -Group $fwGroup)
   if ($rules.Count -ne 1) { throw "$fwGroup の規則が $($rules.Count) 件です（1 件のはず）" }
   $rules[0] | Get-NetFirewallAddressFilter | Select-Object RemoteAddress   # 今の接続元
   $rules[0] | Get-NetFirewallAddressFilter | Set-NetFirewallAddressFilter -RemoteAddress <B の今の IP>
   ```

疎通の確かめ（B の PowerShell、A の LAN の待ち受けを有効にした後）:

```powershell
Test-NetConnection <A の IP> -Port 8740
```

`TcpTestSucceeded : True` なら届いている。

### 2.4 既存のデータを守る（必ず先に読む）

この確認は A の server の置き場（登録した端末・証明書・札の DB）と、B の設定・登録の鍵を作り・変える。既存のデータを失わないよう、次のどちらかで行う（#500 オーナー）。

- **推奨**: A は試験専用の Windows の利用者でサインインして行う（`%LOCALAPPDATA%` と資格情報が別になる）。B は使い捨ての VM（チェックポイントを取っておき、終わったら戻すか消す）。
- **既存の利用者で行うとき**: 次の退避と復元を必ず行う。

退避（試験の前、A・B それぞれで。アプリを**すべて閉じてから**。トレイに残っていないことも確かめる）。**退避が 1 つでも失敗したら試験を始めない**（#500 オーナー）。次をそのまま実行する（失敗すると移した分を戻して止まる）:

```powershell
$ErrorActionPreference = "Stop"
$base = "$env:LOCALAPPDATA\temp-scada"
$keep = "$env:LOCALAPPDATA\temp-scada-backup-$(Get-Date -Format yyyyMMdd-HHmmss)-s9b4c"
$names = "server", "server-connection.json", "server-connection.configured"
New-Item -ItemType Directory $keep | Out-Null   # 既にあれば失敗して止まる（毎回新しい退避先）
$moved = @()
try {
  foreach ($name in $names) {
    if (Test-Path -LiteralPath "$base\$name") {
      Move-Item -LiteralPath "$base\$name" -Destination "$keep\$name"
      $moved += $name
    }
  }
  # どれも $base に残っていないことを確かめる
  foreach ($name in $names) { if (Test-Path -LiteralPath "$base\$name") { throw "$name が退避できていません" } }
  "退避しました: $keep（$($moved -join ', ')）"
} catch {
  foreach ($name in $moved) { Move-Item -LiteralPath "$keep\$name" -Destination "$base\$name" }
  throw "退避に失敗したため、移した分を戻しました。試験を始めないでください: $_"
}
```

- 最後に「退避しました: …」が出たときだけ試験を始める。赤い誤りで終わったら始めない（原因はアプリが動いている・ファイルを開いている、など）。
- `server` は A の置き場（`terminals.json`・`lan-listen.json`・`lan-certificate.json`・`tagout.db` など）。B では無ければ何もしない。
- 退避先のパス（`$keep`）と、移した項目を記録に書く。

復元（試験の後。**途中で不合格になって確認を止めた場合も必ず行う**）:

1. A・B のアプリをすべて閉じる（トレイも）。
2. 次を実行する（`$keep` は退避のときに出た退避先のパス）。退避のときに `$base` に 3 項目が残っていないことを確かめてから始めたので、**今 `$base` にある 3 項目はどれも試験で作ったもの**（試験の前に無かった項目も含む。段 2 の後に途中で止めた場合も同じ）。それをすべて試験の結果の置き場へ移してから、退避した項目だけを戻す（#500 オーナー）。

   ```powershell
   $ErrorActionPreference = "Stop"
   $base = "$env:LOCALAPPDATA\temp-scada"
   $keep = "<退避先のパス>"
   $result = "$keep-result"
   $names = "server", "server-connection.json", "server-connection.configured"
   New-Item -ItemType Directory $result | Out-Null
   foreach ($name in $names) {
     if (Test-Path -LiteralPath "$base\$name") { Move-Item -LiteralPath "$base\$name" -Destination "$result\$name" }
   }
   foreach ($name in $names) {
     if (Test-Path -LiteralPath "$keep\$name") { Move-Item -LiteralPath "$keep\$name" -Destination "$base\$name" }
   }
   if (Get-ChildItem -LiteralPath $keep) { throw "退避先に戻していない項目があります: $keep" }
   Remove-Item -LiteralPath $keep
   "戻しました。試験で作ったものは $result にあります"
   ```

   - 試験の前に無かった項目は、戻した後も `$base` に無い（B が試験用の A を向いたまま残らない）。
   - 誤りで止まったら、`$base`・`$keep`・`$result` の中身を見て手で揃え、記録に書く。`$result` は確かめが終わったら消してよい。

3. B の登録の鍵は、**今回の A の server の 1 件だけ**を消す。名前（ターゲット）は `<A の serviceId>.temp-scada-server-terminal`。`cmdkey /list | Select-String temp-scada-server-terminal` で確かめ、`cmdkey /delete:<A の serviceId>.temp-scada-server-terminal` で消す。ほかの serviceId の項目は触らない。
4. ファイアウォールの規則を消す（§2.3 の組の規則だけ）。

## 3. 手順

各段の「見ること」が合わなければ、そこで止めて記録に書く（画面の文・`server` の状態の窓の表示・時刻）。

**段階 3 A5（2026-12-09）より後の版で行うときの読み替え**: 下の表は §4 の記録（`919e012c`）の版の手順で、登録の符号と serviceId・指紋の手入力を使う。A5 でこれらを外したので、今の版では次のように読み替える（[端末のつなぎ方](../design/runtime/scada-server-terminal-connection.md) §5.4）。§4 の記録は書き換えない。

| 段   | 今の版での操作と見ること                                                                                                                                                                                                                                                |
| ---- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 4・5 | B の接続の設定で「共有」を選び、URL に `http://<A の IP>:8740`・`https://0.0.0.0:8740` を入れて「承認で登録する」で申し込む。serviceId・指紋の欄は無い。平文の http・待ち受けのアドレスは申し込みの前か申し込みで止まり、A の承認待ちに何も出ない                       |
| 6・7 | 指紋をわざと違える操作は無い（指紋は申し込みで受け取る）。代わりに、段 8 で登録した後に段 10 の証明書の作り直しで、指紋の違う server に何も送らないことを確かめる                                                                                                       |
| 8    | B で URL `https://<A の IP>:8740`（探索の候補を選んでもよい）と名前（例 `B-VM`）を入れて「承認を申し込む」。A の状態の窓の承認待ちで番号を開き、B の画面の番号と同じなら A で「承認」、B で「server の画面と一致」。B の Editor を起動し直す。見ることは表の段 8 と同じ |
| 11   | B の接続の設定で「承認で登録する」から申し込み直し、A で承認、B で一致して起動し直す（新しい指紋を受け取る）。A で古い `B-VM` の行を失効させる。A の「登録した端末」は新しい行が接続中、古い行は失効                                                                    |

| 段  | 操作                                                                                                                                                                                                                                                       | 見ること                                                                                                                                                                           |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | A で Editor を起動（引数なし）。ヘッダーの「server」を押す                                                                                                                                                                                                 | 「server: この端末」。状態の窓に serviceId。LAN の待ち受けの欄は「無効（この端末と loopback だけ）」                                                                               |
| 2   | A の LAN の欄で「LAN で待ち受け、他の端末へ server を提供する」を入れ、アドレス `0.0.0.0`・ポート `8740` のまま「LAN の設定を保存」                                                                                                                        | 「保存しました。LAN で待ち受けています。」。待ち受けの行に `https://0.0.0.0:8740`、証明書の指紋（SHA-256）。**接続先の例は出ず**、別の端末には実際の IP を入れる案内が出る         |
| 3   | B から `Test-NetConnection <A の IP> -Port 8740`                                                                                                                                                                                                           | `TcpTestSucceeded : True`                                                                                                                                                          |
| 4   | B で Editor を起動し「server」を押す。接続の設定で「別の端末の server に接続する（共有）」、URL に `http://<A の IP>:8740`、serviceId に A の状態の窓の serviceId を写して保存（serviceId が空だと画面の検査で先に止まり、平文の http の拒否まで届かない） | 保存できない（`invalid_setting`。平文の http はこの計算機だけ）。設定は「この端末で動かす」のまま                                                                                  |
| 5   | 同じく URL に `https://0.0.0.0:8740`、serviceId と指紋に A の状態の窓の値を写して保存                                                                                                                                                                      | 保存の前に止まる（待ち受けのアドレス）                                                                                                                                             |
| 6   | URL `https://<A の IP>:8740`、serviceId（A の窓から写す）、指紋（A の窓から写す。**最後の 1 組だけ変えて**わざと違える）で保存し、B の Editor を閉じて起動し直す                                                                                           | 上端が「server: 未接続」で理由は未登録（登録の前は購読しないので、指紋の違いはまだ出ない）。A の「登録した端末」に何も増えない                                                     |
| 7   | A の窓で「登録の符号を出す」。B の窓で符号と名前（例 `B-VM`）を入れて「この端末を登録する」                                                                                                                                                                | B: 登録できず「接続先の証明書が違います（符号は送っていません）」。A: 一覧は増えない。**同じ符号**が次の段で使える（符号が A に届いていない）                                      |
| 8   | B の接続の設定の指紋を正しい値に直して保存し、B の Editor を起動し直す。段 7 の符号で登録する。登録の後に出る「端末の id」と、A の「登録した端末」の行の数を記録する                                                                                       | B: 登録でき、上端が「server: 接続中」。A: 「登録した端末」に `B-VM` が接続中（接続 1）で出る                                                                                       |
| 9   | B の Editor を閉じ、`--runtime <Project のファイル>` で起動する（Project は `examples/` のどれでもよい）                                                                                                                                                   | B の Runtime の上端が「server: 接続中」（同じ Windows の利用者なので登録の鍵を共有する）。上端の「札」は件数か「札: 確かめられません」以外の読める表示。A の一覧で `B-VM` が接続中 |
| 10  | A で「証明書を作り直す」→ 確かめの文を読んで「作り直す」                                                                                                                                                                                                   | A: 新しい指紋。B: 数秒以内に「server: 証明書が違う」へ変わる。A の一覧で `B-VM` は未接続                                                                                           |
| 11  | B の Runtime を閉じ、Editor を引数なしで起動する（接続の設定は Editor でだけ変えられる）。接続の設定に新しい指紋を入れて保存し、B を閉じて `--runtime <Project のファイル>` で起動し直す                                                                   | B: 登録し直さずに「server: 接続中」に戻る。A の「登録した端末」の行の数が段 8 と同じで、接続中の行の端末の id が段 8 の id と同じ（再登録なしの復帰）                              |
| 12  | A の Editor の主窓の × を押す                                                                                                                                                                                                                              | 「他の端末へ server を提供中」の確認。本文に「閉じると、他の端末はこの server につながらなくなります」。「書けなくなる」とは書いていない。「やめる」で何も起きない                 |
| 13  | もう一度 × →「トレイに残す」                                                                                                                                                                                                                               | A の窓が消え、通知領域に temp-scada のアイコン（ツールチップ「temp-scada: 他の端末へ server を提供中」）。B は「server: 接続中」のまま（数十秒待つ）                               |
| 14  | トレイのアイコンを左クリック                                                                                                                                                                                                                               | A の窓が前面に戻り、アイコンが通知領域から消える                                                                                                                                   |
| 15  | すぐにもう一度 × →「トレイに残す」→ アイコンが出たことを確かめる → A の exe をもう一度起動する（二重起動）                                                                                                                                                 | 2 つ目のプロセスは残らず、隠れていた A の窓が前面に戻り、アイコンが消える                                                                                                          |
| 16  | もう一度 × →「トレイに残す」→ アイコンを右クリック →「終了」                                                                                                                                                                                               | A の窓が出て、そのまま終了する（収録の変更候補があればその確認が出る）。アイコンが消え、B は数秒以内に「server: 未接続（届かない）」になる                                         |
| 17  | A を起動し直す                                                                                                                                                                                                                                             | LAN の待ち受けは有効のまま（保存されている）、指紋は段 10 の新しい値のまま。B は待つだけで「server: 接続中」に戻る（再接続の間は最長 30 秒）                                       |
| 18  | A の LAN の欄で有効を外して保存                                                                                                                                                                                                                            | 「LAN の待ち受けを止めました」。B は「未接続（届かない）」。A の × で LAN の確認が出ず、今までどおり閉じる                                                                         |
| 19  | A を起動し直し、LAN を有効に戻す。A の窓で `B-VM` を「失効」→ 確かめて「失効させる」                                                                                                                                                                       | B: 「server がこの端末の鍵を受け付けません（失効）」で再登録の案内。同じ鍵で再接続を繰り返さない（A の一覧で接続の数が増えない）                                                   |
| 20  | 後片付け: §2.4 の「復元」を行う（途中で止めた場合も）                                                                                                                                                                                                      | 退避したものが戻り、今回の資格情報の 1 件とファイアウォールの規則（`-Group "temp-scada S9b-4c"`）が無い                                                                            |

補足:

- 段 7・10 は §5.1 の受入「指紋の違う server に、登録の符号も鍵も送らない」。段 4 は「平文の http の server に送らない」の保存側（接続側は自動の試験で確かめ済み）。
- 段 9 の札は一覧の読取だけを見る。Runtime からの札の掛け外しは T2 の受入まで送らなかった（`RUNTIME_TAGOUT_ENFORCED = false`。#315 T2b で有効にした）。
- B の画面の変化は、窓を開いていなくても上端が追う（`server_status_changed`）。上端が変わらないときだけ「状態を読み直す」を押し、そのことを記録に書く。

## 4. 記録

実施日・版（`work` のコミット）・A と B の Windows の版・スイッチの種類（Default Switch／外部）・退避先を書いてから、段ごとに「合格」か、合わなかった内容を書く。**登録の符号・端末の鍵は記録に書かない**（端末の id・指紋・serviceId は書いてよい）。途中で不合格になったら確認はそこで止めてよいが、段 20 の後片付けは必ず行う。

- 実施日: 2026-12-08（02:22〜02:48、日本時間）
- 版: `919e012c`（A・B とも同じ配布版のビルド）
- A: Windows 11 Pro 26300（ホスト、既存の利用者で退避と復元）
- B: Windows 11 Pro 26300（Hyper-V の VM `temp-scada-B`、チェックポイント `clean-919e012c` から）
- スイッチ: Default Switch（A `172.25.0.1`、B `172.25.12.36`）
- 退避先: `%LOCALAPPDATA%\temp-scada-backup-20261208-021518-s9b4c`（移した項目なし。3 項目とも元から無かった。試験で作ったものは `…-result` へ）

| 段  | 結果                                                                                                                                                                                |
| --- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | 合格                                                                                                                                                                                |
| 2   | 合格（`0.0.0.0:8740` と loopback `127.0.0.1:8731` で待ち受け。Windows の許可の窓は出ず、exe 向けの規則も増えていない）                                                              |
| 3   | 合格（`TcpTestSucceeded : True`。ping は A が応えないので失敗するが想定どおり）                                                                                                     |
| 4   | 合格                                                                                                                                                                                |
| 5   | 合格                                                                                                                                                                                |
| 6   | 合格（指紋の最後の 1 組を `77` に変えた。気づき: 理由の日本語の下に server の英語の message「register this terminal with a code issued on the server」がそのまま出る）              |
| 7   | 合格（「接続先の証明書が違います（符号は送っていません）」。A の一覧は増えず、`terminals.json` も作られない）                                                                       |
| 8   | 合格（端末 id `01a2518f-67d7-72b3-867a-a522bd965f05`、A の一覧は `B-VM` の 1 行で接続中）                                                                                           |
| 9   | 合格（Runtime は `examples/demo-water.project.json`。上端は「server: 接続中（172.25.0.1:8740）」「札 0」）                                                                          |
| 10  | 合格（指紋が `C1:AB:…:8F:76` から `62:17:…:D5:19` へ。B は「server: 証明書が違う」「札: 確かめられません」、A の一覧で未接続）                                                      |
| 11  | 合格（再登録なしで接続中に戻り、A の一覧は 1 行のまま同じ端末 id）                                                                                                                  |
| 12  | 合格                                                                                                                                                                                |
| 13  | 合格                                                                                                                                                                                |
| 14  | 合格                                                                                                                                                                                |
| 15  | 合格                                                                                                                                                                                |
| 16  | 合格（終了の後、A のプロセスと 8740・8731 の待ち受けは残らない。B は「server: 未接続」。札は一時的に「札: 確認中」と出てから「札: 確かめられません」になった）                      |
| 17  | 合格                                                                                                                                                                                |
| 18  | 合格                                                                                                                                                                                |
| 19  | 合格（B の窓に失効の理由と再登録の案内。失効の後 30 秒の観察で B からの新しい接続は無い。気づき: 失効の前からの TCP の接続 4 本が使われないまま開いている）                         |
| 20  | 合格（A は §2.4 の復元で 3 項目を `…-result` へ移し、置き場に残らない。組 `temp-scada S9b-4c` の規則は 0 件、exe 向けの規則も無い。B は `clean-919e012c` へ戻し、登録の鍵も消えた） |
