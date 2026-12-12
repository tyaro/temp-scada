# 共通認証と警報 ACK の結合試験

## I8g（2026-12-12）

PowerShell 7、Rust、取得済みの Cargo 依存と、作業ツリーがクリーンな隣接リポジトリ banto-industrial（e1db60985d4ba0e6b51294d8186dc5e43ba28425）を使う。

```powershell
pwsh -NoProfile -File scripts/i8-acceptance/run.ps1
```

別の場所なら同じドライブのチェックアウトを `-Industrial` で指定する。`-BuildOnly` はコンパイルまで。上流の非公開テスト用 Plant と同じモジュールに試験を組み込み、`target/i8-acceptance` でオフラインビルドする。上流のソースは変更しない。合格時は `i8_scada_acceptance` が 1 件成功する。

模擬 PLC、Hub、警報サーバー、Banto v13 の発行元、SCADA、登録端末をループバックで接続する。発行元の HTTPS は試験用ルーターで提供し、参加資格情報は test-support でメモリに渡す。DB は一時領域に置き、OS の資格情報ストアや稼働サービスを使わない。

- 機器操作権限と発行元の sub を照合し、ACK 権限のない利用者を拒否する。
- 発報・復帰・確認を 2 回行い、個人と未ログイン閲覧者の表示名、登録端末名、個人 ID の有無を照合する。配信にない source と hub_id は履歴で確認する。
- 追いつきの順序、キー失効の警告、読み取り専用キーでの拒否、端末失効後のセッション拒否を検査する。

上記は 1 台で合格した。[実機受入](../design/runtime/alarm-server-connection.md#8-受入)のうち、配備済みサービス、運用画面、通信断・再起動後の復旧は別途行う。

## I8h（別プロセスの端末）

2026-12-12 に f2b27f8d で同一 PC の予行と Windows 2 台の Wi-Fi 試験に合格。サーバー側の一時 DB と模擬 PLC を使い、端末側は通常権限で実行した。証明書指紋を指定した HTTPS と WSS で、端末登録、運用ログイン、発報・復帰、個人 ACK、配信と履歴の端末名・sub を確認した。未ログイン閲覧者の ACK はサーバー PC 内の端末で確認した。

初回は TCP 接続に失敗した。サーバー側のプライベート Wi-Fi で、試験プロセス・宛先 IP・TCP 18735・端末 IP に範囲を限定した一時受信規則を追加すると接続できた。終了後に規則、待受、転送ファイル、端末側の一時コピーとログの削除を確認した。

### 再試験手順

1. サーバー PC で `pwsh -NoProfile -File scripts/i8-acceptance/run.ps1 -BuildPeer` を実行する。`target/i8-acceptance/target/debug/i8-peer.exe` の SHA256 を記録し、端末 PC に一時コピーして照合する。
2. 両 PC の試験用 IPv4 を確認する。受信は端末 PC からの TCP 18735 に限定し、試験用ネットワークで実行する。サーバー PC で `pwsh -NoProfile -File scripts/i8-acceptance/run.ps1 -ListenIP <サーバーIP> -PeerIP <端末IP>` を実行する。同じ PC での予行は両方に 127.0.0.1 を使う。
3. `READY compare-<番号>` が出たら 7 分以内に端末 PC で `.\i8-peer.exe <サーバーIP> <PIN行の証明書指紋>` を実行する。端末は登録鍵を保存しない。
4. 信頼できる経路で端末側の PAIR 行の 6 桁を受け取り、2 分以内にサーバー PC のリポジトリ直下で `Set-Content -Encoding ascii target/i8-acceptance/compare-<番号> '6桁'` を実行する。先頭の 0 も含める。サーバーは接続元、試験端末名、端末側の確認状態、番号の一致を検査して承認する。
5. 端末で PASS、サーバーで `i8_lan_acceptance` の成功を確認する。追加の発報・復帰に対する個人 ACK の端末名と sub を両側で検証する。端末の一時コピーや転送ファイル、試験で追加した受信規則があれば削除する。
