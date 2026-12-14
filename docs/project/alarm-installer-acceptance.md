# Windows 警報サーバー同梱版の受入

[Issue #534](https://github.com/tyaro/temp-scada/issues/534) の Windows x64 同梱版は、SCADA と警報サーバーを 1 つの NSIS セットアップで導入する。警報サーバーを `%ProgramFiles%\BantoAlarmServer` に配置し、設定例・DB・TLS は `%ProgramData%\BantoAlarmServer` に置く。新規登録時のサービスは手動起動・停止状態とする。運用管理者が設定例を基に接続情報を記入し、`prepare-place` と必要な初期認証設定を済ませ、TLS 指紋を確認してから起動する。

## ビルド

`scripts/build-alarm-installer.ps1 -AlarmRelease <配布物のディレクトリ>` で、上流の Windows x64 実行ファイル・設定例を `SHA256SUMS.txt` と照合して同梱する。`-ReuseDebugBuild` は埋め込み UI を含む既存デバッグビルドから隔離受入用に生成する場合に使う。旧版の試験用実行ファイルは industrial `e1db6098`、候補は `a955fe21`、SCADA は `d4a418d6` 系。警報実行ファイルの表示バージョンはいずれも `0.3.0-alpha.7` のため、受入では SHA-256 で区別する。

## 隔離 VM

- SCADA と警報サーバーを未導入の Windows x64 チェックポイントを用意する。試験キットをコピーし、ゲスト内の管理者 PowerShell で `guest.ps1 -Phase Fresh` と `guest.ps1 -Phase Cycle` をそれぞれ実行する。引数にはゲスト Windows のコンピューター名を渡す。両フェーズの間にクリーンなチェックポイントへ戻す。
- Fresh は候補で新規導入し、手動・停止状態での登録、設定例、設定後の HTTP と SCM の PID、アンインストール後の DB・設定・TLS の保持を確認する。
- Cycle は旧版でサービスを起動し、更新後のバージョン照合に失敗する試験専用パッケージで旧実行ファイルとサービスが復帰することを確認する。その後に候補へ更新し、候補の SHA-256、サービスの再開、設定・TLS の一致、DB の存在を照合する。サイレントの更新は `/S /UPDATE` で行う。
- 試験用警報サーバーはループバックの管理ポート 9000 で確認し、Hub 接続先はゲスト自身の未使用ポートとする。DB 復元と退避の分岐は別の DB 状態を要するため、このキットの実行結果と判断ロジックのテスト結果を区別して記録する。

`scripts/test-alarm-installer.ps1` では CLI 出力と切り戻し判断を Windows サービスの操作なしで確認する。
