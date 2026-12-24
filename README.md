# temp-scada

`tyaro/banto-industrial`で計画するSCADAを並行開発する一時workspace。最終的に`apps/banto-scada`と`crates/scada-*`をindustrialへ戻します。現在はローカル工程図エディタと読取表示確認を提供し、正式Runtime・serverは開発中です。

## ドキュメント

| 確認すること                 | 入口                                                                                                              |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| 設計・操作・機能別資料を探す | [文書索引](docs/README.md)                                                                                        |
| 今使える機能と残り           | [実装状況](docs/project/implementation-status.md)                                                                 |
| 編集の操作                   | [操作ガイド](docs/guides/user-guide.md)                                                                           |
| ブラウザのデモ（模擬値）     | [GitHub Pages のデモ](docs/guides/demo-pages.md)                                                                  |
| 次の工程・保留・統合         | [開発計画](docs/project/development-plan.md)・[実Hub・S7接続計画](docs/project/real-hub-connection-plan.md)       |
| コード変更・検証             | [コード対応表](docs/engineering/code-map.md)・[開発の進め方](docs/engineering/dev-workflow.md)・[検証手順](#検証) |
| 過去の実装・検証             | [実装履歴](docs/history/implementation-history.md)                                                                |

## 起動

Node **24 以上**、pnpm **10.33.0**、Rust **1.98.1**（rustfmt / clippy）を使用します。Tauri や PLC、Hub、DB、認証情報は現在のサンプル実行には不要です。

```sh
cd /workspace/temp-scada
bash scripts/cloud-install.sh
source scripts/cloud-env.sh
pnpm dev
```

デスクトップ版（Tauri）は引数なしで Editor、`--runtime <Project のファイル>` で Runtime の窓（運転表示と上端の状態だけ。[Runtime mode 設計](docs/design/runtime/runtime-mode-design.md)）を開きます。

`cloud-install.sh` はこの Linux x86_64 クラウド向けです。ツールとキャッシュを `/workspace/.toolchains`、`/workspace/.cache` に保存します。システム Chromium があれば E2E で利用し、なければ Playwright の Chromium を導入します。ローカルの別環境では上記バージョンのツールを用意して `pnpm install --frozen-lockfile` と `cargo fetch --locked` を実行してください。

画面ではサンプルの Rectangle / Ellipse / Text を表示します。「編集」→左の「部品」から図形を追加し、画面上のクリックまたは「レイヤー」の配置一覧で選択できます。画面・共有 Symbol の管理は「プロジェクト」で行います。ドラッグで移動、プロパティで座標・サイズ・色・文字列を変更して適用、選択図形を削除できます。「表示プレビュー」では同じ Project を編集用の枠なしで確認できます。Project JSON を開く、JSON を保存、画面を選択する操作ができます。読み込んだファイルが不正なら、現在表示中の Project を保持してエラーを表示します。アップロード先やネットワーク保存はありません。

同じフォルダー・連続する描画順の配置は、複数選択してCtrl／Command＋Gで幾何グループにできます。解除はCtrl／Command＋Shift＋Gです。選択・移動・90度回転・複製等を一単位で操作し、内部の個別編集は解除後に行います。[操作と初回の制約](docs/guides/user-guide.md#guide-geometric-groups)を参照してください。

トレンドは編集モードの「挿入→トレンド定義・配置」から原本を保存・配置できます。表示プレビューと独立小窓のカード、編集Inspectorから履歴検索を開き、終了UTCを明示して取得します。デスクトップ版はアプリの記録DBを検索します（記録を始めた後、Projectの記録計画IDがDBの適用済み計画と一致するとき）。ブラウザだけの起動では履歴サービス未接続です。[操作と保存形式0.37.0の制約](docs/guides/user-guide.md#トレンド定義を保存して配置)を参照してください。

Project 0.37.0は単一の記録希望設定`recordingPlan`も保存・読込できます。[保存例](examples/recording.project.json)は未適用の設定です。編集モードの「記録→記録希望設定」またはProject設定から作成・変更・除去し、Undo／Redoで戻せます。デスクトップ版では「記録管理状態」からAdminが記録DBへ適用して記録を開始します。ファイル保存だけでは記録を開始・停止しません。0.36.0の自動移行は行いません。

「記録→記録管理状態」では希望設定と記録DB・Host・SDKの観測状態を明示照会できます。デスクトップ版では、Adminが同じ画面から初回設定と開始・停止・停止中の計画適用・再開・記録操作の対象の付け替えを行います。起動時の自動再開はありません。照会結果をProjectへ保存しません。「記録→記録計画の操作」は記録中の検査・元runの停止／join・同候補の適用・手動結果照会を扱います。デスクトップ版は記録中だけ操作の対象を表示します。ブラウザだけの起動ではどちらも未接続です。[操作手順](docs/guides/user-guide.md#guide-recording-control)と[製品hostの記録owner](docs/design/runtime/historian-recording-product-owner.md)を参照してください。

[H5d4c1のnative receipt読取](docs/design/runtime/historian-recording-receipt-reader.md)は、既存HistoryReaderで元apply全文に照合した同snapshotのcommit証拠を取得します。不在から未実行や再適用を許可せず、workerの物理完了や回復要求は別に扱います。 [c2の共有native owner](docs/design/runtime/historian-recording-native-owner.md)はRustで三段階操作と完了watchを提供します。[c3の同owner内結果照会](docs/design/runtime/historian-recording-owner-reconciliation.md)で元applyのreceiptを明示照会できます。通常AppへのJS bridgeはC5で接続しました。[非同期bridgeの詳細設計](docs/design/runtime/historian-recording-bridge-boundary.md)のc4aとして、受理・照会・read障害の共通JSON検証を提供します。[非同期monitor／UI](docs/design/runtime/historian-recording-async-monitor.md)は、外部共有coordinatorとtest-only portの任意注入で三段階操作・受付照会・結果照会を検証済みです。C5でnative portへ接続しました。[接続前のwire・host設計](docs/design/runtime/historian-recording-wire-host.md)では、server coreとアプリ埋込host 1を土台に、14rootの純粋JSON契約・Rust／TS共通検証を提供します。[registryの純粋状態モデル](docs/design/runtime/historian-recording-registry-model.md)では仮想lease・受付台帳・元call照会をRustで検証します。[結果観測モデル](docs/design/runtime/historian-recording-registry-observation-model.md)は元call終端と不変completionを分け、read結果から元applyの静止を推測しません。[取消モデル](docs/design/runtime/historian-recording-registry-cancel-model.md)は通知の一回性と元ackを保持し、操作完了を推測しません。[snapshot・購読モデル](docs/design/runtime/historian-recording-registry-subscription-model.md)は原子的attachと不変返信、最新一件slot、明示detach／reconnectを提供します。[workflowモデル](docs/design/runtime/historian-recording-registry-workflow-model.md)は単一候補の全段階予約と明示的な検査→pause／join→apply／discardを提供します。[次workflowの受入モデル](docs/design/runtime/historian-recording-registry-workflow-renewal.md)は、正常終端した元ticketと同run資格の明示確認、旧履歴を含む累積資源予約を提供します。[複数scopeの資源モデル](docs/design/runtime/historian-recording-registry-global-budget.md)は、登録時に容量と購読枠を先取りするRust domainを提供します。既存モデルの段階進行と回復readを保持し、scope間で容量を貸借しません。[受信frameの純粋receiver](docs/design/runtime/historian-recording-wire-receiver.md)は、世代・到着順・重複と矛盾を検査し、元ACKの保存と有限な表示snapshot更新を分離する独立したTS実装です。[表示と元返信の読取](docs/design/runtime/historian-recording-wire-client-boundary.md)では、現行購読と以前の観測を区別する純粋projectionと、元tokenに対応する保存済みAttach／Control返信の非破壊取得を提供します。[元call配送台帳](docs/design/runtime/historian-recording-wire-delivery-ledger.md)は、初回回復枠を先取りし、不変な元返信と論理query／個々の照会attemptを分ける純粋TS実装です。Rustの実lease／registry adapterは元applyの結果照会と初回discardのnative配送まで実装済みです。C5で、受信器と台帳を製品hostの記録操作のnative portに使っています。

## 検証

```sh
source scripts/cloud-env.sh
pnpm check
pnpm test
pnpm build
pnpm build:pages
pnpm e2e
pnpm format:check
node scripts/check-doc-links.mjs
cargo fmt --all --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo run --locked -p scada-model -- validate examples/minimal.project.json
cargo run --locked -p scada-model -- manifest examples/symbol-image.bantoscada
cargo run --locked -p scada-model -- screens examples/screen-template.project.json
cargo run --locked -p scada-model -- convert examples/legacy.project.json target/legacy-converted.project.json
cargo run --locked -p scada-model -- validate examples/process.project.json
cargo run --locked -p scada-model -- validate examples/demo-water.project.json
```

E2E は開発サーバーを自動起動します。既に同じサーバーを起動しているときは再利用します。

GitHub Actions は Markdown または `docs/` 内のファイルだけを変更した場合、全体整形と文書リンク・アンカー検査を実行します。コードを含む変更では Frontend・Rust・E2E も実行します。

macOS でも同じ `pnpm e2e` を使います。コピー・切り取り・貼り付けや通常の追加選択は、Playwright の `ControlOrMeta` で OS 標準の修飾キーを送ります。Ctrl 自体のクリック契約は、Ctrl＋クリックが右クリックになる macOS ではスキップします。Ctrl＋ホイールなど、Ctrl 固有の操作はそのまま検証します。

macOS のプライバシー制限により、headless Chrome から `~/Documents` 内のファイルを読めない場合があります。`setInputFiles` にファイルパスを渡すテストだけが読込で失敗する場合は、`~/dev` など制限のない場所のチェックアウトで再実行してください。

## Banto 基盤

**Banto v14.0.0** を git サブディレクトリ依存で利用します。`pnpm-lock.yaml` は参照先コミット `22da88a61624b12b0f8b2814b4ef4b5e315a47d0` を固定しています。

- `@banto/admin-core`: 起動時の `initBanto`、通知の接続、ローカル UI 設定の保存。
- `@banto/theme`: アプリ外枠のカラートークン、ダーク / ライト / OS 連動。
- `@banto/ui`: StatusBadge、ToastHost、Menu / MenuGroup / MenuItem、Modal。

現在は**ログインなしのローカルファイル編集**です。認証済みセッションは作らず、Project は Banto の CRUD リソースに見せかけず、既存の SCADA 編集コマンドと JSON 保存を使います。テーマとメニューバー表示の設定を Banto の UI 設定としてブラウザのストレージに保存し、ストレージが利用できなくても編集を継続できます。アプリのテーマ変更は Project 内の図形色やキャンバス背景を変更しません。

Tauri の認証と監査には Banto の Rust ライブラリを使います。v13.0.0 への更新後、初回起動で認証 DB に監査用の列が追加されるため、既存の認証 DB は起動前に退避してください。Tauri の埋込読取 host は実 Hub へ接続済みです。開発時はログイン不要、運用時はユーザー管理必須、再起動後はログインなしで閲覧専用の監視画面へ入る方針を [運用・ログイン方針](docs/design/runtime/access-policy.md) に記録しています。運用モードの切替機能は未実装です。

Rustの読取adapterは[型付きslot context](docs/design/equipment/typed-read-slots-design.md)にも対応します。0.23.0では[機器の保存と初期台帳](docs/design/equipment/equipment-register-design.md)も追加しました。0.24.0では[静的Symbolとの関連付け・使用先](docs/design/equipment/equipment-symbol-association.md)にも対応します。0.25.0では[共有Symbolの読取slotと割付状態表示](docs/design/equipment/symbol-read-slots.md)を追加しました。[表示DTOの受入とGood／Quality描画](docs/design/equipment/read-slot-presentation.md)も追加し、Rust共通fixtureとブラウザのテスト入力で検証します。[slot宣言の編集と参照保護](docs/design/equipment/symbol-slot-editing.md)にも対応します。[boolの型付き状態判定](docs/design/equipment/bool-slot-state.md)も追加しました。0.26.0で[bool Textの状態別文字色](docs/design/graphics/bool-text-colors.md)の編集と描画を追加しました。[図面外の読取状態一覧](docs/design/equipment/slot-status-summary.md)で件数・取得不能理由・SIMも確認できます。0.27.0で[共有図形・配管の状態色追従](docs/design/equipment/state-color-following.md)を追加しました。Windows Tauriの通常Designerで実Hub読取を確認済みです。ブラウザ単体の編集はオフラインです。

Historian／Trendの記録・検索・共通利用は[P5の設計](docs/design/runtime/historian-trend-contract.md)で整理しています。不足機能は新設を含めて設計し、後でChronoGazerへ還元できる境界にします。履歴サービスと長期間トレンドの実装は後続です。

## リリース前の開発方針

機能開発を優先して領域を分離する方針を維持し、可動パネルと配置保存は UI 改訂提案の独立段階として検討します。固定 shell の整理、未適用入力の保持、同一画面内の浮動／再ドッキング、タグ選択 UX を段階化し、SDK に依存しない部分を先に進められるようにします。

リリース前の Project ファイルの後方互換性は保証しません。モデル変更が必要なら旧形式の移行処理を必須にせず、現行の schema・Rust / TypeScript・サンプル・検証を更新します。既存の `0.1.0` 読込対応は現在の実装の説明であり、今後も維持する約束ではありません。正式リリースの互換開始版は 0.38.0 です（[互換方針](docs/design/editor/project-compatibility.md)）。

## 構成

- `apps/banto-scada`: Svelte 5 / TypeScript / Vite のエディタと共通描画部品、Tauri の埋込読取 host。
- `crates/scada-model`: GUI 非依存の Project 検証・JSON 往復と検証 CLI。[独立Trend定義契約](docs/design/runtime/historian-trend-definition.md)のRust／TS共通検証も提供する。Project 0.37.0で定義の保存と静的参照カードの配置を提供する。保存定義からの検索は後続。
- `apps/banto-scada/src/lib/history`: [H4b1のHistory配送と共通Trend部品](docs/design/runtime/historian-history-presentation.md)。raw点・minmax範囲・真偽値・無値とcoverageを表示する。[通常Appの履歴検索](docs/design/runtime/historian-history-workspace.md)は「記録→履歴トレンド」から開く。通常起動は未接続で、callerがHistoryServiceを渡した場合だけ明示検索する。実source adapterは後続。
- `crates/scada-runtime`: 共有SDKのsnapshotから読み取り表示へ投影し、Project単位の[読取Host](docs/design/runtime/read-host.md)を提供するRustライブラリ。[表示DTOとAppのsession配布](docs/design/runtime/read-presentation.md)も提供する。[catalog取得とタグ選択](docs/design/equipment/catalog-selection.md)の準備も提供する。[H4aのHistoryHost](docs/design/runtime/historian-history-host.md)が既存SQLite readerのraw／minmaxを一要求ずつ非同期実行する。読取の製品transportはTauri hostへ接続済み。Trendの実source adapterは後続。
- `crates/scada-historian`: [H1の版付きJSON契約](docs/design/runtime/historian-contract-fixtures.md)の純粋validatorと、[H2aのSQLite原子appendコア](docs/design/runtime/historian-atomic-store.md)。固定sessionの原子保存と、[H2b1のraw snapshot検索](docs/design/runtime/historian-query-snapshot.md)と[H2b2のmin/max集約](docs/design/runtime/historian-minmax-query.md)を隔離一時DBで検証済み。[H2b3の時刻付き計画・欠測証拠](docs/design/runtime/historian-recording-evidence.md)も保存できる。DB format 5を使い、旧format 1／2／3／4は自動移行しない。[H2b4の保守的なcoverage投影](docs/design/runtime/historian-coverage-projection.md)で、明示欠測のうち他sessionと矛盾しない部分を説明する。[H2c1の原子trimとexpired](docs/design/runtime/historian-retention.md)は記録停止中に明示cutoffで実行できる。[H2c2のDB/WAL診断と明示PASSIVE checkpoint](docs/design/runtime/historian-maintenance.md)も提供する。[H2c3のSQLite容量不足と原子的復旧](docs/design/runtime/historian-write-failure-recovery.md)も一時DBで検証済み。[H2c4の永続保持job](docs/design/runtime/historian-retention-jobs.md)で、小さいstepによる大量削除と再開を提供する。[H2c5の復旧状態照会](docs/design/runtime/historian-recovery-state.md)で、再起動後に未完了jobと再送情報を発見できる。[H2c6の時刻安全判定](docs/design/runtime/historian-retention-clock-guard.md)は明示候補を評価し、時計異常では停止を保持する。[H2c7のcoordinator](docs/design/runtime/historian-retention-coordinator.md)が照会・判定と明示された最大一操作を接続する。[H2c8の明示duration policy](docs/design/runtime/historian-retention-duration.md)から同sampleのUTC cutoffを導出できる。[H2c9の変更プレビュー](docs/design/runtime/historian-retention-preview.md)で実データの対象件数と追加／対象外化を照会できる。[H2c10の原子policy適用](docs/design/runtime/historian-retention-policy-application.md)で実appliedと安定receiptを永続化し、coordinatorの新jobへ結び付ける。[H3aの位相固定recorder](docs/design/runtime/historian-periodic-recorder.md)がmock latest sourceから絶対周期で実SQLiteへ保存する。[H3bの専用SDK入力](docs/design/runtime/historian-sdk-source.md)がUIと別のSDK ownerを持ち、mock Hubから実SQLiteへ接続する。[H3cの単一group Host](docs/design/runtime/historian-recording-host.md)がSDK executorから記録処理を分離し、明示開始・停止・joinとwriter返却を管理する。[H3dの保持協調](docs/design/runtime/historian-recording-retention.md)で正常pause後の一回の保持操作と明示再開を管理する。複数group運転・自動保持scheduler・物理縮小・実媒体の容量運用・Historyサービス・画面接続は後続。
- `crates/scada-model/schema/project.schema.json`: Rust / ブラウザ共通の初期 JSON Schema。
- `examples`: サンプルと、Rust / TypeScript が共に実行する契約テストのケース。
- `docs/upstream/industrial`: industrial の設計ドキュメントを変更せず保存した参照スナップショット。
- [開発・統合方針](docs/project/development-plan.md)

## 過去のリンクからの案内

従来の機能見出しへのリンクを維持する案内。詳しい操作は[操作ガイド](docs/guides/user-guide.md)を参照する。

<details>
<summary>従来の機能見出しと操作ガイドの対応</summary>

| 従来の項目                                                                                | 操作ガイド                                        |
| ----------------------------------------------------------------------------------------- | ------------------------------------------------- |
| <a id="フロントエンドの-ux-設計"></a>フロントエンドの UX 設計                             | [操作・仕様](docs/guides/user-guide.md#guide-001) |
| <a id="画像描画表現運用画面の追加検討"></a>画像・描画表現・運用画面の追加検討             | [操作・仕様](docs/guides/user-guide.md#guide-002) |
| <a id="別画面の埋込表示"></a>別画面の埋込表示                                             | [操作・仕様](docs/guides/user-guide.md#guide-003) |
| <a id="画面内の小窓で表示確認"></a>画面内の小窓で表示確認                                 | [操作・仕様](docs/guides/user-guide.md#guide-004) |
| <a id="全画面での表示確認"></a>全画面での表示確認                                         | [操作・仕様](docs/guides/user-guide.md#guide-005) |
| <a id="図面上への画像配置"></a>図面上への画像配置                                         | [操作・仕様](docs/guides/user-guide.md#guide-006) |
| <a id="クリップボード画像の貼り付け"></a>クリップボード画像の貼り付け                     | [操作・仕様](docs/guides/user-guide.md#guide-007) |
| <a id="背景画像と持ち運べる保存"></a>背景画像と持ち運べる保存                             | [操作・仕様](docs/guides/user-guide.md#guide-008) |
| <a id="サイドチャットの操作試作レビュー"></a>サイドチャットの操作試作レビュー             | [操作・仕様](docs/guides/user-guide.md#guide-009) |
| <a id="project-の読み込み保存"></a>Project の読み込み・保存                               | [操作・仕様](docs/guides/user-guide.md#guide-010) |
| <a id="名前の変更と操作ガイド"></a>名前の変更と操作ガイド                                 | [操作・仕様](docs/guides/user-guide.md#guide-011) |
| <a id="studio-の外観"></a>Studio の外観                                                   | [操作・仕様](docs/guides/user-guide.md#guide-012) |
| <a id="クリック位置へ連続配置"></a>クリック位置へ連続配置                                 | [操作・仕様](docs/guides/user-guide.md#guide-013) |
| <a id="図形の線形グラデーション"></a>図形の線形グラデーション                             | [操作・仕様](docs/guides/user-guide.md#guide-014) |
| <a id="繰返しパターン"></a>繰返しパターン                                                 | [操作・仕様](docs/guides/user-guide.md#guide-015) |
| <a id="配置名とレイヤー検索"></a>配置名とレイヤー検索                                     | [操作・仕様](docs/guides/user-guide.md#guide-016) |
| <a id="レイヤーフォルダー"></a>レイヤーフォルダー                                         | [操作・仕様](docs/guides/user-guide.md#guide-017) |
| <a id="選択範囲を表示"></a>選択範囲を表示                                                 | [操作・仕様](docs/guides/user-guide.md#guide-018) |
| <a id="配置の回転"></a>配置の回転                                                         | [操作・仕様](docs/guides/user-guide.md#guide-019) |
| <a id="textの書式と枠内表示"></a>Textの書式と枠内表示                                     | [操作・仕様](docs/guides/user-guide.md#guide-020) |
| <a id="配置全体の不透明度"></a>配置全体の不透明度                                         | [操作・仕様](docs/guides/user-guide.md#guide-021) |
| <a id="色ごとの不透明度"></a>色ごとの不透明度                                             | [操作・仕様](docs/guides/user-guide.md#guide-022) |
| <a id="中心の等間隔配置"></a>中心の等間隔配置                                             | [操作・仕様](docs/guides/user-guide.md#guide-023) |
| <a id="複数選択の色編集"></a>複数選択の色編集                                             | [操作・仕様](docs/guides/user-guide.md#guide-024) |
| <a id="線配管の一括スタイル編集"></a>線・配管の一括スタイル編集                           | [操作・仕様](docs/guides/user-guide.md#guide-025) |
| <a id="実線破線点線"></a>実線・破線・点線                                                 | [操作・仕様](docs/guides/user-guide.md#guide-026) |
| <a id="矩形楕円の塗りと枠線"></a>矩形・楕円の塗りと枠線                                   | [操作・仕様](docs/guides/user-guide.md#guide-027) |
| <a id="矩形楕円の枠線をまとめて編集"></a>矩形・楕円の枠線をまとめて編集                   | [操作・仕様](docs/guides/user-guide.md#guide-028) |
| <a id="配置の編集ロック"></a>配置の編集ロック                                             | [操作・仕様](docs/guides/user-guide.md#guide-029) |
| <a id="図面の表示切替"></a>図面の表示切替                                                 | [操作・仕様](docs/guides/user-guide.md#guide-030) |
| <a id="サンプルタグから選択"></a>サンプルタグから選択                                     | [操作・仕様](docs/guides/user-guide.md#guide-031) |
| <a id="方向キーでの移動"></a>方向キーでの移動                                             | [操作・仕様](docs/guides/user-guide.md#guide-032) |
| <a id="ルーラー"></a>ルーラー                                                             | [操作・仕様](docs/guides/user-guide.md#guide-033) |
| <a id="コピー切り取り貼り付け"></a>コピー・切り取り・貼り付け                             | [操作・仕様](docs/guides/user-guide.md#guide-034) |
| <a id="ミニマップ"></a>ミニマップ                                                         | [操作・仕様](docs/guides/user-guide.md#guide-035) |
| <a id="お気に入り部品"></a>お気に入り部品                                                 | [操作・仕様](docs/guides/user-guide.md#guide-036) |
| <a id="プロジェクトとレイヤーのツリー"></a>プロジェクトとレイヤーのツリー                 | [操作・仕様](docs/guides/user-guide.md#guide-037) |
| <a id="プロパティの数値入力"></a>プロパティの数値入力                                     | [操作・仕様](docs/guides/user-guide.md#guide-038) |
| <a id="パネルの幅"></a>パネルの幅                                                         | [操作・仕様](docs/guides/user-guide.md#guide-039) |
| <a id="下部パネルの高さ"></a>下部パネルの高さ                                             | [操作・仕様](docs/guides/user-guide.md#guide-040) |
| <a id="画面の背景色"></a>画面の背景色                                                     | [操作・仕様](docs/guides/user-guide.md#guide-041) |
| <a id="runtime-の-sdk-境界"></a>Runtime の SDK 境界                                       | [操作・仕様](docs/guides/user-guide.md#guide-044) |
| <a id="タグ表示の割り当て"></a>タグ表示の割り当て                                         | [操作・仕様](docs/guides/user-guide.md#guide-045) |
| <a id="工程図を試す"></a>工程図を試す                                                     | [操作・仕様](docs/guides/user-guide.md#guide-046) |
| <a id="編集履歴と配置操作"></a>編集履歴と配置操作                                         | [操作・仕様](docs/guides/user-guide.md#guide-047) |
| <a id="複数選択整列"></a>複数選択・整列                                                   | [操作・仕様](docs/guides/user-guide.md#guide-048) |
| <a id="グリッドスナップと配管頂点の直接編集"></a>グリッド・スナップと配管頂点の直接編集   | [操作・仕様](docs/guides/user-guide.md#guide-049) |
| <a id="キャンバスでのサイズ変更"></a>キャンバスでのサイズ変更                             | [操作・仕様](docs/guides/user-guide.md#guide-050) |
| <a id="複数画面の管理"></a>複数画面の管理                                                 | [操作・仕様](docs/guides/user-guide.md#guide-051) |
| <a id="symbol-ライブラリと定義編集"></a>Symbol ライブラリと定義編集                       | [操作・仕様](docs/guides/user-guide.md#guide-052) |
| <a id="部品の検索と配置"></a>部品の検索と配置                                             | [操作・仕様](docs/guides/user-guide.md#guide-053) |
| <a id="ズーム全体表示パン"></a>ズーム・全体表示・パン                                     | [操作・仕様](docs/guides/user-guide.md#guide-054) |
| <a id="編集ワークスペースとスクリーンショット"></a>編集ワークスペースとスクリーンショット | [操作・仕様](docs/guides/user-guide.md#guide-055) |

</details>
