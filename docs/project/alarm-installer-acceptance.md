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

## 受入結果（2026-12-15 記録）

隔離 Hyper-V ゲスト `temp-scada-B` の管理者 Windows PowerShell 5.1 で確認した。SCADA は `d4a418d6` 系のデバッグビルド、警報サーバーは旧版 `e1db6098` と候補 `a955fe21` を使用した。

| フェーズ | キット           | 結果                                                                                                                                                                                                             |
| -------- | ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Fresh    | v5（`dc87b507`） | 新規導入、手動起動、HTTP 応答とサービス PID の一致を確認。アンインストールでサービスと実行ファイルが削除され、DB の保持と設定・TLS 証明書の SHA-256 一致を確認。                                                 |
| Cycle    | v5（`dc87b507`） | 旧版を導入。意図的な更新失敗後、警報サービスが再起動し、旧実行ファイル・設定・TLS 証明書の SHA-256 が一致した。その後の正常更新で候補版に切り替わり、サービスが再開し、DB の存在と設定・TLS 証明書の一致を確認。 |

v5 では日本語 Windows PowerShell が警報サーバー出力の改行を失う問題を修正した。標準出力と標準エラーを UTF-8 で読み、Windows PowerShell 5.1 のローカル検査 22 件と候補版 CLI の事前検査を通過した。

v5 の候補セットアップの SHA-256 は `C58F3FB69ED08F40B4AB060742AD29E05D4979CEAA0751057D519C6ABE27CACB`。通常版の切り戻しは migration なしのケース。実 Hub との接続は未確認。

## DB 移行後の切り戻し試験

`e1db6098` と `a955fe21` の通常版にはこの試験で適用されるスキーマ差分がなかったため、候補側は `a955fe21` の `update-test-fixture` ビルドを使う。この feature は試験専用の migration 9000001 とテーブルを加える。セットアップの期待バージョンだけを故意に変え、実際に移行して起動した後の照合を失敗させる。

試験用 exe は industrial リポジトリをカレントディレクトリにして `cargo build --locked -p banto-alarm-server-host --features update-test-fixture` で作る。ルートの `.cargo/config.toml` の `+crt-static` を適用し、PE の import に `VCRUNTIME140.dll` と `api-ms-win-crt-*` が無いことを確認する。初回の移行キットは SCADA 側から `--manifest-path` を指定してビルドしていたため、この設定が適用されずに組み込まれ、ゲストで `0xC0000135` により更新前の TLS 検査で停止した。

クリーンな隔離 VM で旧版と試験用セットアップを含むキットを展開し、管理者 PowerShell で `guest.ps1 -Phase Migration -ExpectedComputerName $env:COMPUTERNAME` を実行する。旧版を一度停止して試験データを入れ、起動を確認してから更新する。切り戻し後に旧実行ファイルの SHA-256、サービス PID、更新前のバックアップ、移行後の `pre-restore-*` の控え、復元済み DB のマーカー・履歴 ID・migration 番号・整合性を照合する。無効な版を指定する故障試験用セットアップは隔離試験でのみ使用する。

初回キットで更新前に止まったゲストでは、修正版キットの `-Phase MigrationResume` で既存の試験データを使う。旧版の SHA-256、ループバック専用の試験設定、元のマーカーとスキーマを照合し、既存のバックアップや未完了の更新がある場合は停止する。

移行試験キット v2（`4f1527a8`）は `temp-scada-B` で合格した。旧版 DB にはマーカーがあり migration 9000001 が無かった。更新前のバックアップに旧スキーマが残り、`pre-restore-*` の控えに migration 9000001 とそのテーブルが残った。復元後は旧スキーマとマーカー、履歴 ID の更新、SQLite の整合性、旧 exe の SHA-256、サービスの再起動、設定と TLS 証明書の保持を照合した。この結果は `a955fe21` の試験用 feature によるもので、通常配布のバイナリは migration 9000001 を含まない。

## 実 Hub との接続試験

移行試験のチェックポイントを保存し、別のクリーン状態で Hub と同梱版を新規導入する。Hub は industrial `5ad770ea` の一体インストーラー、SCADA と警報サーバーは同梱版 v5（`dc87b507`、警報サーバー `a955fe21`）を使用する。`scripts/alarm-installer-hub-guest.ps1` は両セットアップを照合して導入し、試験管理者を対話入力で作成して Hub のループバック TLS を起動する。

準備後に、ゲスト内で演算タグ `calc.I8.Trip` を作成して REST・WebSocket に公開する。専用キーと Hub 証明書の pin を同梱した警報サーバーに設定し、TLS と認証、タグ購読、SCADA の発報・復帰表示と履歴まで照合する。試験の資格は VM 内で発行し、操作記録に含めない。

ロックダウン後の新規 SCADA プロファイルでは接続操作が `needsPairing` で止まり、Editor には発行済みキーの登録欄がない。試験ではそのゲストの Hub 管理者が SCADA 専用キーを発行し、SCADA を閉じて同じ Windows ユーザーから `alarm-installer-hub-pair-guest.ps1` を実行する。補助ツール `pair_isolated_hub.exe` は `scada_host::local_bootstrap` と既存 SDK の `adopt_manual_key` で接続を検証して資格情報ストアに保存し、カタログに `calc.I8.Trip` が現れることを照合する。キーは標準入力から渡す。SCADA 再起動後は上部の接続表示を確認する。
