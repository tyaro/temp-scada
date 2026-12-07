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
2. Hyper-V マネージャーの「クイック作成」で Windows 11 の VM を作る（評価版のイメージでよい）。
3. ネットワークのスイッチを選ぶ。
   - **Default Switch**（既定、設定が要らない）: VM は NAT の内側。A は `vEthernet (Default Switch)` のアドレスで VM から見える。**このアドレスはホストの再起動で変わる**ので、変わったら B の接続先の URL を入れ直す。
   - **外部スイッチ**（仮想スイッチ マネージャーで、A の物理の NIC に紐づけて作る）: VM が A と同じ LAN に出る。A の LAN の IP で接続する。アドレスが固定なら入れ直しは要らない。
4. VM に `banto-scada-desktop.exe` を写す（拡張セッションのクリップボード、または共有フォルダー）。置き場はどこでもよい（例: `C:\temp-scada\banto-scada-desktop.exe`）。
5. VM の Windows 11 には WebView2 が入っている。起動時に `VCRUNTIME140.dll` が無いと出たら、Microsoft の Visual C++ 再頒布可能パッケージ（x64）を入れる。

### 2.3 A の IP アドレスとファイアウォール

A の管理者の PowerShell で:

```powershell
Get-NetIPAddress -AddressFamily IPv4 | Select-Object InterfaceAlias, IPAddress
```

- Default Switch なら `vEthernet (Default Switch)` の行、外部スイッチなら外部スイッチの `vEthernet (…)` の行の IP を使う（以下 `<A の IP>`）。`0.0.0.0` は待ち受けのアドレスで、接続先には使えない。

受信の許可（LAN の待ち受けのポート 8740 だけ。loopback の 8731 は開けない）:

```powershell
New-NetFirewallRule -DisplayName "temp-scada server LAN (S9b-4c)" -Direction Inbound -Protocol TCP -LocalPort 8740 -Action Allow -Profile Private,Public
```

- Default Switch の `vEthernet` はネットワークの種類が「パブリック」になることが多いので `Public` も含める。確認が終わったら `Remove-NetFirewallRule -DisplayName "temp-scada server LAN (S9b-4c)"` で消す。
- 初めて待ち受けたときに Windows の「アクセスを許可する」の窓が出たら、許可せずに閉じてよい（上の規則で足りる。許可すると exe 全体の規則が増える）。

疎通の確かめ（B の PowerShell、A の LAN の待ち受けを有効にした後）:

```powershell
Test-NetConnection <A の IP> -Port 8740
```

`TcpTestSucceeded : True` なら届いている。

### 2.4 消しておくもの（やり直すとき）

