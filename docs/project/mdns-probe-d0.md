# mDNS をこの PC で確かめた記録（段階 2 D0）

状態: **確かめた記録（この PC 1 台だけ）**。日付 2026-12-09。設計は [端末の接続](../design/runtime/scada-server-terminal-connection.md) の §4（見つける仕組み）・§7 の段 2・§8 の 2。

ユーザー判断（2026-12-09）で、VM は使わずこの PC だけで確かめた。結果は「この PC では mDNS の広告と探索が動き、OS の応答器とも共存できた」まで。別の PC・防火壁・マルチキャストを通さない網は**確かめていない**ので、§8 の 2 の決定はしない。

## 環境

- OS: Windows 11 Pro（NT 10.0.26300）。PC 名は `<PC>` と書く。
- 網の口（`Get-NetConnectionProfile`。名前は伏せる）:

| 口                         | 網の種類   | 備考                                             |
| -------------------------- | ---------- | ------------------------------------------------ |
| Wi-Fi                      | Private    | `<SSID>`。IPv4 は `192.168.10.x`、インターネット |
| イーサネット 2             | **Public** | 「識別されていないネットワーク」。`192.168.11.x` |
| vEthernet (Default Switch) | （無し）   | Hyper-V の仮想スイッチ。`<仮想スイッチの IPv4>`  |
| ほか                       | （無し）   | VPN 系・Bluetooth・リンクローカルだけの口が複数  |

- 防火壁の 3 つの網の種類は有効。受信の許可の規則に、OS が持つ「mDNS (UDP 受信)」（Private・Domain・Public の 3 つ）と、Edge の mDNS の規則がある。OS の規則は Program `%SystemRoot%\system32\svchost.exe`・Service `dnscache`（DNS Client）だけが対象で、SCADA の実行ファイルの UDP 5353 には効かない（2026-12-09 の D3 で読み取りだけで確かめて追記）。
- 道具: `crates/scada-server/examples/mdns_probe.rs`（`mdns-sd` 0.22.1、Apache-2.0 OR MIT、dev-dependency だけ。本体には入れていない）。

## 手順と結果

### 1. UDP 5353 を誰が使っているか

`Get-NetUDPEndpoint -LocalPort 5353` と `netstat -ano -p UDP`（`Get-NetUDPEndpoint` は同じ時刻でも一部しか出ないことがあるので `netstat` を併用）。

- 所有者は複数で、全員が同じ `0.0.0.0:5353` を共有して開いている（SO_REUSEADDR 相当）: Edge（msedge）・ChatGPT のアプリ・TeamViewer のサービス（`127.0.0.1` と IPv6 リンクローカル）・**DNS Client サービス（Dnscache、svchost）**。
- Dnscache の 5353 は常時ではなく、名前を引いたときだけ現れる時間があった（OS の応答器・問い手は必要なときに開く）。

### 2. 広告と探索、同時に 5353 を開けるか

- `mdns_probe advertise`（`_scada-server._tcp.local.`、ポート 8740、TXT は `serviceId`・`name`・`version`）を背景で起動し、別プロセスの `mdns_probe browse --seconds 8` を実行した。
- 広告のプロセスも探索のプロセスも **エラーなく 5353 を開けた**（上の所有者に加えて 2 つ）。
- browse は候補を出した: `name=scada-server-probe._scada-server._tcp.local. port=8740`、TXT は 3 つとも正しく届いた。アドレスは数秒かけて増えていった（最初は Wi-Fi の IPv4 1 つ、最終的に下の 5 つの口）。

### 3. OS の側から見えるか

- `Resolve-DnsName scada-probe.local -Type A` は引けた（`<Wi-Fi の IPv4>`、Wi-Fi の IPv4。OS は 1 つだけ返した）。`-Type AAAA` も引け、リンクローカルの IPv6 が 3 つ返った。`ping -4 scada-probe.local` は `<仮想スイッチの IPv4>`（仮想スイッチ側）に当たった。**OS が使う答えは口によって違う**ので、サービスの TXT と SRV のアドレスのうち、端末が到達できるものを選ぶ必要がある。
- `Resolve-DnsName _scada-server._tcp.local -Type PTR` は「存在しない」で、**OS のコマンドからはサービスの探索（DNS-SD の PTR）はできない**。ホスト名の A/AAAA だけ。
- 逆向き: `mdns_probe resolve <PC>.local.` で OS 側の PC 名を問うと、数秒で A が返った（Wi-Fi・Ethernet 2・仮想スイッチ・リンクローカルのアドレス）。答えたのが Dnscache か別のアプリかは**切り分けていない**。

### 4. どの口で広告されたか

daemon の `Announce` の記録（`DaemonEvent`）:

- 広告したのは **Wi-Fi、イーサネット 2（Public）、vEthernet (Default Switch)、Loopback、Wi-Fi 4（リンクローカルだけ）**。VPN 系・Bluetooth・ほかのリンクローカルの口には出なかった。
- IPv4 と IPv6（リンクローカル、`fe80::` を口ごとに）の両方が載った。127.0.0.1 と `::1` も載った。
- したがって、**既定のままだと Public の網の口にも、Hyper-V の仮想の口・Loopback にも広告が漏れる**。D1 では口を選ぶ必要がある（下）。

