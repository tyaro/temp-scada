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

上記は 1 台で合格した。[実機受入](../design/runtime/alarm-server-connection.md#8-受入)のうち、配備済みサービス、運用画面、通信断・再起動後の復旧、別 PC の確認は別途行う。
