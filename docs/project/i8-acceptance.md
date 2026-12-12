# 共通認証と警報 ACK の結合試験

## I8g（2026-12-12）

PowerShell 7、Rust、取得済みの Cargo 依存と、作業ツリーがクリーンな隣接リポジトリ banto-industrial（e1db60985d4ba0e6b51294d8186dc5e43ba28425）を使う。

```powershell
pwsh -NoProfile -File scripts/i8-acceptance/run.ps1
```

別の場所なら同じドライブのチェックアウトを `-Industrial` で指定する。`-BuildOnly` はコンパイルまで。上流の非公開テスト用 Plant と同じモジュールに試験を組み込み、`target/i8-acceptance` でオフラインビルドする。上流のソースは変更しない。合格時は `i8_scada_acceptance`、`i8_recovery_acceptance`、`i8_definition_acceptance` が各 1 件成功する。Windows では実行中の試験用 exe を再ビルドできないため、同じチェックアウトの試験は 1 つずつ起動する。同時に起動すると後から来た処理が `run.lock` の取得時に中止する。

模擬 PLC、Hub、警報サーバー、Banto v13 の発行元、SCADA、登録端末をループバックで接続する。発行元の HTTPS は試験用ルーターで提供し、参加資格情報は test-support でメモリに渡す。DB は一時領域に置き、OS の資格情報ストアや稼働サービスを使わない。

- 機器操作権限と発行元の sub を照合し、ACK 権限のない利用者を拒否する。
- 発報・復帰・確認を 2 回行い、個人と未ログイン閲覧者の表示名、登録端末名、個人 ID の有無を照合する。配信にない source と hub_id は履歴で確認する。
- 追いつきの順序、キー失効の警告、読み取り専用キーでの拒否、端末失効後のセッション拒否を検査する。