- 端末の設定: `%LOCALAPPDATA%\temp-scada\server-connection.json` と `server-connection.configured`（B）。
- server の置き場: `%LOCALAPPDATA%\temp-scada\server\`（A。`terminals.json`・`lan-listen.json`・`lan-certificate.json`・`tagout.db` などがある）。A の開発の DB を残したいときは、消さずに名前を変えて退避する。
- B の登録の鍵: Windows の資格情報マネージャーの「Windows 資格情報」で、名前が `temp-scada-server-terminal` で始まるもの。

## 3. 手順

各段の「見ること」が合わなければ、そこで止めて記録に書く（画面の文・`server` の状態の窓の表示・時刻）。

| 段  | 操作                                                                                                                                                                                     | 見ること                                                                                                                                                                           |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1   | A で Editor を起動（引数なし）。ヘッダーの「server」を押す                                                                                                                               | 「server: この端末」。状態の窓に serviceId。LAN の待ち受けの欄は「無効（この端末と loopback だけ）」                                                                               |
| 2   | A の LAN の欄で「LAN で待ち受け、他の端末へ server を提供する」を入れ、アドレス `0.0.0.0`・ポート `8740` のまま「LAN の設定を保存」                                                      | 「保存しました。LAN で待ち受けています。」。待ち受けの行に `https://0.0.0.0:8740`、証明書の指紋（SHA-256）。**接続先の例は出ず**、別の端末には実際の IP を入れる案内が出る         |
| 3   | B から `Test-NetConnection <A の IP> -Port 8740`                                                                                                                                         | `TcpTestSucceeded : True`                                                                                                                                                          |
| 4   | B で Editor を起動し「server」を押す。接続の設定で「別の端末の server に接続する（共有）」、URL に `http://<A の IP>:8740` を入れて保存                                                  | 保存できない（`invalid_setting`。平文の http はこの計算機だけ）。設定は「この端末で動かす」のまま                                                                                  |
| 5   | 同じく URL に `https://0.0.0.0:8740` を入れて保存                                                                                                                                        | 保存の前に止まる（待ち受けのアドレス）                                                                                                                                             |
| 6   | URL `https://<A の IP>:8740`、serviceId（A の窓から写す）、指紋（A の窓から写す。**最後の 1 組だけ変えて**わざと違える）で保存し、B の Editor を閉じて起動し直す                         | 上端が「server: 未接続」で理由は未登録（登録の前は購読しないので、指紋の違いはまだ出ない）。A の「登録した端末」に何も増えない                                                     |
| 7   | A の窓で「登録の符号を出す」。B の窓で符号と名前（例 `B-VM`）を入れて「この端末を登録する」                                                                                              | B: 登録できず「接続先の証明書が違います（符号は送っていません）」。A: 一覧は増えない。**同じ符号**が次の段で使える（符号が A に届いていない）                                      |
| 8   | B の接続の設定の指紋を正しい値に直して保存し、B の Editor を起動し直す。段 7 の符号で登録する                                                                                            | B: 登録でき、上端が「server: 接続中」。A: 「登録した端末」に `B-VM` が接続中（接続 1）で出る                                                                                       |
| 9   | B の Editor を閉じ、`--runtime <Project のファイル>` で起動する（Project は `examples/` のどれでもよい）                                                                                 | B の Runtime の上端が「server: 接続中」（同じ Windows の利用者なので登録の鍵を共有する）。上端の「札」は件数か「札: 確かめられません」以外の読める表示。A の一覧で `B-VM` が接続中 |
| 10  | A で「証明書を作り直す」→ 確かめの文を読んで「作り直す」                                                                                                                                 | A: 新しい指紋。B: 数秒以内に「server: 証明書が違う」へ変わる。A の一覧で `B-VM` は未接続                                                                                           |
| 11  | B の Runtime を閉じ、Editor を引数なしで起動する（接続の設定は Editor でだけ変えられる）。接続の設定に新しい指紋を入れて保存し、B を閉じて `--runtime <Project のファイル>` で起動し直す | B: 登録し直さずに「server: 接続中」に戻る（同じ端末 id のまま。A の一覧に `B-VM` が 2 行にならない）                                                                               |
| 12  | A の Editor の主窓の × を押す                                                                                                                                                            | 「他の端末へ server を提供中」の確認。本文に「閉じると、他の端末はこの server につながらなくなります」。「書けなくなる」とは書いていない。「やめる」で何も起きない                 |
| 13  | もう一度 × →「トレイに残す」                                                                                                                                                             | A の窓が消え、通知領域に temp-scada のアイコン（ツールチップ「temp-scada: 他の端末へ server を提供中」）。B は「server: 接続中」のまま（数十秒待つ）                               |
| 14  | トレイのアイコンを左クリック                                                                                                                                                             | A の窓が前面に戻り、アイコンが通知領域から消える                                                                                                                                   |
| 15  | すぐにもう一度 × →「トレイに残す」→ アイコンが出たことを確かめる → A の exe をもう一度起動する（二重起動）                                                                               | 2 つ目のプロセスは残らず、隠れていた A の窓が前面に戻り、アイコンが消える                                                                                                          |
| 16  | もう一度 × →「トレイに残す」→ アイコンを右クリック →「終了」                                                                                                                             | A の窓が出て、そのまま終了する（収録の変更候補があればその確認が出る）。アイコンが消え、B は数秒以内に「server: 未接続（届かない）」になる                                         |
| 17  | A を起動し直す                                                                                                                                                                           | LAN の待ち受けは有効のまま（保存されている）、指紋は段 10 の新しい値のまま。B は待つだけで「server: 接続中」に戻る（再接続の間は最長 30 秒）                                       |
| 18  | A の LAN の欄で有効を外して保存                                                                                                                                                          | 「LAN の待ち受けを止めました」。B は「未接続（届かない）」。A の × で LAN の確認が出ず、今までどおり閉じる                                                                         |
| 19  | A を起動し直し、LAN を有効に戻す。A の窓で `B-VM` を「失効」→ 確かめて「失効させる」                                                                                                     | B: 「server がこの端末の鍵を受け付けません（失効）」で再登録の案内。同じ鍵で再接続を繰り返さない（A の一覧で接続の数が増えない）                                                   |
| 20  | 後片付け: ファイアウォールの規則を消す（§2.3）。A の置き場を退避から戻す・B の設定を消す（§2.4）                                                                                         | —                                                                                                                                                                                  |

補足:

- 段 7・10 は §5.1 の受入「指紋の違う server に、登録の符号も鍵も送らない」。段 4 は「平文の http の server に送らない」の保存側（接続側は自動の試験で確かめ済み）。
- 段 9 の札は一覧の読取だけを見る。Runtime からの札の掛け外しは T2 の受入まで送らない（`RUNTIME_TAGOUT_ENFORCED = false`）。
- B の画面の変化は、窓を開いていなくても上端が追う（`server_status_changed`）。上端が変わらないときだけ「状態を読み直す」を押し、そのことを記録に書く。

## 4. 記録

実施日・版（`work` のコミット）・A と B の Windows の版・スイッチの種類（Default Switch／外部）を書いてから、段ごとに「合格」か、合わなかった内容を書く。

- 実施日:
- 版:
- A:
- B:
- スイッチ:

| 段  | 結果 |
| --- | ---- |
| 1   |      |
| 2   |      |
| 3   |      |
| 4   |      |
| 5   |      |
| 6   |      |
| 7   |      |
| 8   |      |
| 9   |      |
| 10  |      |
| 11  |      |
| 12  |      |
| 13  |      |
| 14  |      |
| 15  |      |
| 16  |      |
| 17  |      |
| 18  |      |
| 19  |      |