### 5. 網の種類の見分け（D1 の実装の候補）

網の種類や防火壁は**変えていない**（読み取りだけ）。

| 方法                                                             | 依存                                          | 権限               | 遅さ・注意                                                                                               |
| ---------------------------------------------------------------- | --------------------------------------------- | ------------------ | -------------------------------------------------------------------------------------------------------- |
| Network List Manager の COM（`INetworkListManager`）             | `windows` crate（COM の特徴量）か手書きの FFI | 一般の利用者でよい | 速い（ミリ秒）。口（GUID）と網の種類を直接得る。COM の初期化と、口の GUID と IP アドレスの結びつけが要る |
| `windows-sys` の IP Helper（`GetAdaptersAddresses`）と組み合わせ | 既にある `windows-sys` の特徴量を足す         | 一般の利用者でよい | 口と IP は得られるが、**網の種類は IP Helper では得られない**ので単独では足りない                        |
| `Get-NetConnectionProfile` を子プロセスで呼ぶ                    | 依存なし                                      | 一般の利用者でよい | この PC で 0.3 秒（PowerShell の起動込みで約 0.9 秒）。出力が言語・版に左右され、起動のたびの負荷がある  |

推奨は **Network List Manager の COM（`windows` crate の `Win32_NetworkManagement_NetworkListManager`）**。口の `InterfaceAlias`・IP と結びつけて、Private・Domain の口だけを `mdns-sd` の `enable_interface`（種類で指す）に渡す。COM が使えなかった・網の種類が不明のときは、広告しない側に倒す（設計 §4.2 の「パブリックでは広告も受付もしない」と同じ向き）。`Get-NetConnectionProfile` は遅く変わりやすいので、道具や診断の補助に限る。

### 6. 防火壁

- 規則は足していない。同じ PC の 2 プロセスの間で、広告も探索も見つかった（上の 2・3）。
- 同じ PC の通信は防火壁の受信の規則に当たらないことが多いので、**別の PC からの受信に何が要るかはこの結果から言えない（確かめていない）**。
- 参考: この PC には OS の「mDNS (UDP 受信)」の規則が全部の網の種類で有効にあるが、対象は DNS Client サービス（svchost・`dnscache`）だけで、SCADA の実行ファイルには効かない（2026-12-09 の D3 で訂正）。ここで広告も探索も見つかったのは、この規則のためではなく、同じ PC の 2 プロセスの通信が防火壁を通らなかったため。別の PC からの mDNS には、実行ファイルの UDP 5353 の規則が要ると見込む（設計 §4.5。別の PC では未確認）。

### 7. 後片付け

- 起動したプロセスはすべて終了した（`Get-Process mdns_probe` が空。`--seconds` で自分で止まる）。網の種類・防火壁・システムの設定は変えていない。

## 分かったこと

- この PC では、mDNS は広告も探索も動き、OS の応答器・ほかのアプリと 5353 を共有してエラーなく共存できた。TXT（`serviceId` など）も届く。
- 5353 は OS・ブラウザ・ほかのアプリも共有して開くので、「5353 を 1 つのアプリが占有する」前提は置けない。
- `mdns-sd` は既定で多くの口に広告し、Public の網・仮想スイッチ・Loopback にも出る。口の選別は D1 の必須の作業。
- 広告されるアドレスは口ごと・IPv4／IPv6 ごとに複数ある。端末は 1 つ決め打ちせず、到達できるものを試す。
- OS のコマンドは、広告されたホスト名の A/AAAA は引けるが、サービスの探索（PTR）は出せない。ブラウザの `scada-server.local`（設計 §6）は A/AAAA が引ければ足りる。

## 確かめていないこと

- **別の PC・VM** からの見え方（受信側の防火壁・マルチキャストを通すスイッチ・無線の AP の隔離）。
- **マルチキャストを通さない網**での振る舞い。
- 防火壁の規則を足したとき・足さないときの別の PC からの受信。
- Windows の OS の応答器が、サービスの広告（PTR・SRV）を出すアプリと衝突したときの振る舞い（この PC では OS はホスト名の応答だけだった）。
- 長時間の広告の安定、口の抜き差し（Wi-Fi の切り替え）の追従。
- 答えたのが Dnscache か別のアプリかの切り分け。

## D1 への申し送り

1. 口を選ぶ: Private・Domain の網の口だけを広告・探索の対象にする（`enable_interface`／`disable_interface`）。仮想スイッチ・Loopback・VPN・リンクローカルだけの口は外す。網の種類は Network List Manager で得る（上の 5）。
2. 種類が分からない・Public だけのときは広告しない。画面でそう知らせる（設計 §4.2）。
3. 口が変わる（Wi-Fi の切り替え）ときの再広告を試験に入れる。
4. 端末は見つけた答えを信用せず、§5 の承認で決める。TXT の `serviceId` は候補の絞り込みにだけ使う。
5. 別の PC・防火壁の確かめは D1 の後に実機（または VM）で行い、そのうえで §8 の 2（mDNS を主にするか、broadcast も足すか）を決める。
