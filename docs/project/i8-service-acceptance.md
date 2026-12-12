# P6b-6 配備済みサービスでの受入手順（I8y）

**試験 VM で個人 ACK と履歴照合まで合格。全項目の通し受入は継続中。** [隔離試験の結果](i8-acceptance.md#p6b-6-の受入項目との対応)と分けて記録する。対象は Hub の仮想接続または模擬 PLC だけを使う専用の試験環境。稼働設備に接続されたサービスでは行わない。

## I8ad 試験 VM の選定

MSI-A13 上の Hyper-V ゲスト `temp-scada-B` を使う。ホストの既定 DB と TLS はそのまま保つ。[ホストの既存領域を退避する手順](i8-hub-preflight.md)は保留。旧試験のチェックポイント名だけではゲストの現在の状態を判断しない。

1. VM 停止中の保全用チェックポイントを確認し、現在の状態から起動する。旧チェックポイントを復元しない。
2. ゲストの SCADA 実行予定ユーザーで、配備前検査を行う。ホストから `preflight.ps1` を転送する場合は SHA-256 を照合し、ゲスト内の Windows PowerShell 5.1 または PowerShell 7 で次を実行する。

   ```powershell
   .\preflight.ps1 -RequireEmptyGuest
   ```

3. Hub・警報サーバー・SCADA の既定ルートが存在せず、両サービスが未登録で TCP 8722・8723・8725・8726・8731・8740 に待受がないことを確認する。既存データ、アクセス拒否、不明な項目があれば配備を止める。既存領域の削除やチェックポイント復元は別途判断する。
4. 検査はゲストの構成確認まで。上書き設定、配置先、配備版、必要な権限と復旧範囲を確認し、サービス登録と鍵作成は承認後に進める。

## I8ae ゲストの配備前確認

2026-12-13 に `temp-scada-B` の実行予定ユーザーで PowerShell Direct から検査した。初回は Hub と警報サーバーの既定領域がなく、旧 SCADA プロファイルを検出して停止した。

- 保全用チェックポイント `before-I8-20261213` が停止時の状態であることと、SCADA のプロセス・待受がないことを確認した。承認後、ゲストの `%LOCALAPPDATA%\temp-scada` を同じ親の `temp-scada-before-I8-20261213` に名前変更した。
- 退避先で `scada-auth.sqlite3`、`operations.db`、`server\service.json` の存在を確認した。ファイルの内容は未確認。再検査では 3 つの既定領域がなく、両サービスは未登録、対象 6 ポートに待受がなく合格した。
- 復元時はゲストの SCADA を終了し、試験用プロファイルがあれば別に保全する。元の名前が空いていることを確認してから退避先を元の名前に戻す。試験用 DB と旧 DB を混在させない。チェックポイントへの復元は他の変更も巻き戻すため、実施前に範囲を確認する。

この結果は検査時点の既定領域に限る。配備前には上書き設定と配置先も確認する。サービス登録、鍵の作成、認証 DB の移行は行っていない。

## I8af Release 版の作成と VM への転送

対象は MSI-A13 から `temp-scada-B` への試験用配備。サービスの登録・起動、資格や設定の配備を含めない。既存の開発用ビルド、各 PC の DB、設定、試験用秘密はパッケージに入れない。

### ホストのビルドと照合

リポジトリ直下の PowerShell 7 で、取得済みの依存関係と隣接する industrial `e1db6098` を使う。両方のソースが変更されていないことを確認する。各コマンドで失敗したら止める。industrial のディレクトリで Cargo を実行し、同リポジトリの MSVC 設定を適用する。SCADA は通常のデスクトップ版を作る。

```powershell
$releaseTarget = Join-Path (Get-Location) 'target/i8-deploy'
Push-Location ../banto-industrial
try {
    pnpm --filter banto-hub build
    if ($LASTEXITCODE) { throw 'Hub UI build failed' }
    cargo build --offline --locked --release --target-dir $releaseTarget -j 6 -p banto-hub-host --bin banto-hub --bin banto-hub-elev --features banto-hub-host/embed-ui -p banto-alarm-server-host --bin banto-alarm-server
    if ($LASTEXITCODE) { throw 'Industrial build failed' }
} finally { Pop-Location }

pnpm build
if ($LASTEXITCODE) { throw 'SCADA UI build failed' }
Push-Location apps/banto-scada/src-tauri
try {
    cargo build --offline --release --locked --features tauri/custom-protocol -j 3
    if ($LASTEXITCODE) { throw 'SCADA build failed' }
} finally { Pop-Location }

./scripts/i8-acceptance/stage-vm.test.ps1
./scripts/i8-acceptance/package.ps1
```

`package.ps1` はビルドしないため、直前に成功した上記の出力を使う。`target/Banto-I8-<SCADA の短縮コミット>-e1db6098` に exe 4 本、ライセンス 3 件、`revisions.txt`、`SHA256SUMS.txt` を作る。同名フォルダーは上書きしない。配布元で表示された照合表自体の SHA-256 を別に記録する。

### 転送

`stage-vm.ps1` に `-Bundle`（フォルダー名のみ）と `-ManifestHash`（記録した照合表の SHA-256）を渡す。`-VerifyOnly` を加えるとローカルの検査だけで終了する。転送は承認を受けてから管理者の Windows PowerShell で行う。PowerShell Direct の資格情報は Windows の入力画面で渡す。

- VM 名、保全用チェックポイント、ゲストの既定領域・サービス・待受を再確認する。プロセス、ユーザー、マシンに Hub の保存先、待受、TLS を変える環境変数があれば中止する。
- ゲストの Program Files 配下に同名の試験フォルダーを新規作成する。所有者と書込み権限を確認する。既存のフォルダーは使わない。
- 転送後はゲスト側でもファイル数、アクセス権、全 9 件の SHA-256 を確認する。失敗した場合は部分的な転送物を使用しない。自動で上書きや削除を行わない。

### 2026-12-13 の転送結果

`temp-scada-B` の `C:\Program Files\Banto-I8-4f0ce6dd-e1db6098` に転送した。SCADA 0.37.0 は `4f0ce6dd`、industrial 0.3.0-alpha.7 は `e1db6098` からビルドした。ゲストの事前確認、対象環境変数が未設定であること、配置先とファイルの所有者・書込み権限の検査、全 9 件の SHA-256 照合に合格した。

照合表 `SHA256SUMS.txt` の SHA-256 は `2c06fa1500fc8d2bdf32a99c616bf47a2f58ed17ff3f6ab27e07d5fdaa8346ce`。サービス登録前に同じ表で再照合する。今回はゲストでの exe 起動、サービス登録、鍵作成、管理者の作成は行っていない。

## I8ag ゲストの Hub サービス登録

転送済みの版だけが対象。登録の承認後に I8af の引数に `-RegisterHub` を追加して `stage-vm.ps1` を実行する。転送を行わず、既定領域、ポート、環境変数、配置先の ACL、全ファイルの SHA-256 を再確認する。既存の Hub サービス・操作者グループ・既定ルートがあれば新規登録を中止する。途中失敗時は実際の登録状況を確認してから判断し、登録処理を繰り返さない。

2026-12-13 に `temp-scada-B` で `banto-hub-elev.exe service-install` が終了コード 0。登録直後に次を確認した。

- 照合済みの `banto-hub.exe run-service`、手動開始、停止中、LocalSystem。
- `BantoHub Operators` の唯一のメンバーは実行ユーザー。サービスの許可は設定照会、状態照会、開始、停止（`0x35`）。
- 既定プロファイルの所有者は Administrators。保護された DACL で実行ユーザーに変更権限あり。DB、TLS、発行元の領域は登録時点では未作成。

## I8ah ゲストの Hub 初期設定と警報サービス登録

初期設定と鍵作成が承認されたら、I8af の引数に `-InitializeHub` だけを追加する。`-RegisterHub`、`-VerifyOnly` との併用はできない。登録済みで停止中の Hub、未作成の DB・TLS・発行元、未登録の警報サービス、空の試験環境を要求する。既存の構成を更新する用途には使わない。

1. 1 回目の資格情報はゲストの Windows ユーザー。全ファイルを再照合し、2 回目の画面で新規の Hub 管理者 `i8admin` のパスワードを入力する。ゲストの `create-admin` には標準入力で渡す。パスワードをコマンド引数や試験結果に残さない。
2. Hub の停止中に `prepare-hub-tls` と `prepare-identity` を実行し、公開情報から TLS と発行元の指紋を別々に計算する。鍵の更新・置換は行わない。
3. 警報サービスは `install` で登録して手動開始、停止中、LocalSystem と実行先を確認する。警報サービスの起動・参加、SCADA のアプリ登録やキー配備は別工程。
4. Hub のみを開始する。サービスの PID、ループバックの待受、準備した証明書を使う HTTPS、ロックダウン、発行元の公開情報と `/api/identity/bootstrap` の一致を確認する。

途中で停止したときは、DB、TLS、発行元、サービスの状態を個別に再確認する。作成済みの DB や鍵を消してやり直さない。

### 2026-12-13 の初期設定結果

`temp-scada-B` の初期管理者 `i8admin`、既定 TLS、共通認証の発行元を新規作成した。Hub は手動開始・稼働中、警報サービスは手動開始・停止中。両方とも LocalSystem で I8af の配置先を使う。管理者のログイン試験、警報サーバーの参加、SCADA の資格配備は未実施。

初回の状態確認は管理 API に必須の `X-Banto-Client: banto` がなく、curl が終了コード 22 を返した。ヘッダーを付けて読み取り専用の `probe-hub.ps1` だけを再実行し、Hub の待受が 127.0.0.1 の 8722・8723 に限られること、既定証明書による HTTPS、ロックダウン、発行元 ID・公開鍵・署名付き鍵一覧の一致を確認した。初期設定は再実行していない。

警報サービス参加前の再検査は、管理者の Windows PowerShell から次を実行する。ゲストの Windows 資格情報を使う。秘密鍵やパスワードを出力しない。

```powershell
Invoke-Command -VMName temp-scada-B -Credential (Get-Credential) -FilePath .\scripts\i8-acceptance\probe-hub.ps1 -ArgumentList 'C:\Program Files\Banto-I8-4f0ce6dd-e1db6098'
```

## I8ai 試験 VM の共通認証と個人 ACK

`temp-scada-B` 専用の初回試験。I8ah までの状態と、VM 内での資格発行・保護保存、警報サービスの開始、模擬発報、ACK の承認が必要。ホスト側のサービスと実設備は使わない。通常版デスクトップの画面操作は別試験。

1. MSI-A13 の PowerShell 7 で `./scripts/i8-acceptance/run.ps1 -BuildGuest` を実行する。試験用の server core はこの作業ツリー、Hub と警報サービスは I8af の Release 版を使う。
2. 管理者の Windows PowerShell で下記を実行する。ゲストの Windows アカウントと既存の Hub 管理者のパスワードを入力する。PowerShell Direct でゲストのファイル、待受、保全用チェックポイント、アクセス権とハッシュを検査する。パスワードはゲスト内の子プロセスの標準入力へ渡す。

```powershell
$hash = (Get-FileHash -LiteralPath .\target\i8-acceptance\target\x86_64-pc-windows-msvc\debug\i8-guest.exe).Hash
.\scripts\i8-acceptance\accept-vm.ps1 -Hash $hash
```

3. `guest.rs` は I8ah の TLS・署名鍵の指紋と発行元を照合する。Hub が用意する仮想接続 `calc` と `mem` の 2 件だけでタグが空であることを確認し、常に真の読取専用演算タグ `calc.I8.Trip` を作成する。収集中の HTTP 202 は未適用。試験グループの作成だけが残っていれば、申請者・操作・設定値を照合して適用する。グループとタグはそれぞれ適用後に再取得する。警報用 Hub キーは `read` のみで、警報サービス専用の保護された設定に置く。参加用の秘密は `join-identity` に標準入力で渡す。
4. 警報サービスの PID とループバック待受を照合後、SCADA の参加資格、専用 Hub 読取キー、警報の `alarm.read`・`alarm.ack` キーをゲストの Windows 資格情報ストアに保存する。試験管理者の個別権限が空であることを確かめ、定義登録時だけ `alarm.define` を付け、版を照合して元に戻す。登録端末からの ACK を発生履歴と突き合わせる。本人の `sub`、`actor_source=scada`、登録端末名、端末失効後の拒否を確認する。
5. 一時 exe はハッシュを照合して削除する。VM 内の試験設定と資格は残す。途中で停止したら試験管理者の権限が元に戻っていること、最後に成功した処理と保存済みの状態を確認し、既存の鍵を再発行・上書きしない。初回手順を部分設定済みの環境に再適用しない。

### 設定済みの状態からの再開

両サービスが起動し、SCADA の参加と 3 本の API キーの保存まで完了していれば、同じ Windows ユーザーで上のコマンドに `-Mode resume` を付ける。保存済みの発行元設定、Hub の接続先と読取キー、警報の接続先とキーを読み直す。アプリの再登録やキーの再発行は行わない。

- 定義は `If-None-Match: *` で新規作成する。試験管理者の権限変更には発行元の `PUT /api/identity/accounts/{id}/permissions` を使う。`kind` は `alarm` とし、変更前と復元前に版を確認する。
- 定義を適用済みで権限の復元を確認し、まだ ACK を送信していない場合は `-Mode verify` で定義登録を省く。このモードでも実際に試験警報を ACK する。成功後に繰り返さない。

## I8aj 試験 VM の結果

2026-12-13 04:10 頃（日本時間）、`temp-scada-B` で industrial `e1db6098` の Hub・警報サービスと SCADA の試験プログラム（`24ccef73`）を使用した。通常版デスクトップは起動していない。

- 初回は補助 exe が 0xC0000135 で終了した。静的リンクで VCRUNTIME140.dll への依存をなくすと起動できた。Hub の初期状態に合わせ、予約接続 2 件だけを許可した。収集中のグループ登録は 202 で、適用前のタグ登録は 422 だった。試験グループ・タグの申請を順に照合して適用し、再取得した。
- 警報の参加と起動、SCADA の参加、各キーの保存を確認した。通常の利用者更新ではアプリ権限の付与が 422 になった。別プロセスの `resume` で保存済みの資格を読み直し、アプリ別権限 API による付与、定義適用、権限の復元がすべて HTTP 200 になった。
- 試験端末 `I8-test` のログイン、発生と同じ回の ACK、履歴の `actor_scada_id` とログインの `sub` の一致、`actor_source=scada`、登録端末名、`actor_account_uid` なしを確認した。失効後のセッション照合は拒否された。
- 補助 exe とホストで暗号化した一時入力資格は削除確認済み。両サービスは手動開始・稼働中。VM に試験プロファイル、専用資格、常に真の演算タグと ACK 済みの警報を残した。復帰試験には切り替えられる模擬入力を別途用意する。

## I8ak 通常版 Runtime の埋め込み画面

I8aj の VM と同じ Windows ユーザーでサインインし、通常版が閉じていることを確認する。`-BuildGuest` で補助プログラムを更新し、ハッシュを再計算して `accept-vm.ps1 -Hash $hash -Mode desktop` を実行する。VM での定義の引き継ぎ、試験タグの切替、対話セッションでの起動を伴う。

1. I8aj の API 試験用 ID は UUID v4 だったため、通常版 Project が要求する UUID v7 に切り替える。新旧の定義は ID 以外を共通にする。警報の読取キーで元の版・定義・ハッシュと ACK 履歴を確認する。
2. `calc.I8.Trip` の演算式を偽にして復帰を確認する。試験管理者に一時的に `alarm.define` を付け、旧 Project ID と取得した ETag を指定して `takeover` を実行する。権限を戻し、適用済みの定義を読み直す。すでに新しい版なら引き継ぎは省略する。
3. `%LOCALAPPDATA%\temp-scada\I8-runtime.project.json` を作成する。既存ファイルがある場合は内容の完全一致が必要。ログイン中の試験ユーザーの通常権限で一時タスクから Release 版に `--runtime` を渡す。試験用の WebView2 デバッグ接続は使わない。
4. 起動後に「アラーム一覧」を開く。約 20 秒後に真、さらに約 20 秒後に偽に切り替える。発報時の帯・小札・一覧・音、ブザー停止、復帰後の未確認状態を確認する。履歴 API の結果と画面での確認は別に記録する。
5. タスクと補助 exe の削除を確認する。通常版は画面確認用に残る。再試験前に警報の状態を確認し、同じ回の ACK を繰り返さない。

### 2026-12-13 の画面確認

`temp-scada-B` の通常版（I8af）で旧警報の復帰、定義の引き継ぎと権限復元（ともに HTTP 200）、04:20:13 の発報と復帰を確認した。ユーザーが帯・小札・一覧・ブザー・消音・復帰後の未確認表示を確認。一時タスク、補助 exe とホストの一時入力資格を削除した。

未登録の組み込み画面で「すべて ACK」を押すと確認者の入力を求められ、入力後に「接続中の登録端末で操作してください」と拒否された。登録のない端末の拒否は設計どおりだが、入力前に案内が必要。今回の警報は復帰・未確認で、個人 ACK は登録済み共有端末で行う。

## I8al 組み込み画面の ACK 案内

I8ak の結果を受けて、共通認証参加中の組み込み画面では ACK 操作の代わりに「ACK は登録済みの共有端末で行ってください。」と表示する。履歴と消音はそのまま使える。サーバーの登録・接続・権限の検証は維持する。I8af で配置した通常版にはこの修正はまだ入っていない。

## I8am 通常版の登録済み共有端末

I8ak で復帰した I8 Trip を使う。再発報やキーの再発行は不要。両方とも SCADA `4f0ce6dd` の通常版を使い、VM の Hub と警報サービスを起動したまま、両方の Editor と Runtime を終了する。

1. MSI-A13 で `run.ps1 -BuildGuest` を実行する。管理者の Windows PowerShell から `shared-vm.ps1` に `-Mode Start`、新規 GUID の N 形式の RunId、試験 exe の SHA-256（Hash）、ゲスト Windows の Credential を渡す。Default Switch の VM アドレスでのみ TCP 18735 を待ち受ける。受信を MSI-A13 の仮想アドレスと対象 exe に絞る。
2. VM の登録補助が接続元、端末名、両端の番号を照合する。MSI-A13 はサービス ID を確認し、VM から PowerShell Direct で取得した証明書指紋を固定する。端末資格は Windows に保存する。登録後に VM の対話ユーザーで通常版を起動し、一時タスクと登録補助を削除する。
3. MSI-A13 の通常版は一般権限でプロセス専用の `LOCALAPPDATA` を `target/i8-peer-<RunId>` の絶対パスに、`APPDATA` と `WEBVIEW2_USER_DATA_FOLDER` をその下の roaming と wv に設定し、同じディレクトリの `I8-runtime.project.json` を `--runtime` で開く。共有接続を確認し、対象 1 件を選択、i8admin でログインして再度 ACK する。両方で「アラーム一覧」内の「現在」の右隣にある「履歴」を開き、確認者と端末を確認する。上部の「操作履歴」は機器への書込みや札の記録を表示する。
4. 共有側、VM 側の順で終了する。同じ引数で `-Mode Finish` を実行する。発報・復帰・ACK の occurrence、SCADA 申告、端末名、I8aj と同じ個人 ID を照合する。履歴の成否とは別に受信規則を削除し、試験端末を失効、以前の待受設定を復元し、失効した端末 ID に対応する Windows 資格の消去を確認する。最後に MSI-A13 の専用ディレクトリと一時資格ファイルを削除する。

2026-12-13 に両画面で発生 04:20:13、復帰 04:20:35、確認 04:40:05 が一致し、現在一覧は両方とも空になった。警報サービスの履歴照合は `PASS personal ACK, terminal and occurrence`。試験登録の失効、待受設定の復元、試験ポートの待受と受信規則の消去、補助 exe・端末資格・専用プロファイル・一時入力資格の削除を確認した。共有側は復帰後に初めて接続したため、両端末での発報時の同時表示と音は未確認。演算タグの切替時に監視不能の開始と終了も同じ秒に記録された。

## 分離試験から移る条件

[I8ab](i8-acceptance.md#i8ab-分離したコンソールでの疎通) では MSI-A13 の対話ユーザーで各プロセスを分離し、既存サービスを使わずに疎通を確認した。industrial `e1db6098` の実発行元を使うには次の条件がある。

- Hub の `apps/banto-hub/core/src/runtime/identity.rs`（`issuer_eligible`、`protected_service_profile`、`service_tls`）は Windows サービス、保護されたマシン既定プロファイルの DB と既定 TLS ポートを要求する。コンソールのデータ領域を変更しても発行元にはならない。発行元の鍵は PC 共通なので、既存の鍵や DB がないか確認してから配備先を決める。
- 警報サーバーの `apps/banto-alarm-server/host/src/main.rs` では `join-identity` に保護された置き場が必要。I8ab の一時 DB は引き継がない。既存サービスを転用する場合は停止前に版・データの保全と復元方法を確認する。
- SCADA は試験用の対話ユーザーで実行する。I8ab は server core の試験で、通常版デスクトップの保存先は `%LOCALAPPDATA%\temp-scada`。既存のプロファイルと分離できることを先に確認する。

## 開始条件

- [ ] 管理者と対象 PC、Windows 実行アカウント、サービス名、プロファイル、接続先、試験 Project、端末、作業時間、復旧担当を確定する。現状の読み取り、設定変更・キー配備、停止・失効・切替の許可をそれぞれ記録する。未承認の段階へ進まない。
- [ ] Hub・警報サーバー・SCADA の実際のビルドと DB 版を記録する。隔離試験の比較元は industrial の `e1db6098`（#1527 を含む）と Banto v13。共通認証、LAN TLS、ACK 申告の受信と履歴保存に対応することを確認する。旧試験のポート・キー ID・利用者を流用しない。
- [ ] 新しい試験 DB と専用の資格を用意する。旧 DB は保持する。設定、DB（WAL を含む整合したバックアップ）、資格の対応、旧版の復元方法を確認する。既存 DB の移行が必要なら中断して別途計画する。

## 参加と疎通

1. Hub の管理者がローカルで SCADA アプリを登録し、対象の audience を確定する。発行元 ID、HTTPS origin、TLS 証明書と署名公開鍵の指紋を別経路で照合する。LAN からアプリ登録は行わない。
2. 対象 server に共有端末を登録する。[Editor の手順](../design/runtime/access-policy.md#editor-での参加設定の準備i8d)で参加設定を検証する。未ログイン ACK の対象は明示的に許可した登録 ID だけとする。出力 JSON のバイト列を変えず、保存後の SHA-256 と表示アカウントの末尾を照合する。
3. **配備前に停止して確認する。** [I8z](i8-acceptance.md#i8z-windows-資格情報を使う隔離試験) で MSI-A13 の対話ユーザーによる一時資格の登録・読出し・削除を確認済み。[I8aa](i8-acceptance.md#i8aa-別プロセスでの再起動) では同じ対話ユーザーで別プロセスからの読出しと削除後の拒否を確認した。配備先では SCADA を実行するユーザーを特定する。警報サーバーのサービスアカウントからは判断できない。承認済みの方法で `temp-scada-identity` の表示アカウントにアプリ資格を登録し、保護した server プロファイルに `scada-identity.json` を配置する。秘密を引数、チャット、ログ、JSON に残さない。Editor の検証だけでは配備されない。承認した試験用 SCADA を再起動し、同じ serviceId と発行元の利用者 ID で再ログインできることを確認する。
4. 警報サーバーごとに `alarm.read` と `alarm.ack` を持つ専用キーを scada-server だけに設定する。起動後に共通認証への参加、権限一覧、Hub ID と購読を確認する。設定なしでは旧方式になるため、一覧が読めるだけでは合格にしない。ローカル編集はログイン不要のまま確認する。
5. 有効な登録と購読のある端末で管理者と ACK 許可済み閲覧者を試す。同名の別人を履歴の `actor_scada_id`（発行元の sub）で区別し、`actor_source=scada` と登録名 `actor_terminal` を確認する。許可した未ログイン端末は「閲覧者」で個人 ID なし。Guest・未登録・失効済みでは警報サーバーへの ACK 要求が 0 件であることを受信記録と突き合わせる。

## 通し試験と終了判定

[接続設計 §8](../design/runtime/alarm-server-connection.md#8-受入) の 1〜13 を項目別に記録する。通常の発報・復帰・履歴を先に行い、競合・引き継ぎ、障害、キー失効、接続切替は復元できる試験対象に限定する。項目 5 は警報サーバー単独の再起動と端末の再購読を分ける。項目 11 の 401 はキー失効の運用警告として扱う。自動で ACK を再送しない。

| 項目番号 | 時刻・担当           | 対象の版・端末別名   | 期待結果                       | 観測結果・秘匿済み証跡                               | 合格／不合格／未実施                   | 復旧確認                             |
| -------- | -------------------- | -------------------- | ------------------------------ | ---------------------------------------------------- | -------------------------------------- | ------------------------------------ |
| 1        | 12/13 04:10 自動試験 | I8aj・I8-test        | 発報・個人 ACK・履歴           | PASS personal ACK history and revocation             | 部分合格。復帰と両画面が残る           | 登録失効・補助 exe 削除              |
| 1        | 12/13 04:20 画面確認 | I8ak・組み込み       | 帯・小札・一覧・音・復帰       | 実画面と発報・復帰履歴が一致                         | 組み込み表示合格。共有側は未実施       | 演算式は偽                           |
| 1        | 12/13 04:40 通常版   | I8am・共有と組み込み | 共有から個人 ACK、両画面の履歴 | 両画面で時刻が一致。サーバーで個人 ID と端末名が一致 | ACK 合格。発報時の同時表示と音は未実施 | 試験登録失効・待受復元・一時資格削除 |
| 2        | 12/13 04:19          | I8ak                 | Project の引き継ぎ             | HTTP takeover 200                                    | 引き継ぎ合格。競合は未実施             | 個別権限を復元                       |
| 2        | 同上                 | I8aj                 | 定義の初回適用                 | HTTP definitions 200                                 | 部分合格。競合・引き継ぎは未実施       | 個別権限を復元                       |

接続先・指紋の不一致、資格の露出、想定外の配信・書込みがあれば中断し、試験接続を停止して管理者に報告する。露出した資格は失効・再発行する。終了時は試験用の登録とキーを整理し、設定・資格・DB・実行版を対応する状態に戻す。参加設定の削除だけで切り戻さない。元の監視状態と試験接続の終了を確認する。未実施が残る間は #480 を完了にしない。