上記は 1 台で合格した。[実機受入](../design/runtime/alarm-server-connection.md#8-受入)のうち、配備済みサービスとデスクトップ運用画面を組み合わせた確認は別途行う。

## I8h（別プロセスの端末）

2026-12-12 に f2b27f8d で同一 PC の予行と Windows 2 台の Wi-Fi 試験に合格。サーバー側の一時 DB と模擬 PLC を使い、端末側は通常権限で実行した。証明書指紋を指定した HTTPS と WSS で、端末登録、運用ログイン、発報・復帰、個人 ACK、配信と履歴の端末名・sub を確認した。未ログイン閲覧者の ACK はサーバー PC 内の端末で確認した。

初回は TCP 接続に失敗した。サーバー側のプライベート Wi-Fi で、試験プロセス・宛先 IP・TCP 18735・端末 IP に範囲を限定した一時受信規則を追加すると接続できた。終了後に規則、待受、転送ファイル、端末側の一時コピーとログの削除を確認した。

### 再試験手順

1. サーバー PC で `pwsh -NoProfile -File scripts/i8-acceptance/run.ps1 -BuildPeer` を実行する。`target/i8-acceptance/target/debug/i8-peer.exe` の SHA256 を記録し、端末 PC に一時コピーして照合する。
2. 両 PC の試験用 IPv4 を確認する。受信は端末 PC からの TCP 18735 に限定し、試験用ネットワークで実行する。サーバー PC で `pwsh -NoProfile -File scripts/i8-acceptance/run.ps1 -ListenIP <サーバーIP> -PeerIP <端末IP>` を実行する。同じ PC での予行は両方に 127.0.0.1 を使う。
3. `READY compare-<番号>` が出たら 7 分以内に端末 PC で `.\i8-peer.exe <サーバーIP> <PIN行の証明書指紋>` を実行する。端末は登録鍵を保存しない。
4. 信頼できる経路で端末側の PAIR 行の 6 桁を受け取り、2 分以内にサーバー PC のリポジトリ直下で `Set-Content -Encoding ascii target/i8-acceptance/compare-<番号> '6桁'` を実行する。先頭の 0 も含める。サーバーは接続元、試験端末名、端末側の確認状態、番号の一致を検査して承認する。
5. 端末で PASS、サーバーで `i8_lan_acceptance` の成功を確認する。追加の発報・復帰に対する個人 ACK の端末名と sub を両側で検証する。端末の一時コピーや転送ファイル、試験で追加した受信規則があれば削除する。

## I8i・I8j（2026-12-12、通信断と再接続）

### 一覧の操作

`pnpm exec playwright test e2e/alarm-server-feed.spec.ts e2e/alarm-list.spec.ts e2e/alarm-banner.spec.ts e2e/alarm-badge.spec.ts` で確認する。ブラウザで製品の一覧と警報フィードを使い、ホストの通知と応答は模擬する。

- 警報サーバーとの切断、端末の切断、写しの取り直しを区別して表示する。古い行を残す間は ACK と選択を無効にし、同じ回が戻っても以前の選択を復元しない。
- 最新の写しを受け取っても自動送信しない。押し直したときだけ表示中の回を送る。PLC の品質低下だけで最新の写しへの ACK を止めない。

### 隔離した通信経路

標準の `run.ps1` で `recovery.rs` を実行する。1 台のループバックで次を順に確認した。

1. 登録端末の HTTPS 待受を止め、切断中に模擬 PLC で発報・復帰させる。同じ証明書とアドレスで再開し、端末が再購読すると最新状態と履歴が戻る。旧運用セッションと旧 ACK 資格は失効し、再ログイン後の手動 ACK が成功する。
2. 次の未確認警報を残して試験用警報サーバーを終了する。SCADA が切断を検出し、同じ DB とアドレスで再起動すると、同じ接続設定のまま新しい写しに未確認の回が戻る。警報サーバーの旧ログインは 401 になる。SCADA の個人 ACK 資格は端末の接続に属し、警報サーバーの再起動だけでは閲覧者に切り替わらない。
3. Hub の収集を続けたまま警報サーバーと Hub の間の試験用 TCP 中継を止める。評価不能の間にビットを落としても発報状態を保ち、再接続後の復帰が配信・履歴の両方で `changedWhileUnavailable` になる。自動 ACK がないことを確認し、個人ログアウト後に登録済み閲覧者で手動 ACK する。

この試験では試験端末が明示的に再購読する。実機のデスクトップ画面による自動再接続や、サービスの停止・起動操作は対象外。

## P6b-6 共有端末の WebView2 受入（I8k）

Windows の WebView2、PowerShell 7、Node.js と本リポジトリの依存、I8g と同じ上流チェックアウトを使う。リポジトリのルートから次を順に実行する。発報時に試験端末のブザーが鳴ることがある。

```powershell
pnpm build
node scripts/i8-acceptance/desktop.mjs
```

- `desktop.mjs` が Tauri の release テストバイナリをビルドし、試験ごとに `target` 配下に空の保存先を作る。テスト側の `LOCALAPPDATA`、`APPDATA`、WebView2 のユーザーデータを分離する。通常版の起動引数と資格情報ストアは変更しない。
- `desktop.rs` は I8g の模擬 PLC・Hub・警報サーバー・発行元・scada-server を同一 PC 内で起動する。端末は試験専用の登録名でペアリングし、照合番号と接続元を照合する。登録鍵は試験プロセスのメモリにだけ保持する。試験用の待受はループバックに限定する。
- `desktop_acceptance.rs` はホストの起動時に試験用の鍵ストアを渡す。製品の Runtime 画面で `examples/process.project.json` を開き、Playwright が実 WebView2 の一覧、確認者のログイン、ACK、履歴を操作する。履歴の確認者・申告端末と、配信の発行元 sub を照合する。
- scada-server の試験用待受を閉じ、切断の表示を確認してから別の回を発報させる。元のアドレスで再開し、端末が自動で再接続して新しい未確認の回を表示することを確認する。通常の Windows サービスの停止や実ネットワークの遮断は行わない。

## P6b-6 定義の適用と競合（I8l、2026-12-13）

標準の `run.ps1` で `definitions.rs` を実行する。内蔵クライアントから試験用警報サーバーへ接続し、次を一時 DB で確認した。Editor の複数窓を使う操作は別途確認する。

- 暫定 Engine を使っている間は定義を適用できない。管理者でも `alarm.define` がない場合は拒否される。
- 権限がある 2 人が同じ版を基に編集する。1 人目が警報名を変更した後、古い ETag で 2 人目が送る変更は HTTP 412 になる。現行版を再適用しても変更はない。
- 別の Project による通常の適用は `other_project` で拒否される。引き継ぎ元と ETag を指定して引き継いだ後、再読込した Project ID、hash、定義が一致する。
