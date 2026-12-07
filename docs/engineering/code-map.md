# コードと検証の対応表

`examples/real-hub-s7.project.json` はDB由来pushタグ、`examples/real-plc-r.project.json` はR系実PLCの変動数値・trueの製品表示用fixture。`examples/real-plc-q-r-zero.project.json` はQ系D3000の数値0と、R系の読取専用D4000／M1500の0・falseを通常画面と機器小窓で照合するfixture。実機Hubへ追加した読取専用タグを参照し、別環境へそのまま適用しない。

2026-11-05 の実Hub接続入口: `crates/scada-host` が Windows の資格情報と非機密のHub接続記録を所有し、`crates/scada-host/examples/real_hub_read.rs` が REST の読取専用プローブを提供する。`apps/banto-scada/src-tauri/src/main.rs` は Tauri command／event と `ReadHost`／`CatalogHost` の単一owner、購読開始より先に届いた終了通知も保持して退役済み開始を拒否する。`apps/banto-scada/src/native/` は通常entrypointの `ReadSource`／`CatalogSource` 配送を担当し、購読開始と終了のIPCを順に送る。`sources.ts` は認証失効をShellへ通知し、値と接続表示を消す。`sources.test.ts`、`e2e/read-presentation.spec.ts`、`e2e/native-read-path.spec.ts` が旧通知破棄・接続源切替・通常画面のIPC経路を検証する。`src-tauri/src/native_tests.rs` はTauri command／eventからループバックのモックHubまで、`crates/scada-runtime/tests/read_host.rs` はReadHost／SDK境界を検証する。native試験は関連変更時にWindows CIで実行する。実機結果と残る受入条件は[接続記録](../project/real-hub-c0.md)を参照。

2026-11-19 の Runtime mode の境界（O0a-1、[設計](../design/runtime/runtime-mode-design.md) §3〜§5）: `apps/banto-scada/src-tauri/src/app_mode.rs` が起動時の引数から `AppMode`（Editor／`--runtime <Project>` の Runtime）を 1 回だけ決め（誤りは窓を開かずメッセージの窓と標準エラーで終了）、`setup` で `editor`／`runtime` の窓を 1 枚作り、`require_editor`（`"editorOnly"`）・`app_mode` を持つ。command の区分の唯一の一覧は `src-tauri/command_list.rs`（`EDITOR_ONLY`・`BOTH`・`RUNTIME_ONLY`）で、`build.rs` が `include!` して ACL の manifest に全 command を宣言し、`capabilities/editor.json`・`runtime.json` が窓の label ごとに `allow-*` を持つ。回帰入口は `app_mode.rs` の引数の試験と `mode_tests.rs`（一覧と `generate_handler!`・2 つの capability の照合、Runtime での Editor 専用 command の拒否と副作用なし、`generate_context!` の実 capability による ACL の試験）。O0a-2 で Runtime 専用の入口を足した: `src-tauri/src/runtime.rs` の `StartupProject` が `setup` で `--runtime` のファイルを `project_open` と同じ読込で 1 回だけ読み（`projectDigest` は `alarm_project::file_hash`。失敗はファイル名と `unreadable`／`invalidFormat` で保持）、`runtime_project`・`runtime_alarm_status`（`alarm_project::compare_with_applied` で `notApplied`／`otherProject`／`differs`／`same`。適用しない）を持つ。`runtime_read_start`・`runtime_history_context`・`runtime_recording_context` は `main.rs` の `start_read`・`RecordingRuntime::history_context`・`recording_control::context` を元の command と共用し Project の取り方だけが違う。`runtime_hub_connect` は `hub_connect` と共通の `reconnect` で `Bootstrapper::status`（発行しない）を使い、使えない保存済みの Hub は `reconnectInEditor`。単一起動は `tauri-plugin-single-instance`（Builder の最初）と `app_mode.rs` の `second_instance`／`on_second_instance`（`scada:second-instance` の `otherMode`／`otherProject`）。O0b-1 の webview: vite の入口は `index.html`（`src/main.ts`、Editor）と `runtime.html`（`src/runtime.ts`）の 2 つで、共通の初期化は `src/bootstrap.ts`。`runtime.ts` は `App.svelte` を import せず、`src/native/runtime/RuntimeShell.svelte` が `runtime_project`（`runtime-state.ts` の `loadRuntimeProject` が Editor と同じ `readProjectFile` で読む）・`runtime_hub_connect`・`runtime_alarm_status`・`scada:second-instance` を扱い、`RuntimeOperator.svelte` が `OperatorView`（`onclose` なしで窓いっぱい・閉じない）を出す。読取は `native/sources.ts` の `nativeReadSource` を Editor（`hub_read_start`）と Runtime（`runtime_read_start`、catalog なし）で共用する。回帰入口は `runtime-state.test.ts`・`sources.test.ts`・`e2e/runtime-mode.spec.ts`。 O0b-2a: 警報の feed の購読・mirror・状態の文は `src/lib/alarm-list/alarm-feed-controller.svelte.ts`（文と色の判定は `alarm-status.ts`）に移し、`App.svelte` と `RuntimeShell.svelte` が共用する。Runtime の feed は `native/project-file.ts` の `runtimeAlarmFeed`（Editor の feed から `alarm_sound_import` を外す）で、`AlarmSettingsWindow` は `soundImport={false}` で取り込みの入口を出さない。履歴は `native/history.ts` の `createNativeHistory` が context の取り方（`editorHistoryContext`／`runtimeHistoryContext`）を受け、トレンド部品から保存トレンドを引くのは `lib/history/workspace-model.ts` の `trendObjectDefinitionId`（Editor と共用）。上端の警報の入口・「履歴トレンド」から `AlarmListWindow`・`AlarmSettingsWindow`・`HistoryWorkspace` を `OperatorView` の `overlay` に出す。回帰入口は `alarm-status.test.ts`・`history.test.ts`・`project-file.test.ts`・`e2e/runtime-mode.spec.ts`。 O0b-2b: 記録は表示だけ（案 A）。`native/recording-management.ts` の `createNativeRecordingManagement` が context の取り方（`editorRecordingContext`／`runtimeRecordingContext`）と失敗の通知・`refresh` を受け、Runtime は `admin: false` で照会だけの service を得る。照会と上端の表示（`lib/recording-management/summary.ts` の `recordingSummary` を共用し、記録していないときは「記録は Editor で開始します」）は `native/runtime/recording-status.ts`。最初の管理者の作成は `native/auth/client.ts`・`session.svelte.ts` の `setup`（provider の `auth_setup`）と `canSetupFirstAdmin`（認証が有効・管理者なし・未ログイン・移行途中でない）で、`AuthControls.svelte` が `runtime` のときだけ移行の画面と共用の入力欄（snippet `adminFields`）で出す。回帰入口は `recording-status.test.ts`・`recording-management.test.ts`・`session.test.ts`・`e2e/runtime-mode.spec.ts`。 F2b（#311）: 上端の「機器一覧」（`data-runtime-equipment-list-entry`）が `RuntimeOperator`→`OperatorView.showEquipmentPicker` 経由で `PreviewPopups.showPicker(origin, "equipment")` を開く（別の一覧は作らない）。一覧から開いた小窓は配置なしで読むだけ（O3c-1）。回帰入口は `e2e/runtime-mode.spec.ts` の「機器一覧」。

2026-11-08 の記録registry認証: `crates/scada-host/src/auth.rs` の `HostAuth` が、Banto v8.0.0 の `banto-admin-services`（users／settings／audit）とwebviewの `DesktopSession` 一枠を所有する。migrationはBanto admin-templateの0002〜0015（items の0001・0009・0011と添付の0006を除く）を `crates/scada-host/migrations-sqlite/` へそのままコピーしている。`current`が毎回認証DBを（認証無効モードを先に）読み直してsessionを再検証し、`require_role`が未ログインを`Unauthorized`、権限不足を`Forbidden`（監査に`denied`）とする。slotの`seq`は認可の内容が変わったときだけ進む。起動時は Banto の `startup::check`（Desktop）と同じ条件を `HostAuth::check_startup` で確かめ、通らなければ `AuthOpenError::Refused`（起動の理由 `auth_db_refused`）。試験は `crates/scada-host/src/auth/tests.rs`（一時SQLite）。設計は[認証・host gate](../design/runtime/historian-recording-host-gate.md)。`crates/scada-host/src/recording_epoch.rs` は記録registry rootの世代ごとの`ownerRef`／`ownerEpoch`（OSのCSPRNGから128bit、32桁小文字hex）を生成し、前回値と照合してアプリdata dirの`recording-epoch.json`へ`recording-epoch.lock`の排他lockの下で、一時fileとrenameで保存する。`create_recording_root`は保存が成功してからrootを作る。試験は `crates/scada-host/src/recording_epoch/tests.rs`。

2026-11-11 の記録workflowの引継ぎ（C5-7）: `crates/scada-host/src/recording_gate.rs` の `HeldWorkflow` が段階ごとの元requestと元replyを持ち、`workflow_resumption`（command `recording_workflow_resumption`）で同じprincipalへ返す。`apps/banto-scada/src/lib/recording-async/resumption.ts` が検査し、`native/recording/port.ts` が台帳へ保存済みの元callとして入れ、`coordinator.ts` の `restore` がworkflowを復元する。試験は `recording_gate/tests/workflow.rs`、`recording-async/resumption.test.ts`、`e2e/native-recording-operations.spec.ts`。設計は [製品owner設計 §7.2](../design/runtime/historian-recording-product-owner.md)。

2026-11-09 の記録DBと履歴読取（C5-1）: `crates/scada-host/src/recording_runtime.rs` の `RecordingRuntime` が、アプリdata dirの `historian-store.json`（`storeId`・`deploymentId`・`historianNamespace`、store作成より前に一時fileとrenameで保存）と `historian/` の `SqliteStore` を開く（初回は作成）。先に `HistoryReader` を一つ取って `HistoryHost` を作り、storeを`Idle`の `RecordingSupervisor` へ渡す。開けないときは固定の理由コードで `unavailable` とし、アプリは止めない。`history_context` は起動時に読んだ適用済み計画の系列から HistoryContext v2 を作り（Projectの`recordingPlan.planId`が一致するときだけ）、`history_query`／`history_cancel` は呼出し側のcallIdで一件ずつ照会・取消する。試験は `crates/scada-host/src/recording_runtime/tests.rs`（一時SQLite）。2026-11-26 のライブの対応（L1、[常時表示の設計](../design/runtime/historian-live-trend.md) §1.3・§1.4）で HistoryContext は v3 だけになり、`HistoryCatalog` が適用済み mapping の `IdentityDescriptor` と計画の `PlanRef`・enabled を持ち、`history_context` が呼ばれた時点の Recorder の状態（`recorder_status`: 設置済みの root の `lent` の watch か、持っている `RecordingSupervisor` の `state().recording`。操作中で取れないときは止まっている扱い）で系列ごとに `live`（`segmentId`・`valueType`・`unit`・`periodMs`）か `liveUnavailable: "recorderStopped"` を出す（`Running`・同じ計画・停止要求なし・enabled の計画だけが `live`）。試験は `setup_tests/resume.rs` の `a_running_plan_maps_*`・`a_stopped_recorder_*`・`a_disabled_or_unactivated_plan_*`。2026-11-27 のライブの配送（L2、同 §3.2）: Recorder の口は `crates/scada-historian/src/recorder.rs` の `Recorder::step_with_commit`（`append_tick` が成功した tick の写しだけを渡す。commit の失敗は Recorder を止める）で、`crates/scada-runtime/src/recording_host/types.rs` の `CommitTap`（`begin`・`committed`・`end`）を `RecordingHost`／`RecordingSupervisor` の `set_commit_tap` で worker（`worker.rs`）へ渡す。配送の本体は Tauri に依らない `crates/scada-host/src/live_trend.rs` の `LiveFeed`（購読は 1 つ、新しい開始が置き換える。購読した系列・同じ `PlanRef` の session だけを tick ごとの batch にし、上限 `LIVE_QUEUE_LIMIT` の待ち行列が溢れたら古い件を捨てて系列に `overflow` の途切れ、`clockEpoch` の変化で `clockEpoch`、session の終わり・切替で旧 session の件を捨てて全系列に `session`）と `LivePump`（`emit` の callback で順に出す）。`RecordingRuntime` は `Ready.live` の feed を作り直すすべての Supervisor に付け、`live_start`（context ID・namespace・系列を照合）・`live_stop` を持つ。Tauri command は `history.rs` の `history_live_start`（Editor）・`runtime_history_live_start`（Runtime）・`history_live_stop`（両方）で、`scada:live-trend` を呼んだ webview へ出す。試験は `live_trend/tests.rs`（溢れ・遅い受け手・session・`clockEpoch`・需要、一時 SQLite の Recorder で「未確定 → commit → 配送 → 再取得で確定」）、`setup_tests/live.rs`（ループバック Hub で記録と同じ件・タグの作り直しで途切れて旧系列が続かない）、`scada-historian` の `gap_commit_survives_*`（失敗した commit を渡さない）、`history_tests.rs` の `the_live_commands_*`。2026-12-02 の画面側の部品（L3a、同 §2.1・§2.2）: `apps/banto-scada/src/lib/history/live-buffer.ts`（件数の上限つきのリングバッファと各件の `sequence`）、`live-plan.ts`（定義の解決とペンのライブの対応）、`live-demand.ts`（`LiveDemand`: 配置と系列の上限・猶予・退役）。試験は同じ名前の `*.test.ts`（`live-plan` は `live-demand.test.ts` に同居）。L3b: `live-scheduler.ts`（`LiveQueryScheduler`: 常時表示の問い合わせを 1 件ずつ・round robin・期限・workspace の優先・取消中の枠、`RefetchLimiter`: 読み直しの回数の上限）、試験は `live-scheduler.test.ts`。L3c: `live-confirm.ts`（確定の判定 `confirmedEnd`・`boundaryConfirmed`、穴埋め `planRefill`・`replaceHistory`、区間の数 `historyBins`、確定待ちの `fetchUntilConfirmed`）、試験は `live-confirm.test.ts`。L4a: `native/live-trend.ts`（`scada:live-trend` の payload の検証 `parseLiveTrendEvent`、`startLive`／`stopLive`（Editor は project JSON を送る `editorLiveStart`、Runtime は `runtimeLiveStart`）、注入の `listen` を取る `listenLive`、試験は `live-trend.test.ts`）と、`history/trend-adapter.ts` の `livePenId(seriesId, segmentId)`・`historyTrendPens(result, { keyBySegment: true })`（既定は従来の ID）。L4b: `history/live-trend-controller.ts`（`LiveTrendController`。context・購読・ライブ・履歴の読取と穴埋め・境界の読み直しをつなぎ、配置ごとの `LiveTrendView` を出す。`historyTrendPens` の `boolSteps: false` で素の区間を渡し、段線は出力にだけ当てる）と `history/live-trend-state.svelte.ts`（`$state.raw` の包み）、試験は `live-trend-controller.test.ts`。L4c: 描画は `history/LiveTrendChart.svelte`（`TrendChart` に `hybridData` の出力を渡し、ペンの記録停止・上限・記録周期・ライブ／履歴の失敗・raw の注記を見出しの行に出す。入力は取らず、配置の「履歴を開く」の押し所が上に重なる）と `TrendPainting.svelte`（`live`（`LiveTrendHost`）と `path` を受けた配置だけが `livePlacementKey(path, 定義ID)` で mount／unmount に `show`／`hide`、幅の変化は同じ鍵の `show`。`running` は図、`issue`／`waiting` は静的カードに理由、それ以外と `live` なしは従来の静的カード）。テーマの枠の色は `history/chart-palette.svelte.ts`（`TrendView` と共用）。`live` は `RuntimeShell` が `createLiveTrendState`（`runtimeLiveStart`・`nativeHistorySource`・`historyContext` で検証した context、`refreshContext` は `createNativeHistory().refresh`、`document.hidden`、HistoryWorkspace の `loading` を `workspaceBusy`）で作り、`RuntimeOperator` → `OperatorView` の主画面の領域 → `Renderer`（画面の配置だけ、path は `画面ID/配置ID`）→ `ObjectPainting` と渡す。L5a（2026-12-02）: `OperatorView` が枠（ヘッダー／フッター）の領域にも `live` と `liveRegion` を渡し、`PreviewPopups` → `PreviewWindow` → `ScreenPainting` が画面の小窓の配置へ、`Renderer`／`ScreenPainting` が `ScreenView`（埋め込み）の中の配置へ渡す。path は `live-demand.ts` の `livePlacementPath`（主画面は `画面ID/配置ID` のまま、ほかは `header:`・`footer:`・`popup:` を前に付ける）と `liveEmbeddedPath`（`/子の配置ID` を足す）。`live-trend-state.svelte.ts` の `host.show` は同じ tick に mount した配置をまとめ、`livePathRank` の順（主画面 → 枠 → 埋め込み → 小窓 → 小窓の中の埋め込み）で controller に渡す（試験は `live-trend-state.test.ts`）。L5b（2026-12-02）: デスクトップの Editor では `NativeShell` が `createLiveTrendState`（`editorLiveStart` で表示中の Project を送る、`refreshContext` は `createNativeHistory().refresh`）を作って `App` の `liveTrend` に渡し、`App` は運転表示を開くたびに `liveTrend.refreshContext()` で context を取り直し（§1.3。閉じている間の記録の開始・停止を拾う）、その後に届いた service の context だけを、開いている間 `setContext` し（閉じると `undefined` で全部退役、Project の object が変われば退役）、`OperatorView` へ `live` を渡す。ブラウザ（デモ）は渡さないので静的カードのまま。e2e は `e2e/live-trend-editor.spec.ts`。e2e は `e2e/live-trend.spec.ts`（IPC の mock と `page.clock` で時刻を止めて進める）。適用済みの記録DBの種は `recording_runtime/test_support.rs`（feature `test-support`、Tauri の IPC 試験と共用）。Tauri commandは `apps/banto-scada/src-tauri/src/history.rs`、IPC試験は `history_tests.rs`。画面側は `apps/banto-scada/src/native/history.ts`（`nativeHistorySource`・`createNativeHistory`）が `App` の `onprojectchange` でProjectのID・revision・計画IDの変化ごとにcontextを取り直し、`NativeShell` が `historyService` として渡す。Hubの状態は、ネイティブでは`NativeShell`のヘッダー左の接続設定（`headerExtension`）だけが示し、Appヘッダー右の「Hub 未接続」はブラウザ（`headerExtension`なし）だけで出す。全画面プレビューではヘッダーが隠れるので、Appはツールバーに「接続と記録の状態」の組（`connectionStatus`の読取専用バッジ、なければブラウザ用バッジ、と記録状態）を出し、ツールバー名はモードで「共通編集ツールバー」／「表示確認ツールバー」に切り替える。試験は `native/history.test.ts` と `e2e/native-history.spec.ts`（IPC mock）。設計は[製品hostの記録owner](../design/runtime/historian-recording-product-owner.md)。

2026-11-21 の dock 実証（#331 D1）: 開発用のページ `probes/dock.html` と `src/probes/dock/`・`e2e/dock-probe.spec.ts` は #331 D4 の後に消した（git の履歴にある）。製品画面での同じ確認は `e2e/dock-frame.spec.ts`（組み替えの blur で数値・図形の文字サイズを確定しない。`moveBefore` の有無の両方）と `e2e/dock-floating.spec.ts`（浮動・未適用の入力・IME の変換中の組み替え）。結果は[開発計画の D1](../project/development-plan.md#d1-の結果2026-11-21日本時間)。

2026-11-21 のトレンド実証（#359）: 共通部品 `@banto-industrial/trend`（banto-industrial の `trend-v0.1.0`、依存は `@banto/charts` v7.8.0 だけで v8.0.0 の Banto とは別に入る。ソース配布なので vite の `optimizeDeps.exclude` に入れる）。H1 の History の応答を部品の区間 `{ tMs, min, max }` と系列ごとの `binMs` へ写すのは `apps/banto-scada/src/lib/history/trend-adapter.ts`（`historyResultToTrendSeries`。gap・mixedSegment は欠測、raw は min = max、bool は 0／1。segment の切れ目・品質・coverage は落ちる）で、回帰入口は `trend-adapter.test.ts`。実証用の probe ページ（`probes/trend.html`・`src/probes/trend/`）とその e2e（`trend-probe.spec.ts`）は、製品の `TrendView.svelte` が部品を採用したため 2026-11-22 に削除した（履歴は git、最終は `d983b5dd`）。製品の `TrendView.svelte` は部品へ置き換えた（下の History の節）。結果は[開発計画の #359 の実証](../project/development-plan.md#359-トレンド共通部品の実証2026-11-21日本時間)。

2026-11-18 の GitHub Pages のデモ: 入口は `apps/banto-scada/pages/`（`index.html`・`demo.html`）、コードは `apps/banto-scada/src/demo/`（題材の一覧 `registry.ts`、筋書き `scenario.ts`・`scenarios/*.scenario.json`、模擬値の読取 `read-source.ts`、警報 `alarm-feed.ts`、履歴 `history-service.ts`、`App` への接続 `DemoApp.svelte`）。製品のコードは `src/demo` を import しない。`App` は起動時の Project と表示を prop `startup` で受ける。デモ用 Project は `scripts/demo-projects/` が `examples/demo-*.project.json` へ生成する。ビルドは `vite.pages.config.ts`（`pnpm build:pages`）、配信は `.github/workflows/pages.yml`。検証は `src/demo/demo.test.ts` と `e2e/demo-pages.spec.ts`。詳細は[GitHub Pages のデモ](../guides/demo-pages.md)。筋書きの形（版つきの JSON）と評価部は TypeScript の `apps/banto-scada/src/scenario/`・Rust の `crates/scada-scenario` にあり、共通の試験ケース `crates/scada-scenario/tests/` を両方が通す（[筋書きの形](../design/runtime/scenario-format.md)、Issue #389）。

状態: **現行構造の案内**。2026-10-21更新、Symbol内画像の作成UI（I7c）と接続の保存・編集追従（I8b）の追加を含む。責務や関数の移動時はこの対応表を更新する。[現在の実装状況](../project/implementation-status.md)、[構造整理の計画・結果](maintenance-refactoring-plan.md)、[作業規則](../../AGENTS.md)を併読する。

パスはリポジトリルート基準。関数名を検索し、行番号・ファイルの大きさに依存しない。現在の依存方向はUI→編集／履歴→Project検証。純粋計算とモデルからDOMやAppをimportしない。

## 責務と読む場所

以下のパスはリポジトリルート基準。関数名を検索キーにし、行番号への依存を避ける。

| 責務                                  | 現在の入口                                                                                                                                                                                                                                                                                                                                              | 守る境界                                                                                                                                                                                                                                                         |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 編集セッションと画面接続              | `apps/banto-scada/src/App.svelte`のproject・history・workspaceGeneration・screenId・editingSymbolId・selectedIds・mode                                                                                                                                                                                                                                  | Projectと履歴の所有者を一つにする。UIの選択・倍率をProjectへ入れない                                                                                                                                                                                             |
| 入力保護                              | `lib/designer/drafts.svelte.ts`の`createDraftGuard`、Appの`transition`・`validateDrafts`・`commitNumber`                                                                                                                                                                                                                                                | 未確定文字列、IME、適用／破棄／取消、数値の個別確定を保つ                                                                                                                                                                                                        |
| 編集と履歴                            | `lib/editor.ts`の`applyCommand`・`finish`、`lib/editor/commands.ts`の型・分類、Project／Symbol／Screen handler、`lib/history.ts`                                                                                                                                                                                                                        | コピー上で実行・検証し、失敗時に元Projectを保持                                                                                                                                                                                                                  |
| 保存モデル                            | `lib/project.ts`、`crates/scada-model/schema/project.schema.json`、`crates/scada-model/src/lib.rs`                                                                                                                                                                                                                                                      | TS／Rust／schema／examplesの契約を合わせる                                                                                                                                                                                                                       |
| 保存・読込                            | Appの`adopt`、`designer/controllers/project-files.svelte.ts`、`lib/project-package.ts`・`save-state.ts`、デスクトップは`lib/project-file-service.ts`・`native/project-file.ts`・host の`project_file.rs`                                                                                                                                                | ファイル選択・置換確認・実際のデータ処理を識別する                                                                                                                                                                                                               |
| 画像原本と取込                        | `lib/image-assets.ts`・`image-frame.ts`、`designer/controllers/image-import.svelte.ts`、Appの`collectAssets`                                                                                                                                                                                                                                            | 原本共有、仮Store、履歴からの参照、非同期取消を保つ。取込の検査（ヘッダ・decode・hash）は`@banto/image-assets`、文言はSCADA                                                                                                                                      |
| クリップボード                        | `designer/controllers/clipboard.svelte.ts`、`lib/clipboard.ts`・`asset-clipboard.ts`・`image-clipboard.ts`                                                                                                                                                                                                                                              | OS APIの成功前に切取元を消さない。snapshotと資産leaseを保つ                                                                                                                                                                                                      |
| 部品の配置・お気に入り・パレットのDnD | `designer/controllers/part-placement.svelte.ts`（お気に入り・連続配置・パレットのdragの状態と処理）、`designer/favorites.ts`・`palette-drag.ts`                                                                                                                                                                                                         | Appは`placement`のgetterを`PartsPanel`・`FavoritesDock`・`PlacementBar`・キャンバスのdrop受付・`designerActions`へ渡し、Project・`edit`・`transition`・キャンバスのフォーカスをhostで渡す（R7d）。試験は`part-placement.svelte.test.ts`                          |
| 表示と操作                            | `lib/ObjectPainting.svelte`・`ScreenPainting.svelte`・`ScreenBackground.svelte`・`Primitive.svelte`・`ImagePainting.svelte`、`Renderer.svelte`・`designer/CanvasWorkspace.svelte`                                                                                                                                                                       | 読取描画を選択・ドラッグ・入力処理から分ける。追加済みの画像描画部品も確認する                                                                                                                                                                                   |
| レイヤー                              | `designer/LayerTree.svelte`の一覧markup／CSS、`designer/controllers/layer-tree.svelte.ts`の検索・展開・drag・folder操作、`layer-tree.ts`・`layer-drag.ts`                                                                                                                                                                                               | フォルダーの所属と描画順・座標を区別する                                                                                                                                                                                                                         |
| 左ペイン（3タブ）                     | 中身は`designer/ProjectPanel.svelte`（project-root・画面一覧の行と⋮・タグ参照・シンボル・機器・設定）、`LayersPanel.svelte`・`PartsPanel.svelte`（作業画面の表示中の無効と案内は`CanvasOnlyArea.svelte`）。枠は dock の別々のパネル（下の「Designer の枠」）                                                                                            | 状態と処理（`openScreen`・`addScreen`・`screenContextItems`・`openReferences`など）と⋮の文脈キーはAppに置き（部品の配置・お気に入りは part-placement controller）、propsの値とcallbackで渡す（R7b）                                                              |
| 中央（画面プレビュー）                | 帯と状態行は`designer/DefinitionBanner.svelte`（Symbol 定義の編集中）・`PlacementBar.svelte`（連続配置中）・`StatusRow.svelte`（message・編集中の読取状態・タグ参照の開閉ボタン）。枠は dock の中央の中の Appの`<section class="designer-center">`・`canvas-stack`・`canvas-area`、作業画面の重ねも App に残す（タグ参照は #331 D5 で左のタブへ移した） | 状態と処理（`toggleReferences`・`openReferences`など）は App に置き（「画面へ戻る」の`returnFromDefinition`は R7g で`controllers/edit-view.svelte.ts`へ移した）（連続配置の状態と`stopPlacement`は part-placement controller）、propsの値とcallbackで渡す（R7c） |
| 共通操作定義                          | `designer/controllers/designer-actions.ts`のfolder／toolbar／clipboard／selection context／menu builder、Appの`designerActions`接続                                                                                                                                                                                                                     | 実行時の現在値・共通項目の参照・同期chooser呼出しを保つ                                                                                                                                                                                                          |
| Runtime読取                           | `lib/tag-presentation.ts`、`lib/read-presentation.ts`、`designer/controllers/read-presentation.svelte.ts`、`crates/scada-runtime/src/{lib,slots,projection,host,display}.rs`                                                                                                                                                                            | 現在値・QualityをProject定義と分ける。Hub／PLC機能を複製しない                                                                                                                                                                                                   |
| テスト                                | `lib/*.test.ts`、`examples/*-cases.json`、`e2e`、`.github/workflows/ci.yml`                                                                                                                                                                                                                                                                             | 単体の契約とブラウザ操作を併用し、既存の拒否ケースを保持                                                                                                                                                                                                         |

`lib/`は`apps/banto-scada/src/lib/`を指す。現在の依存方向は「UI → 編集／履歴 → Project検証」。純粋計算・モデルからDOMやAppをimportしない。

JSON Schemaの検査は実行時にAjvでcompileしない（release版のCSPに`unsafe-eval`が無く、`new Function`が`EvalError`になる）。`apps/banto-scada/scripts/generate-validators.mjs`（`pnpm --filter banto-scada generate:validators`）が各モジュールのAjvのオプションと参照schemaの組でstandaloneの検査関数を`lib/generated/validators/`へ生成し（コミットする。prettierの対象外）、製品コードはそこからimportする。schemaか組を変えたら再生成する。History contextのschemaは`lib/history/history-context.schema.json`（v3。`live` の型・単位・周期は history contract の `identity` の定義を参照する）。`lib/generated-validators.test.ts`が生成物の食い違いと製品コードの`new Ajv`を、`e2e/release-csp.spec.ts`がbuildの出力を`tauri.conf.json`のCSP付きで配ってEditor・Runtimeが組み立てられることを確かめる。

## 機能を変更するときの対応表

変更対象の行を入口に、対応する契約・実装・関連検証を読む。

| 変更内容                     | 実装・契約                                                                    | 追加で読む設計                                                                                                                                                                                          | 主な検証                                                                     |
| ---------------------------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| 塗り・線・α・一括属性        | Primitive、ShapePaint、Selection系、editor、project                           | [塗り](../design/graphics/shape-paint-design.md)・[線種](../design/graphics/line-style-design.md)・[α](../design/graphics/color-alpha-design.md)                                                        | shape-paint・gradient・pattern・selection・numeric関連                       |
| 画像配置・差替え・背景・取込 | image-assets／frame／crop、Project、描画、image-import controllerとAppの接続  | [画像保存](../design/images/image-assets-design.md)・[配置と差替え](../design/images/image-placement-design.md)                                                                                         | image-assets・placement・replacement・background、開始時に追加済みのcrop関連 |
| コピー／切取／貼付           | clipboard controller、clipboard、image-clipboard、editor、資産lease           | [画像clipboard](../design/images/image-clipboard-design.md)                                                                                                                                             | clipboard・image-paste・asset-clipboard                                      |
| 画面・Symbol・フォルダー     | editor、screen-references、layer-tree／drag、使用先集計                       | [埋込](../design/images/embedded-screen-design.md)・[配置ドラッグ](../design/editor/layer-drag-design.md)・[フォルダードラッグ](../design/editor/folder-drag-design.md)                                 | screens・symbols・screen-view・layer／folder関連                             |
| 選択・viewport・数値         | Renderer、CanvasWorkspace、geometry、drafts、numeric-properties               | [選択表示](../design/editor/selection-view-design.md)・[回転](../design/editor/object-rotation-design.md)・[反転](../design/editor/object-flip-design.md)・[UX](../design/editor/frontend-ux-design.md) | numeric・range・rotation・resize・viewport・wheel・placement                 |
| 保存形式                     | TS Project、JSON Schema、Rust Project、生成処理、examples、package／clipboard | [保存基盤](../design/images/image-assets-design.md)・[統合設計](../design/scada-integrated-design.md)                                                                                                   | TS／Rust共有ケース、JSON／package往復、copy／paste、Undo                     |

保存形式の変更は本リファクタでは行わないが、後続の機能追加では上記の同期対象を確認する。モデル変更時だけ必要な契約ケースを追加し、関数移動そのものを確認するだけのテストは作らない。

## フォームの現行境界

フォームの入力名・未指定の意味・EditCommand生成は`designer/forms/`内の各adapterが解釈する。kind（`data-editor-form`）の一覧・kindごとのコマンド生成と固有確定の登録表は`designer/form-commands.ts`が持つ（R7a。handlerの書き忘れは型検査、`.svelte`のkindの登録漏れは`form-commands.test.ts`で検出し、未指定・未登録のformは`unregisteredFormCommand`で通常配置のフォームとして解析する）。Appの`formCommand`／`acknowledgeForm`は現在対象を`FormCommandContext`にまとめて渡すだけである。`validateDrafts`は共通のまま候補Projectへ順に適用して全体検証する。確定は`submitForm`→`edit`、成功時は各adapterの固有確定→DraftGuardへ戻す。通常数値は既存の`commitNumber`と`acceptField`を通し、別のdirty台帳やProject所有者を作らない。

| フォーム      | 現在の入力・描画                                    | 解析・確定の所在                                                               |
| ------------- | --------------------------------------------------- | ------------------------------------------------------------------------------ |
| 塗りと枠線    | `designer/ShapePaint.svelte`、`pattern-fields.ts`   | `forms/shape-paint.ts`へ入力解析・世代／所有先／配置の照合を移行済み           |
| 枠線一括      | `SelectionOutline.svelte`                           | `forms/selection-outline.ts`の解析・固有reset、`selection-target.ts`の対象照合 |
| 線の一括      | `SelectionLine.svelte`                              | `forms/selection-line.ts`の解析・固有reset、`selection-target.ts`の対象照合    |
| 色の一括      | `SelectionColor.svelte`                             | `forms/selection-color.ts`の解析・固有reset、`selection-target.ts`の対象照合   |
| Symbol配色    | `SymbolColorMode.svelte`                            | `forms/symbol-color-mode.ts`の解析・対象照合                                   |
| 背景画像      | Appの画面設定フォーム                               | `forms/background-image.ts`の解析・対象照合                                    |
| 画像crop      | `designer/ImageCrop.svelte`・`image-crop-fields.ts` | `forms/image-crop.ts`の対象照合・コマンドと既存の数値解析helper                |
| 通常配置      | `InspectorPanel.svelte`・`numeric-properties.ts`    | `forms/object-form.ts`の解析・名前確定と既存Appの`commitNumber`                |
| 画面・Project | Appの左ペイン                                       | `forms/screen-form.ts`／`project-form.ts`の解析・Project名確定                 |

面の図形（塗りと枠線を持つ矩形・楕円・多角形）かどうかの判定は、TypeScriptでは`lib/project.ts`の`isAreaShape`（型は`AreaShape`）、Rustでは`crates/scada-model/src/lib.rs`の`is_area_shape`に集約している。矩形と楕円を個別に見る分岐を増やさず、新しい面の図形はこの関数へ足す。多角形（`polygon`）の頂点の検証（3〜64点、0〜1、外接矩形＝枠、隣り合う同じ点と一直線の拒否）はTSの`validatePolygonPoints`とRustの`validate_polygon_points`が同じ規則・同じ演算順で行い、共通の契約ケースは`examples/polygon-cases.json`（`polygon-contract.test.ts`と`polygon_shares_the_browser_contract`）。描画・外形・当たり判定は`lib/polygon.ts`が担当する。`polygonLocalPoints`が割合の頂点を実寸（u×width, v×height）へ直し、幾何の関数へはこれを通す。`Primitive.svelte`の`<polygon>`（`stroke-linejoin="miter"`・`stroke-miterlimit="4"`）は矩形・楕円と塗り・枠線・状態色・Symbolの単色の処理を共用する。描画の外形は`polygonStrokeBounds`（各辺を±線幅/2ずらした長方形と、比1/sin(θ/2)≦4の角のmiterの先端の和）を`project.ts`の`getLocalBounds`が使い、`strokeOverflowIds`も同じ外形を見る。Designerと機器リンクの当たり判定は`Renderer.svelte`のPolylineの分岐の隣にあり、透明な塗りの`<polygon>`と幅`polygonHitStrokeWidth`（`max(12, 線幅+8)`）の透明な線で形そのものに当たる（矩形・楕円は`getLocalBounds`の矩形のまま）。挿入は`editor/placement-handler.ts`（AddKind `polygon`・`trapezoid`・`diamond`・`arrowTag`）・`PartPalette.svelte`・`designer-actions.ts`の挿入メニュー・`favorites.ts`／`FavoritesDock.svelte`／`ObjectIcon.svelte`。初期形の頂点・名前・アイコンの点は`lib/polygon-presets.ts`の`POLYGON_PRESETS`に集約し、種類の判定は`isPolygonPreset`（初期形を足すときはここだけ増やし、AddKind・favoritesの列挙・メニューを揃える）。多角形と既存の図形で作ったSymbol定義のサンプルは`examples/polygon-symbols.project.json`（ファイルメニュー「多角形の部品サンプルを開く」、`polygon-presets.test.ts`と`polygon_symbol_sample_is_valid`）。頂点の編集の確定は`lib/polygon-frame.ts`の純関数`reframePolygon`だけを通す（実寸の頂点の外接矩形を新しい枠にし、`placementVector`で位置を補正して動かしていない頂点の画面上の位置を保つ。軸ごとに外接矩形が変わらなければ触っていない頂点の割合を残す。拒否は理由を返す）。Inspectorの頂点の欄は`polygonVertexText`（実寸・全桁）で値を出し、`parsePolygonVertexText`が文字の変わっていない行を`{ keep: i }`にして`update`の`polygonVertices`へ渡す。`editor/single-object-handler.ts`が同じ純関数で枠と頂点を置き換え、同じ確定で位置・サイズも変える入力は拒否する。欄の下の理由は`InspectorPanel.svelte`の`checkPolygonVertices`。画面の上の頂点のドラッグ（P2）は`Renderer.svelte`の`vertexDrag`をPolylineと共用し、行き先は`dragPolygonVertex`（画面上の座標で吸着して実寸へ戻す）、ドラッグ中の見た目は`previewPolygonVertex`（今の枠のまま検査しない）、確定はコマンド`move-vertex`（多角形の`point`は今の枠の左上を原点とする実寸）から`polygonVertexMove`→`reframePolygon`を通す。`polygon.test.ts`・`polygon-frame.test.ts`・`polygon-presets.test.ts`・`e2e/polygon.spec.ts`が回帰入口。

面の図形の中の文字（#305）の保存形式は、schemaの`$defs/shapeLabel`（矩形・楕円・多角形の枝から参照）、TSの`ShapeLabel`型（`lib/project.ts`）、読込時の改行の正規化（TSの`lib/text-content.ts`の`normalizeProjectText`、Rustの`normalize_project_text`。種類で分け、画面切替ボタンの文字列の`label`は触らない）が担当する。共通の契約ケースは`examples/shape-label-cases.json`（`shape-label-contract.test.ts`と`shape_label_shares_the_browser_contract`。`shapePatch`で既存のshapeに足し、`expectedText`で正規化の後の文言を確かめる）。
面の図形の文字の描画（#305 L1b）は`lib/Primitive.svelte`が担当する。塗り・枠線の後（同じ配置の中で最後）に、文字の領域（矩形・多角形は枠、楕円は内接矩形）で`MultilineTextPrimitive`を呼び、`<g data-shape-label>`（`pointer-events: none`）で中央に置く。文字色は常に`label.color`（Symbolの単色モード・状態色・`SymbolThumbnail`の上書き色でも変えない）。反転の打ち消しは`lib/rotation.ts`の`labelMirror(object, parent?)`（軸ごとに自身の反転XOR親の反転。`readableChild`は変えない）で、`ObjectPainting.svelte`がSymbolの子に親の反転を合わせて`labelFlip`で渡す（省略時は自身の反転だけ）。省略の全文は`Renderer.svelte`が配置の当たり判定の側に`<title>`で付ける（Symbolの子には付けない）。単体試験は`label-mirror.test.ts`、サンプルは`examples/shape-label.project.json`（`shape-label-contract.test.ts`と`shape_label_sample_is_valid`）、e2eは`e2e/shape-label.spec.ts`。
面の図形の文字の編集（#305 L2）は、既定値と検査を`lib/shape-label.ts`（`SHAPE_LABEL_DEFAULT_STYLE`、文字色の既定`defaultShapeLabelColor`＝有効な単色の塗りを塗りのα×配置の`opacity`でキャンバスの背景（`labelCanvasBackground`。Symbol定義は`#0b1220`）に重ねた色とのWCAGコントラスト比で`#ffffff`／`#0f172a`、それ以外は`canvasColors(背景).newText`。保存契約と同じ検査の`parseShapeLabel`）、コマンドを`lib/editor/single-object-handler.ts`の`update`の`label`（`null`は削除、面の図形以外は拒否、同じ値はno-op）、フォームを`lib/designer/ShapeLabel.svelte`（`data-editor-form="shape-label"`。独立したdraftで、objectフォームの後ろに置く）と`lib/designer/forms/shape-label.ts`（`shapeLabelFormValues`・`shapeLabelCommand`。`designer/form-commands.ts`の登録表経由で、`App.svelte`の送信と一括の事前検証に使う）が担当する。レイヤーの絞込みの検索文字列は`lib/designer/controllers/layer-tree.svelte.ts`の`layerSearchText`に`label.text`を足した。単体試験は`shape-label.test.ts`（既定色・コマンド・フォーム・複製／配列複製／貼付け／JSON・packageの往復）、e2eは`e2e/shape-label-edit.spec.ts`。
面の図形の文字の初期形とフロー図（#305 L3）は、`lib/polygon-presets.ts`の`manualBox`（手入力の箱。頂点(0,0.25),(1,0),(1,1),(0,1)）を、他の多角形の初期形と同じ経路（`AddKind`・`add`・部品パレット・挿入メニュー・お気に入り・アイコン）に載せた。サンプルは`examples/shape-label-flow.project.json`（ファイルメニューの「フロー図のサンプルを開く」。`App.svelte`の`openFlowSample`、Rustは`shape_label_flow_sample_is_valid`、TSは`shape-label.test.ts`）、e2eは`e2e/shape-label-flow.spec.ts`と`e2e/polygon.spec.ts`。論理図の記号（#313 P2）も同じ経路で、`polygon-presets.ts`の`logicAnd`・`logicOr`・`logicNot`（AND は19点、OR は36点の折れ線で近似した円弧。100×100。NOT は三角形で初期の`label`が`NOT`）と、文字つき矩形の初期形`LABELED_RECTANGLE_PRESETS`（`logicSetReset`は`S`と`R`の2行・左揃え、`logicTimer`は`T`。図形は矩形のまま保存形式は変わらない）に集約した。大きさと初期の文字は`presetSize`・`presetInitialLabel`で`placement-handler.ts`が読む。部品パレットは分類「論理・フロー」（`LOGIC_SYMBOL_KINDS`）にこの5つだけを置き、e2eは`e2e/logic-symbols.spec.ts`。論理図のサンプル（#313 P3）は`examples/logic-interlock.project.json`（ファイルメニューの「インターロック図のサンプルを開く」。`App.svelte`の`openInterlockSample`、Rustは`logic_interlock_sample_is_valid`、TSは`logic-interlock.test.ts`）で、条件10・AND2・OR2（うち1つは4入力）・NOT・SR・タイマ・出力の各図形とすべての線が`PLC01.Intlk.…`のbitのタグ（#343）を持ち、線の端はすべて図形へ接続済み。AND・OR・SRの入力は`at`で別々の位置へつなぐ。e2eは`e2e/logic-interlock.spec.ts`（実際のORの凹んだ左辺へ4本を等倍で吸着し、高さ変更で追従、保存・再読込で保つ。条件のタグのGood true／Good false／Badの切替）。サンプルの矢印は両端とも図形へ接続済みで（Issue #306 E2）、`shape-label-flow.spec.ts`が箱のドラッグでの追従と保存・再読込を確かめる。

複数選択の移動欄は`forms/move-form.ts`で解析する。フォームのmarkup・dirty追跡と通常数値の個別確定は既存の所有先に残す。関連検証と未移行の責務は計画の進捗へ記録する。

## 画像と非同期の現行境界

- `AssetStore`は不変原本・hash・URL・leaseを所有する。Appの`collectAssets`は現在ProjectとUndo／Redoから必要なhashを集計する。
- `designer/controllers/image-import.svelte.ts`の`prepareImage`は仮Storeで検証し、対象が現在でも有効な場合だけ最新の共有Storeへ取込む。配置・背景・差し替えの要求条件とchooser intent、read（`@banto/admin-core`の`createRequestOwner`。仮Storeの解放も持たせる）／選択／cropのepoch、busy、scope effectを所有する。Appから必要な現在情報のgetterと操作callbackだけを受け、Project・履歴のコピーを持たない。
- file inputのDOMと同期clickはApp。controllerはintentを記録してchooser callbackを呼ぶ。画像pasteも同じprepareへ接続する。背景fit／opacity・同一hash assetは適用時点、配置viewportはchooser開始時点のコピーを使う。
- 差し替えは配置ID／元asset／選択世代に加え、decode開始時のcrop世代を確認する。既存draft適用とdecode中の変更を区別する。
- `ImagePainting`がcropとcontainの共通描画を担い、`ObjectPainting`経由で編集・ミニマップ・埋込・小窓へ使われる。
- native clipboard取得と、Promise付きClipboardItemのwrite開始はユーザー操作イベントの境界を保つ。controller化で最初のawaitより後へ送らない。

## ブラウザ検証の共通準備

`e2e/helpers/designer.ts`はメニュー・テーマ・左タブと主キャンバスroot、`images.ts`はブラウザでのPNG fixture生成、`project-files.ts`は成功読込とdownload／bytesの取得を所有する。まず画像配置・差し替え・背景の3specで使う。他のspecの一斉置換はしない。

成功読込helperはファイル入力のクリア／再生成とenabled、成功表示、未処理確認なしを待つ。前回の成功メッセージだけで次の読込完了と判定しない。不正ファイル・未適用入力・遅延応答など、失敗や確認自体を検証するケースは明示手順を残す。packageのブラウザ内importはネイティブdecodeと原本復元の確認に使い、一般的なZIP／schemaの網羅検証は既存の単体側で行う。

`playwright.config.ts`で失敗trace・screenshot、CIではHTML reportを出す。workflowは失敗時にtest-results／playwright-reportを7日保持する。待機時間・retry・拒否条件を緩める変更ではない。

ShapePaintの成功後の確定は固有のfield resetを持たないため、既存の共通acknowledgeForm／DraftGuardを維持する。形状やフォームの全体事前検証、数値確定順、フォームごとの履歴は変更しない。

プレビュー等の切替でfitを測る場合は`settleCanvasLayout`でviewportのResizeObserver通知と後続描画フレームを待つ。切替クリックの完了だけでは、補助ペインの伸縮後のfitが確定したとは限らない。

SelectionOutlineの空欄はpatchへ入れず、変更項目が全くない要求は既存モデルで拒否する。有効な同値の再適用はno-op。成功時はadapter内で一回限りのpatch欄を空にしてから、既存の共通draft確定へ戻す。選択の世代・IDsの検証は移行済みフォームだけがselection-targetを使い、未移行フォームは元の経路を維持する。

フォーム境界はfactory委譲を採用する。Appがkindと現在対象のDTOを供給し、候補全体の検証・submit順序・共通draft確定を所有する。adapterは入力名・未指定の意味・対象照合・コマンド生成・成功後の固有resetを所有する。DraftGuardに新しいcallback登録機構は追加しない。

SelectionColorは単色化の明示checkboxと色入力だけを解析する。共有Symbol定義色からの変換を自動化せず、成功後に色と変換checkboxをresetして共通draft確定へ戻す。

通常Object／Screen／Project・移動も既存の入力変換を移動したもので、新しい対象guardや数値規則を追加していない。通常数値の個別確定と全フォーム適用の別経路を維持し、Project／配置名の成功後確定は採用済みモデルの名前をadapterへ渡す。

## クリップボードの現行境界

`designer/controllers/clipboard.svelte.ts`は要求・busy・対象の失効（`@banto/admin-core`の`createRequestOwner`、key `"target"`と`"run"`）と連続paste記録を所有する。Appはnativeイベントと操作対象の判定を行い、同期でcontrollerのactionを呼ぶ。Projectはcopy snapshot／事前検証に必要な現在値のgetterで渡し、履歴・共有AssetStoreの所有と共通edit／draftはAppへ残す。

native payloadの読取、snapshot／lease確保、Promise付きClipboardItemのwrite開始を最初のawaitより前に保つ。画像pasteはimage-import controllerへ委譲し、OS成功後のcut再確認、candidate／leaseの解放は従来の順序を維持する。取消条件の対応表はリファクタリング計画R4bを参照する。

## Projectファイルの現行境界

`designer/controllers/project-files.svelte.ts`は読込要求・候補Store・置換確認・書出しsnapshot・busyと保存基準を所有する。Appは`adopt`でProjectと共有Storeを交換し、旧Store破棄・履歴・画面状態・世代を一括更新する。保存基準は、従来と同じProject代入直後に`adopted`を同期で呼んで確定する。デスクトップ版（`fileService`あり）は開く・保存を host の`project_open`・`project_save`（`src-tauri/src/project.rs`）へ送り、採用した Project の`fileId`を同じ`adopted`で持つ。host の`crates/scada-host/src/project_file.rs`がファイルの選択結果の記憶（`fileId`）・上書き先の判定・一時ファイルからの置換と、raw IPC の枠（`[u32 LE 見出し長][見出しJSON][本体]`）を持ち、保存の権限は`desktop_auth.rs`の`authorize_project_save`（Admin）。試験は`project_file_tests.rs`・`desktop_auth/tests.rs`・`src-tauri/src/project_tests.rs`・`native/project-file.test.ts`・`project-files.svelte.test.ts`。

file inputの接続getter／clear callbackと同期chooserをAppから供給する。保存や新規・置換コマンドはcontrollerへ直接接続し、busy／保存表示等は`$derived`で追従する。書出し後のbaselineは開始時のsnapshotで、実ファイル保存の完了を意味しない。

## レイヤーの現行境界

`designer/LayerTree.svelte`は一覧markupとCSS、`designer/controllers/layer-tree.svelte.ts`は検索・展開・drag・folder操作の状態とeffectを所有する。表示部品へcontrollerの`LayerTreeBindings`を直接渡す。Project・選択・履歴、表示／lockの実処理はAppへ残し、context actionの定義は共通action builderへ渡す。

FolderDialogとfolder ContextActionsはAppのrootに置いたまま、controllerのrequest・menu handleを接続する。元がplain letのoriginはgetterを操作時に直接読む。AppのProject採用は元の位置で`resetPresentation`を呼ぶ。drag解除はscope・mode・activePanel・sidebar表示を追跡し、編集可否flagの変化だけで取消条件を広げない。

## 共通操作の現行境界

`designer/controllers/designer-actions.ts`は状態を持たないaction builder。Appの`$derived`から呼び、toolbar・編集メニュー・右クリックでは同じ編集／clipboard項目を共有する。disabledとラベルは生成時のgetterで追従し、run callback内の選択ID・screen・context座標・originは実行時に読む。生成時の値を閉じ込めない。キーと共有する操作（新規・開く・保存・Undo/Redo・すべて選択・複製・削除・グループ化・解除・選択範囲を表示・ヘルプ）は同ファイルの`commands`（Banto `CommandSpec`、`DesignerCommandId`）に名前・実行・使える条件を一度だけ書き、toolbar・メニューの項目と`designer/controllers/designer-shortcuts.svelte.ts`（R7f、試験`designer-shortcuts.svelte.test.ts`）の`keyCommand`（キーだけの保護を足してdispatcherへ登録）がそこから作る。同controllerはBanto `createShortcutDispatcher`への登録（Appが`designerActions`の生成後に`register`を呼ぶ）、dispatcherに載せない保存キー（Ctrl+S・Shift+Ctrl+S）、ブラウザの予約キー（F1・F2・Ctrl+N／O／S）の既定の停止、ダイアログ・タグ選択・配置のEsc・レイヤーのフォルダが先に取るキーの順を持つ。状態はhostのgetter、保存・配置・名前変更・フォルダ削除などはcallbackで受ける。Appは`<svelte:window onkeydown>`から`handle`を呼ぶだけ。

Appはキー／クリックイベントの受付、現在情報と既存callbackの供給、Project・履歴・draft・共通editを所有する。ファイル・画像・clipboardの操作は同期で各controllerへ渡し、ブラウザのuser activationを維持する。新しいaction registry・非同期wrapper・編集コマンドの分類は追加しない。コマンド分類とhandler分割は次節のR5の境界で進める。

## 編集コマンドの現行境界

`lib/editor/commands.ts`はEditCommand／ObjectPatch等の型と全コマンドの分類を所有する。分類表は全41種類のキーと型ごとの所属を照合し、追加漏れ・誤分類を型エラーにする。`isObjectCommand`は従来と同じ29種類を返す。フォルダー・画像等を含む定義編集の範囲であり、UIの選択図形だけを意味しない。

既存の`lib/editor.ts`は公開入口として型・関数を再exportし、`applyCommand`がmode確認→候補コピー→handler→`finish`の順序を所有する。`finish`の資産整理・検証・同値判定・revision更新は共通のまま。未知コマンドは`unhandledCommand(never)`で拒否し、型を追加して分類・handlerを省くと型検査が失敗する。

| モジュール（`lib/editor/`）                                    | 責務と守る順序                                                                                                    |
| -------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `project-handler.ts`／`symbol-handler.ts`／`screen-handler.ts` | Project名、共有定義、画面の候補変更。mode・コピー・finishは入口へ残す。画面並べ替え端のno-opだけは元Projectへ戻る |
| `object-handler.ts`                                            | 所有先解決、操作の振分けとlock判定の順序。履歴・DOM・通知・元Projectを所有しない                                  |
| `folder-handler.ts`                                            | 構造操作はlock前、所属変更はlockと複数ID照合後。整理と配置編集のguardを混同しない                                 |
| `image-handler.ts`                                             | 配置追加は従来位置、差替え・crop・比率復帰はlock／対象lookup後。資産登録とcropの条件を維持                        |
| `object-state-handler.ts`                                      | 表示・lockのboolean確認とno-op。通常のlock拒否より前に実行し、解除を拒まない                                      |
| `paste-handler.ts`                                             | 原本宣言／Symbol参照の対応付けと新ID。元ProjectそのものではなくIDだけを受け、同じoriginの参照を再利用             |
| `selection-handler.ts`                                         | 複数IDの空／重複／不存在を照合した全選択へ適用。型に合う配置だけを抽出して部分適用しない。等間隔の両端一致はno-op |
| `placement-handler.ts`                                         | 埋込Viewと図形・組込Symbolの配置。定義内拒否、基準色、寸法・中心計算とID発行順を維持                              |
| `single-object-handler.ts`                                     | 対象lookup後の画像委譲・独立Symbol・頂点・複製・重なり順・単体patch。重なり順端のno-opを維持                      |
| `model-helpers.ts`                                             | 既存のID発行・使用数・複製時のID／所属参照付替え・配置中心・資産登録。`newId`／`symbolUsage`の公開入口も維持      |

handlerは候補だけを変更する。表示／lock・等間隔の両端一致・配置／画面順の早期no-opは`unchanged`を返し、入口が元Projectを直返しする。それ以外は共通finishで検証してから内容を比較する。Project形式とUndo単位を変更せず、historyからhandlerへ逆依存を追加しない。

## 編集性能の計測

`apps/banto-scada/scripts/benchmark-editor.mjs`はViteのSSR loaderで現行ドメイン関数を読み込み、100／1,000／5,000配置の編集・履歴・Undo・保存と各処理の独立probeを計測する。ブラウザ描画や入力から表示までの遅延は測らない。実行方法・fixture・解釈・結果は[編集性能の計測](../performance/editor-performance.md)を参照する。通常のunit／E2Eに時間閾値を追加するものではない。

## 幾何グループ（0.22.0）

- `lib/geometric-groups.ts`：所属の意味検証、選択全体の検査・展開、操作単位、bounds・90度回転。UI状態・履歴を持たない。
- `lib/editor/group-handler.ts`：作成／解除／名前／回転／状態／描画順。候補だけを変更し、共通finish・Undoは入口側。
- `lib/editor/group-arrangement.ts`：groupを含む整列・等間隔。子の間隔を保ち単位を移動する。
- `object-handler.ts`：部分指定と内部の書式変更を拒否。`selection-handler.ts`：複製／削除の所属処理。`model-helpers.ts`：画面複製のID対応。
- `clipboard.ts`／`asset-clipboard.ts`／`paste-handler.ts`：明示v3、画像原本・所属・配置ID再採番。旧v1／v2でgroupを受理しない。
- `examples/geometric-group-cases.json`をTS／Rust双方で使用。`geometric-groups.test.ts`は原子性・Undo・幾何・再利用・Proxy・名前と状態の境界。`geometric-group-contract.spec.ts`は実ブラウザの読込・v3コピー・保存／Undoと不正読込保持。

G3でDesignerも接続した。`App.svelte`の選択・キー・mode境界を純粋なgroup単位へ接続し、`layer-tree.ts`／`LayerTree.svelte`が検索可能な1行を表示する。`layer-drag.ts`は全メンバーの所属変更を扱う。`GroupInspector.svelte`と`forms/group-name.ts`は名前の世代・対象・draft・IMEを保護し、共通操作は`designer-actions.ts`のtoolbar／メニュー／右クリックへ置く。`geometric-groups.spec.ts`は両テーマ・F2・IME・Undo後のdraft・使用先・状態・ドラッグ／方向キーを確認する。現在の機能提供段階は[実装状況](../project/implementation-status.md)を参照する。

画面直下のText・表のセル・液位のタグ結合は、タグ一覧の型が`bit`のタグを`project_index`がboolとして読み、`NumericReading::Resolved`の`boolValue`（Goodのときだけ、`numericValue`は`null`）で渡す。`presentNumeric`は`true`／`false`と出し、液位は「値が不正」と同じ欠測にする（[画面直下のbool表示](../design/graphics/screen-bool-display.md)のA6-1）。

型付き読取slotの契約・現在値の非永続化・後続Equipmentとの境界は[初回設計](../design/equipment/typed-read-slots-design.md)を参照。`slots.rs`が機器contextとplan、`projection.rs`が既存Textと共通のmetadata／値検証を所有し、`tests/sdk_projection.rs`で実SDKのloopback投影を確認する。

Equipmentは`lib/equipment.ts`と`crates/scada-model/src/equipment.rs`が保存後の意味検証、`editor/equipment-handler.ts`が原子的な候補編集を担当する。初期UIは`EquipmentLibrary.svelte`、対象世代とFormDataの解釈は`forms/equipment.ts`。共通契約は`examples/equipment-cases.json`、UIの回帰は`e2e/equipment.spec.ts`。機器種別のslotの任意の`write`（段階3の操作O1、ボタンと数値の入力）は、形と値の型をschemaの`$defs/slotWrite`と`equipmentSlot`のslot型ごとの`if`、入力の上下限の順とボタンの値の重複を`equipment.ts`の`validateSlotWrite`／Rustの`validate_slot_write`が見る。共通契約は`examples/operation-cases.json`。編集はslotごとの`SlotWriteEditor.svelte`（O1b）で、入力中の問題と既定値・次のボタンの値は`slot-write-edit.ts`、保存時の検査は`forms/equipment-type.ts`の`slotWriteError`。`EquipmentTypes.svelte`のslotの型の変更では`write`を外す。number slotの任意の`scale`（表示の範囲、#311 F1a）と`write.input.step`は、schemaの`equipmentSlot`、`equipment.ts`の`validateSlotScale`／Rustの`validate_slot_scale`（桁は最短の10進表記の小数部、指数は展開）が見て、編集は`SlotScaleEditor.svelte`、入力の桁の上限は`scale.decimals`を優先（TS `inputDecimals`／host `scale_decimals`）。slotの任意の`label`（表示名）・`description`（説明）・`faceplate`（小窓での表示: `badge`・`text`・`alarm`・`lamp`・`marker`・`hbar`、#311 F3）は、型との組をschemaの`$defs/slotFaceplate`と`equipmentSlot`の`if`、種別をまたぐ規則（印の`on`は同じ種別の`scale`を持つ別のnumber slot、札と制御の形式の文字は1つまで、灯は16まで）を`equipment.ts`の`validateSlotFaceplates`／Rustの`validate_slot_faceplates`が見る。編集は`SlotFaceplateEditor.svelte`、入力中の問題は`slot-write-edit.ts`の`slotFaceplateProblem`、種別をまたぐ規則は保存時の`slotsFaceplateError`。slotの型の変更では`faceplate`を外す。回帰は共通契約の`faceplate:`の行と`e2e/slot-faceplate-editor.spec.ts`。`write.when`（書ける条件、#311 F4a）は、形（slot名、値は真偽か0〜2147483647の整数を1〜16個）をschemaの`$defs/slotWrite`、条件のslotとの組（同じ種別の別のstate slotなら重ならない整数、bool slotなら`[true]`か`[false]`の1つ。自分自身・number・未宣言は拒む）を`equipment.ts`の`validateSlotWriteConditions`／Rustの`validate_slot_write_conditions`が見る。編集は`SlotWriteEditor.svelte`の「書ける条件」（候補は`slot-write-edit.ts`の`writeWhenCandidates`、入力中の問題は`writeWhenProblem`、保存時は`forms/equipment-type.ts`の`slotsWriteWhenError`）。条件のslotの改名・削除・型の変更には追従せず、保存時の検査で拒む。共通契約は`operation-cases.json`の`write.when:`の行。書込みタグの一覧（設計§7、Hubの書き用キーの対象）は`write-tags.ts`が保存済みの割付から作り、割付の一覧表の`WriteTagList.svelte`がコピーとCSVを出す。Hub登録用CSVの`writable`は、その名前を書くslotがあれば`true`（`hub-tag-csv.ts`）。回帰は`slot-write-edit.test.ts`・`write-tags.test.ts`・`e2e/operation-write-editor.spec.ts`。[契約と検証](../design/equipment/equipment-register-design.md)を参照する。計器の値の Symbol（#311 F2a）は保存形式を変えず、サンプル`examples/instrument-faceplate.project.json`（ファイルメニューの「計器のサンプルを開く」。`App.svelte`の`openInstrumentSample`、Rustは`instrument_faceplate_sample_is_valid`、TSは`instrument-faceplate-sample.test.ts`、e2eは`instrument-faceplate-sample.spec.ts`）で、`pv`の数値と機器番号のTextを持つSymbolを計器ごとに置いて使う。サンプルを開いたときのEditorの模擬の初期値（SIM）は`lib/sample-simulation.ts`が持ち、`App.svelte`の`adopt`が採用のたびに`simulationForAdoption`で作り直す（サンプル以外は空。Projectには入れない。回帰は`sample-simulation.test.ts`と同じe2e）。
画面の上から書く W1a（#312、[設計](../design/runtime/screen-write-entry.md) §4.1）: Symbol 定義の中の Text と表のセルの任意の `press: "write"` は、schema の Text の shape・表のセルの `press`（`dependentRequired` で `slotBinding` が要る）、Rust `scada-model/src/lib.rs` と TS `symbol-slots.ts`・`table.ts` の検査が見る（slot が `write` を持つかは配置ごとに Runtime で決め、保存時に確かめない）。共通契約は `examples/symbol-slot-cases.json` の `press write` の行と `table-cases.json` の `press write` の行。編集は `InspectorPanel.svelte` の「押すとその場で書く」（Text。`forms/object-form.ts` が `pressWrite` を `press` の patch にし、表示元が slot 以外なら外す）と `TableCellStates.svelte`（表のセル。`forms/table-cell-states.ts` のセルの下書きの `press`、`table.ts` の `buildTableCells` が slot のあるセルだけ残す）。回帰は `symbol-slots.test.ts`・`table.test.ts` と `e2e/press-write-entry.spec.ts`。

画面の上から書く W1b（#312、[設計](../design/runtime/screen-write-entry.md) §5・§5.5）: 押せる要素の判定・Enter の 2 段・入力欄の初めの文字・印の鍵は `press-write.ts`、配置の上の当たりと枠と印は `PressWriteTargets.svelte`（`Renderer.svelte` の `onpresswrite`・`pressMarks`）、入力の小窓は `designer/PressWriteEntry.svelte`（`PreviewPopups.svelte` の `showPressWrite`、小窓の種類 `write` と押した要素の近くの位置は `preview-popups.ts` の `anchoredPosition`）。入力の検査は操作の行と共通の `operation.ts` の `checkOperationInput`。印は `App.svelte`・`operator/OperatorView.svelte` が持つ。回帰は `press-write.test.ts`・`preview-popups.test.ts` と `e2e/press-write-popup.spec.ts`・`e2e/runtime-mode.spec.ts` の `press write`。

切替スイッチ W2a（#312、[設計](../design/runtime/screen-write-entry.md) §4.2）: 保存の形は schema の `switch` の shape と `project.ts` の `SwitchShape`、検査は Rust `scada-model/src/lib.rs`（Symbol 定義の中だけ・bool か state の slot）と TS `symbol-slots.ts` の `validateSymbolSlots`。共通契約は `examples/switch-cases.json`。描画の判定（等分・点灯・Good でない・仮の表示）は純関数 `switch-shape.ts` の `switchPlan`、描くのは `SwitchPrimitive.svelte`（`Primitive.svelte` の `switchSlot`、`ObjectPainting.svelte` が `symbolEquipmentSlot` で渡す）。点灯の規則は `operation.ts` の `selectedButtonIndex`。編集は `PartPalette.svelte`・`favorites.ts`・`designer-actions.ts`（定義の編集中だけ）、挿入は `editor/placement-handler.ts`、Inspector は `InspectorPanel.svelte`・`forms/object-form.ts`（`switchShape` の patch）・`numeric-properties.ts`、適用は `editor/single-object-handler.ts`。回帰は `switch-shape.test.ts` と `e2e/switch-shape.spec.ts`。

切替スイッチの押下 W2b（#312、[設計](../design/runtime/screen-write-entry.md) §5.2・§5.5）: ボタンごとの当たりは `press-write.ts` の `pressWriteTargets`（`switchPlan` の矩形、`button`・`markKey`）、枠と印は `PressWriteTargets.svelte`、要求の `buttonIndex` は `Renderer.svelte` が足し、`designer/PreviewWindow.svelte` が押すたびに `designer/PressWriteEntry.svelte` を作り直す（`buttonIndex` があると選択を出さずに確認から始める）。回帰は `press-write.test.ts` の `switch`、`e2e/switch-shape.spec.ts` の `pressing a switch button`、`e2e/runtime-mode.spec.ts` の `W2b`。

画面直下の表のセルの機器の slot W3a（#312、[設計](../design/runtime/screen-write-entry.md) §4.3）: 保存の形は schema の表のセルの `equipmentSlot`（`format`・`press`・`stateColors` は `dependentSchemas` で `slotBinding` か `equipmentSlot` が要る）と `project.ts` の `TableCell`。検査は Rust `scada-model/src/lib.rs`（Symbol 定義の中で拒む）・`equipment.rs` の `validate_table_equipment_slots`（機器・種別の slot・状態の色の型）と TS `symbol-slots.ts`・`equipment.ts` の `validateTableEquipmentSlots`・`table.ts`。共通契約は `examples/table-cases.json` の `equipment slot` の行。表示は `ObjectPainting.svelte` が画面の表に渡す `resolveTableEquipmentSlot`（`symbol-slots.ts`）と `table-cell-slot.ts` の `tableCellSlotView`。使用先は `equipment.ts` の `equipmentUsages`・`tableUsesEquipment`（`EquipmentLibrary.svelte`・`edit-view.svelte.ts` の `openSymbolUsage`）、コピーの拒否は `clipboard.ts`。編集は `TableCellStates.svelte`（「機器」「slot」「押すとその場で書く」）と `forms/table-cell-states.ts`（セルの下書きの `equipmentId`・`slotName`・`press`・`slotStateColors`）、`table.ts` の `buildTableCells`。回帰は `table.test.ts` と `e2e/equipment-slot-cell.spec.ts`。

画面直下の表のセルの押下 W3b（#312、[設計](../design/runtime/screen-write-entry.md) §4.3・§5.3）: 押せるセルは `press-write.ts` の `screenTablePressTargets`（`equipment` に機器、`cell` に行・列）、枠と印は `PressWriteTargets.svelte`（`definition` 無しで表の配置のローカル座標）、要求は `Renderer.svelte` の `tablePressTargets` が配置に `cell` を足して作り、`designer/PreviewPopups.svelte` の `showPressWrite`（操作の host の無い窓では何もしない）から `designer/PressWriteEntry.svelte`。`cell` は `operation-faceplate.ts` の `OperationPlacement`・`operation.ts` の `buildOperationRequest` で要求に入り、入力の小数桁は `inputDecimals`（`scale.decimals`、無ければセルの `format.decimals`）。照合は host `scada-host/src/operation_write/resolve.rs` の `placement_matches`・`table_cell`・`cell_decimals`（`CellRef`）と模擬 `operation-simulation.ts` の `resolveWrite`。サンプルは `examples/instrument-faceplate.project.json` の設定値の表。回帰は `press-write.test.ts` の `screen table cells`、host の `operation_write::tests`・`flow_tests` の `table_cell`・`cell_that`、`e2e/table-cell-press.spec.ts`。

選んで一括 W4a（#312、[設計](../design/runtime/screen-write-entry.md) §6）: 保存の形は schema の表の `select`・`actions`（`dependentRequired` で組）と `project.ts` の `TableShape`・`TableAction`。検査は Rust `scada-model/src/lib.rs` の `validate_table_select` と TS `table.ts` の `validateTableSelect`（`validateTableShape` の `inSymbol`）。共通契約は `examples/table-cases.json` の `row select`・`batch action` の行。Inspector の欄は W4b（次の段落）。host は `scada-host/src/operation_write/batch.rs` の `operation_write_batch`（`check_batch_shape`・`resolve_batch`・`BatchControl` の取消と進み具合・止める条件 `stops`）が行ごとに `operation_write.rs` の `write_row`（`BatchRow` で受け付けた利用者・フェーズを照合）を呼ぶ。表の行の機器は `resolve.rs` の `table_row_equipment`・`resolve_target_for`、端末の保持は `operation_db.rs` の `begin_batch`・`BatchSlot`・`begin_in`・`until_interval`、Project の版の照合は `OperationEnv::project_changed`。理由の文は `operation.ts` の `batch_aborted`・`batch_cancelled`。回帰は `table.test.ts` の `W4a` と host の `operation_write::flow_tests::batch_flow_tests`。

選んで一括 W4b（#312、[設計](../design/runtime/screen-write-entry.md) §6）: 編集の欄は `designer/TableBatchFields.svelte`（`InspectorPanel.svelte` の画面直下の表だけ）と `forms/table-batch.ts`（hidden の入力 `tableBatch` の下書き、`parseTableBatch`・選択の列の選択肢と選べない理由 `tableBatchColumnOptions`・slot の候補 `tableBatchSlotOptions`）。初期値は `numeric-properties.ts` の `tableBatchValues`、適用は `forms/object-form.ts`。描画は `TablePrimitive.svelte`（選択の列のチェックの箱 `data-table-select-box`、一括のボタン `data-table-action`）と `table.ts` の `tableActionBand`・`tableGridHeight`・`tableActionBoxes`・`tableSelectableRows`（`tableCellBoxes` は帯を除いた高さで格子を割るので、`press-write.ts` の押せるセルの枠も揃う）。サンプルは `examples/instrument-faceplate.project.json` の計器のモードの表。回帰は `designer/forms/table-batch.test.ts` と `e2e/table-batch-editor.spec.ts`。

選んで一括 W4c（#312、[設計](../design/runtime/screen-write-entry.md) §6「W4c の実装で決めたこと」）: Tauri のコマンドは `src-tauri/src/operation_batch.rs`（`operation_write_batch`・`operation_write_batch_cancel`、進み具合のイベント `scada:operation-batch-progress` を呼んだ webview へ）。書込みの文脈は単発と共通の `operation.rs` の `write_context`、実行中の一括の `BatchControl` は `OperationState`（`keep_batch`・`release_batch`・`cancel_batch`）。TS の要求の組み立てと呼び出しの層は `lib/operation-batch.ts`（`buildBatchPlan`・`batchRowValue`・`tableRowEquipment`、`BatchHost`・`createBatchHost`・`parseBatchProgress`）、Editor の模擬の一括は `operation-simulation.ts` の `simulateBatch`・`resolveSimulatedBatch`・`createSimulatedBatchHost`（`simulateWrite` の `batchRow`）。回帰は `operation-batch.test.ts` と src-tauri の `operation_tests.rs`（`a_runtime_batch_…`・`a_batch_against_…`・`an_empty_batch_…`）・`mode_tests.rs`（Runtime だけの一覧）。画面の操作は W4d。

選んで一括 W4d（#312、[設計](../design/runtime/screen-write-entry.md) §6「W4d の実装で決めたこと」）: 選択・確認の小窓の行の状態は `lib/table-batch-run.ts`（`toggleTableRow`・`allTableRows`・`tableSelectBoxes`・`plannedRows`・`applyBatchProgress`・`applyBatchResult`・`batchRowText`・`batchSummaryText`）。表の上の当たりは `lib/TableBatchTargets.svelte`（Renderer が `tableSelections`・`ontableselect`・`ontableaction` を受けたときだけ）、確認の小窓は `designer/TableBatchDialog.svelte`（`PreviewPopups.showTableBatch`）。一括の host は `OperationHost.batch`（Runtime は `RuntimeShell` が `createBatchHost`、Editor は `App.svelte` が単発と同じ門の `createSimulatedBatchHost`）。選択は `App.svelte`・`OperatorView.svelte` が画面ごとに持つ。回帰は `table-batch-run.test.ts`（未送信と結果不明の区別、`markBatchUnsent`）・`operation-batch.test.ts`（同じ webview で準備中から 2 つ目を IPC に送らない・準備中の取消・購読の失敗は `BatchNotSentError`）と e2e `table-batch-press.spec.ts`。取消は呼んだ webview の一括にだけ効く（`BatchControl::owned_by`・`BatchKeeper::cancel_owned`、`batch_flow_tests.rs`）。

[機器とSymbolの関連付け](../design/equipment/equipment-symbol-association.md)は`equipmentUsages()`が非永続の全画面参照索引を生成し、同じ意味検証をTS／Rustで実行する。`single-object-handler.ts`と既存objectフォームが関連付け、`equipment-handler.ts`が使用中削除拒否、`clipboard.ts`が機器移入の明示拒否を担当。`e2e/equipment-association.spec.ts`と共通`equipment-reference-cases.json`で検証する。

共有Symbolの読取宣言は`project.ts`と共通schema、意味検証・機器contextの取得前状態解決は`lib/symbol-slots.ts`が担当する。`symbol-handler.ts`は宣言＋Textの原子的追加、既存objectフォームは宣言選択、`ObjectPainting`／`Primitive`は値を代用しない描画を担当する。`EquipmentContext`はメイン／minimap／埋込／小窓へ明示伝搬し、global stateを作らない。共通`symbol-slot-cases.json`、`symbol-slots.test.ts`、`e2e/symbol-slots.spec.ts`で確認する。[実装範囲](../design/equipment/symbol-read-slots.md)を参照する。

読取DTOの構造は`crates/scada-runtime/schema/read-slot-view.schema.json`、TSの受入・plan照合・世代／frame所有は`lib/read-slot-session.ts`が担当する。`equipmentReadContext()`がcurrentProjectと返却frameを表示contextへ接続し、`symbol-slots.ts`が保存設定を優先して解決する。`TextPrimitive`はQuality・由来の文字／属性を描画し（SIMの札・前置きは出さない）、接続やQuality判定を所有しない。共通`read-slot-view-cases.json`とRustの実投影、`read-slot-session.test.ts`、`e2e/read-slot-session.spec.ts`で確認する。[受入契約](../design/equipment/read-slot-presentation.md)を参照する。

Symbol宣言のCRUDは`editor/symbol-handler.ts`、全Text参照の導出は`symbolSlotUsages()`。`designer/SymbolSlots.svelte`は左の宣言UIと使用保護の説明、`forms/symbol-slot.ts`は世代・定義・元のslot名を照合し、成功した追加フォームだけ初期化する。既存`add-symbol-readout`は宣言行からの操作では存在を再確認する。`symbol-slot-editing.test.ts`／`e2e/symbol-slot-editing.spec.ts`で検証する。[編集契約](../design/equipment/symbol-slot-editing.md)を参照する。

読取表示結果の判別共用体・欠測文言・SIM判定・boolのtrue／false／unknownへの純粋な変換は`lib/slot-presentation.ts`が担当する。Goodだけに型付きvalueを持たせる。`read-slot-session.ts`は所有コピーを返し、`TextPrimitive`はinvalid理由も表示する。`slot-presentation.test.ts`と既存session／ブラウザ検証で確認する。[動的配色への前段と残り](../design/equipment/bool-slot-state.md)を参照する。

機器種別のslotの状態の定義（`boolDisplay`・`stateDisplay`・`allowUnassigned`）による文字と色の純粋な評価は`lib/slot-state.ts`の`evaluateSlotState`が担当する。入力は`SlotPresentation`で、Good以外・整数でない値・型の不一致は不明、許可された未割付はfalse／該当なしとする。`slot-state.test.ts`で確認する。表示への接続（A3a、[フロー図の差分 §5.2](../design/editor/flow-diagram-gap-2026-11-12.md)）: `ObjectPainting`がSymbol内のslot結合Textごとに`symbolEquipmentSlot`（`lib/symbol-slots.ts`、宣言と同じ型の機器種別slot）と`definedSlotState`で評価し、`Primitive`は既知の状態だけ定義の文字に置き換える（SIMは前置しない）。不明は読取の文字（理由）のまま。`e2e/slot-state-display.spec.ts`（モックの読取）で確認する。色の追従（A3b）は次の段落。

「状態の色に従う」指定はTextの`stateColors`（取得不能の色だけ）として`project.ts`と共通schemaに保存し、`symbol-slots.ts`／Rustの意味検証でbool／state宣言（`equipment.ts`の`isStateSlotType`）へ制限する。色は`state-color.ts`の`stateTextColor`が`symbolEquipmentSlot`と`evaluateSlotState`で決め（既知で色あり→その色、既知で色なし→通常の色、不明→取得不能の色）、`ObjectPainting`／`SymbolThumbnail`が`resolveStateColor`の結果を`Primitive`の`stateColor`へ渡す。`StateTextColor.svelte`と`forms/state-text-color.ts`が独立した編集フォームを持つ。`object-form.ts`は静的／number変更時の同時解除、Appのdraft事前検証は二重入力の競合拒否を担当する。`state-text-color.test.ts`・`state-color.test.ts`・`e2e/state-text-color.spec.ts`・`e2e/slot-state-color.spec.ts`が回帰入口。[提供範囲と検証](../design/graphics/bool-text-colors.md)を参照する。

数値の書式はTextの`format`（`project.ts`の`NumericFormat`、共通schemaの`$defs.numericFormat`）として保存し、表示は`tag-presentation.ts`の`formatNumber`（タグ）・`formatSlotText`（number slot）を`Primitive`が使う。編集は`NumericFormat.svelte`と`forms/numeric-format.ts`、結合を外したときの同時解除は`editor/single-object-handler.ts`。`numeric-format.test.ts`・`examples/numeric-format-cases.json`・`e2e/numeric-format.spec.ts`が回帰入口。[仕様](../design/graphics/numeric-format.md)を参照する。

画面直下のTextのbool表示は、タグ結合を持つTextの`boolDisplay`（`project.ts`の`TextBoolDisplay`、共通schemaの`$defs.textBoolDisplay`。`format`・`slotBinding`・`stateColors`・`equipmentProperty`との併用と`binding`なしはschemaで拒否）として保存する。評価は`screen-bool-display.ts`の`presentScreenBool`が`NumericReading`をboolの`SlotPresentation`へ変えて`evaluateSlotState`・`slotStateText`に渡し、`Primitive`が文字と色（`stateColor`の次、配置の単色より優先）に使う。Goodのbool以外は読取の理由の文字と`unknownColor`。編集は`BoolDisplay.svelte`と`forms/bool-display.ts`、タグを外したときの同時解除と`format`との排他は`editor/single-object-handler.ts`。`screen-bool-display.test.ts`・`examples/screen-bool-display-cases.json`（TS／Rust共通）・`e2e/screen-bool-display.spec.ts`が回帰入口。[仕様](../design/graphics/screen-bool-display.md)のA6-2を参照する。

反転は配置の`flipX`／`flipY`（`project.ts`の`BaseObject`、共通schemaの各配置定義。Textは拒否）。変換は`rotation.ts`（`placementVector`・`objectToWorld`・`rotationTransform`・`readableChild`）に集め、Rustの`connections.rs`の`world()`も同じ順序で鏡映する。画面上の反転は`flip.ts`の`flipPlacements`をコマンド`flip`（`selection-handler.ts`）から、保存値の直接編集は`update`の`flipX`／`flipY`から使う。UIは`designer-actions.ts`の「回転」グループの`menuOnly`の項目（編集メニュー・右クリックに出し、1440pxのツールバーを1行に保つためツールバーには出さない。`EditToolbar.svelte`が除く）とInspectorの切替。`flip.test.ts`・`examples/flip-cases.json`・`e2e/flip.spec.ts`が回帰入口。[仕様](../design/editor/object-flip-design.md)を参照する。

配管の矢印（`arrow`: none／start／end／both）の検査と矢印の多角形は`lib/line-arrow.ts`（`parseLineArrow`・`arrowHeads`・`arrowSize`）が担当し、`Primitive`の描画、`project.ts`の`getLayoutBounds`、Inspector・一括変更フォームと`editor`の検査が使う。`line-arrow.test.ts`・`examples/line-arrow-cases.json`・`e2e/line-arrow.spec.ts`が回帰入口。

配管の分岐の点（T 字・3 本以上の端点の集まり）は保存せず、`lib/line-junction.ts`（`worldLines`・`SegmentIndex`・`lineJunctions`・`screenJunctions`）が画面直下の表示中の Polyline の world 座標から描画時に計算する。`Renderer`（Symbol 定義では計算しない）・`ScreenPainting`・`ScreenView`が`$derived`で求め、`LineJunctionDots.svelte`を各配置の`<g>`の直後に置く。選択・外接矩形には含めない。`line-junction.test.ts`・`e2e/line-junction.spec.ts`が回帰入口。[仕様](../design/graphics/line-junction.md)を参照する。

配管の交差のまたぎは、画面の任意の`lineHops`（`"arc" | "cut"`。schema・`project.ts`の`Screen`と`LineHopStyle`、画面設定の「交差のまたぎ」の選択→`update-screen`）があるときだけ、`lib/line-hop.ts`（`lineHopSpans`・`hopSide`・`hopPath`・`screenHopPaths`）が`worldLines`と`SegmentIndex.alongSegment`で描画時に計算する。`Renderer`・`ScreenPainting`・`ScreenView`が`$derived`で求め、`ObjectPainting`→`Primitive`の`hopPath`で`<polyline>`を`<path data-line-hop>`（ローカル座標の直線＋円弧。`"cut"`では弧を描かず、またがれる線だけ`kind: "gap"`の区間を`L`→`M`で途切れさせる）に置き換える。保存のpoints・選択・外接矩形は変えない。`line-hop.test.ts`・`examples/line-hop-cases.json`（Rustの`line_hops_share_the_browser_contract`と共通）・`e2e/line-hop.spec.ts`が回帰入口。[仕様](../design/graphics/line-hop.md)を参照する。

液位は配置の`shape`の`level`（`project.ts`の`LevelShape`、共通schemaの`primitive.shape`）。表示は`level.ts`の`levelFromReading`・`levelFromSlot`・`levelFillRect`を`Primitive`が使い、Symbol内では`ObjectPainting`がslotの解決結果を渡す。Textと液位の結合の取り出しは`shape-bindings.ts`（参照一覧・一括置換・slotの使用箇所・状態一覧が使う）。下限・上限の検査は`validateLevelShape`とRustの`Project::from_json`。編集は`forms/object-form.ts`・`numeric-properties.ts`・`editor/single-object-handler.ts`の`level`。`level.test.ts`・`examples/level-cases.json`・`e2e/level.spec.ts`が回帰入口。[仕様](../design/graphics/level.md)を参照する。

表は配置の`shape`の`table`（`project.ts`の`TableShape`・`TableCell`、共通schemaの`primitive.shape`）。セルの形と比・文字・色の検査、入力欄（タブ区切り）との変換、セルの位置は`table.ts`、描画は`TablePrimitive.svelte`（`Primitive`から呼ぶ）。行・列とセルの形の一致はRustの`Project::from_json`も検査する。編集は`forms/object-form.ts`・`numeric-properties.ts`・`editor/single-object-handler.ts`の`table`、Inspectorの入力欄のTabは`InspectorPanel.svelte`の`tableAreaKey`。画面の表のセルのタグ結合（`TableCell.binding`・`format`）は、入力欄の変換（`parseTableTags`・`parseTableFormats`・`formatTableTags`・`formatTableFormats`）と結合の列挙（`tableCellBindings`）を`table.ts`、値の表示（`presentNumeric`）を`TablePrimitive.svelte`（`Primitive`から`readings`を受け取る）が持つ。図形が読むタグの配列は`shape-bindings.ts`の`shapeTagBindings`で、参照一覧・一括置換・レイヤー検索・貼り付けが使う。Rustは`Project::text_bindings`が表のセルの結合も返し、Symbol定義内のセルのタグとタグもslotもないセルの書式を`Project::from_json`で拒否する。Symbol定義内の表のセルのslot結合（`TableCell.slotBinding`・`stateColors`）は、入力欄の変換（`parseTableSlots`・`formatTableSlots`・`formatTableUnknownColors`、`buildTableCells`の`TableSlotGrids`）を`table.ts`、宣言済みslotとbool・stateの検査を`symbol-slots.ts`の`validateSymbolSlots`（Rustは`Project::from_json`）、セルの表示の解決（状態の文字・色・書式）を`table-cell-slot.ts`の`tableCellSlotView`（色の規則は`state-color.ts`の`slotStateColor`をTextと共有）が持ち、`ObjectPainting.svelte`がSymbol配置ごとのslotの解決関数を`Primitive`経由で`TablePrimitive`へ渡す。図形が読むslotの配列は`shape-bindings.ts`の`shapeSlotNames`で、slotの使用箇所（`symbolSlotUsages`）・状態一覧（`slot-status-summary.ts`）が使う。画面の表のセルの bool 表示と状態の色の使い先（`TableCell.boolDisplay`・`stateTarget`、#303 第1段）は、形をschemaの表のセル、`binding`・`format`・`stateTarget`の組み合わせを`table.ts`の`validateTableShape`（Rustは`Project::from_json`）、Symbol定義内での拒否を`project.ts`、セル1つの文字・文字色・塗り・属性の解決を`table-cell-slot.ts`の`tableCellView`（bool は`screen-bool-display.ts`の`presentScreenBool`をTextと共有）が持ち、`TablePrimitive.svelte`はその結果を描くだけにする。Inspectorの「セルの状態表示」（第2段）は`designer/TableCellStates.svelte`（選んだセルの欄だけを実の入力として作り、全セルの下書きは hidden の入力 1 つの JSON に持つ。bool の欄は Text と共有の`BoolDisplayFields.svelte`）、選択肢・初期値・下書きの JSON・読取を`designer/forms/table-cell-states.ts`、タグを外したセル・取得不能の色を消したセルの値の除去と書式との同時指定の拒否を`buildTableCells`が持つ。`table.test.ts`・`examples/table-cases.json`・`e2e/table.spec.ts`が回帰入口。[仕様](../design/graphics/table.md)を参照する。

画面切替ボタンは画面の`objects`の独立の配置`navButton`（`project.ts`の`NavButtonShape`・`NavTarget`、共通schemaの`$defs.navButtonInstance`・`navTarget`）。行き先の画面の存在はRustの`validate_nav_buttons`とTSの`parseProject`、Inspectorの内容は`nav-button.ts`の`validateNavButtonShape`が検査する。強調・色・押せるかは`nav-button.ts`の純関数、描画は`NavButtonPainting.svelte`（`ObjectPainting`から呼ぶ）。プレビューで押す入口は`Renderer.svelte`の`navLink`→`onnavigate`（`CanvasWorkspace`経由で`App`の`openScreen`。行き先`alarmList`は`openAlarmList`、運転表示では`OperatorView`の`onopenalarms`）。追加は`editor/placement-handler.ts`、編集は`forms/object-form.ts`・`numeric-properties.ts`・`editor/single-object-handler.ts`の`navButton`、画面の削除の保護は`editor/screen-handler.ts`、コピーで行き先を控える`navTargets`は`clipboard.ts`、貼付けで戻す・外すのは`editor/paste-handler.ts`。`nav-button.test.ts`・`examples/nav-button-cases.json`・`e2e/nav-button.spec.ts`が回帰入口。[仕様](../design/graphics/nav-button.md)を参照する。
運転表示の枠は Project 直下の任意の`operatorFrame`（`project.ts`の`OperatorFrame`、schemaの`properties.operatorFrame`）。検査はRustの`validate_operator_frame`とTSの`parseProject`（`operator-frame.ts`の`validateOperatorFrame`）、空欄を外す`normalizeOperatorFrame`・行き先にできない画面の`frameScreenIds`・削除の拒否の`operatorFrameRole`も`operator-frame.ts`。編集は`set-operator-frame`（`editor/project-handler.ts`）、設定UIは`App.svelte`の作業タブ「プロジェクト設定」（`[data-work-screen="project-settings"]`）の「運転表示の設定」フォーム（`forms/operator-frame-form.ts`）、画面の削除の保護は`editor/screen-handler.ts`、画面切替ボタンの行き先の除外は`nav-button.ts`・`InspectorPanel.svelte`・`editor/paste-handler.ts`。`operator-frame.test.ts`・`examples/operator-frame-cases.json`・`e2e/operator-frame.spec.ts`が回帰入口。運転表示は`operator/OperatorView.svelte`（入口は`App.svelte`の表示確認ツールバー「運転表示」。開閉・開始画面・閉じたときの入口ボタンへのフォーカスは`designer/controllers/runtime-windows.svelte.ts`の`openOperatorView`・`closeOperatorView`・`closeStaleOperatorView`（R7e1、試験`runtime-windows.svelte.test.ts`））。履歴は`operator/operator-history.ts`、枠の配置と開始画面は`operator/operator-layout.ts`（試験`operator/operator-view.test.ts`）。ヘッダー・フッター・主画面を別の`Renderer`で描き、`Renderer`の`onnavigate`（`NavTarget`）・`currentScreenId`・`navHistory`と`nav-button.ts`の`navButtonAction`で移動・強調・戻る/進むの可否を決める。`e2e/operator-view.spec.ts`が回帰入口。トレンドの履歴の窓は`designer/controllers/recording-trend-windows.svelte.ts`の`openTrendHistory`を`OperatorView`の`onopentrend`へ渡し、`HistoryWorkspace`は運転表示の間だけ`overlay`の snippet として運転表示の中に描く（`e2e/saved-trend-history.spec.ts`の運転表示の試験）。[仕様](../design/graphics/operator-frame.md)を参照する。

時計は配置の`shape`の`clock`（`project.ts`の`ClockShape`、共通schemaの`primitive.shape`）。書式は純関数`clock-format.ts`の`formatClock`（`Date`か epoch ms を引数に受ける）、保存の検査は`validateClockShape`とschema。描画は`ClockPrimitive.svelte`（`Primitive`から呼び、文字は`TextPrimitive`に渡す）、1秒ごとの更新は購読者がいる間だけ動く共有タイマー`clock-ticker.svelte.ts`。追加は`editor/placement-handler.ts`、編集は`forms/object-form.ts`・`numeric-properties.ts`・`editor/single-object-handler.ts`の`clock`、反転不可は`flip.ts`・`rotation.ts`の`readableChild`。`clock-format.test.ts`・`examples/clock-cases.json`（Rust `shared_clock_contract`と共通）・`e2e/clock.spec.ts`が回帰入口。[仕様](../design/graphics/clock.md)を参照する。

組込部品（ポンプ・バルブと、フロー図用のブロワー・槽・塔・サイクロン・熱交換器・撹拌機・コンベヤ・スクリュー・モーター）は`lib/symbol-library.json`のSymbol定義（Polylineだけ、接続口は配置枠の辺の中央に置く）。一覧・名前・検索語・型`BuiltinTemplate`は`builtin-symbols.ts`に集め、部品パレット・お気に入り（`favorites.ts`）・挿入メニュー（`designer-actions.ts`）・配置（`placement-handler.ts`の`add-symbol`。配置枠は定義の幅・高さ）が使う。部品を足すときはJSONと`builtin-symbols.ts`の検索語だけを変える。`builtin-symbols.test.ts`・`e2e/builtin-parts.spec.ts`が回帰入口。

図面外の読取状態は`lib/slot-status-summary.ts`が現在の可視配置経路・使用roleを収集し、既存resolverへ状態解決を委譲する。`SlotReadStatus.svelte`は件数・20件ページング・開閉のみを所有し、Appと`PreviewWindow`が描画と同じcontextを渡す。表示プレビュー（`alert`）では取得不能が1件以上で要約行を警告色とアイコンにし、全件なら「この画面の値はすべて取得できていません」と文で出す（編集中は中立のまま）。品質の語は`slot-presentation.ts`・`tag-presentation.ts`で「更新停止」「不良」に揃える。`slot-status-summary.test.ts`、`e2e/slot-status-summary.spec.ts`、既存の同一mount検証で確認する。[範囲と後続](../design/equipment/slot-status-summary.md)を参照する。

`studio.css`は取得状態一覧がある画面に限り図面タイトルを通常配置へ戻し、一覧との重なりを防ぐ。状態一覧のブラウザ検証で、折畳み時／展開時にタイトル・一覧・canvasが重ならないことを確認する。

状態色追従は`lib/state-color.ts`が参照・塗り条件の検証と色解決（配色元Textと同じ規則。無効な配色元は`UNRESOLVED_STATE_COLOR`）、`designer/StateColor.svelte`と`forms/state-color.ts`が編集入力を担当する。`Primitive.svelte`は動的な塗り／線と静的枠線を分離する。`model-helpers.ts`の`remapStateColor`を定義複製・複数選択複製が共用する。`state-color.test.ts`、共通`examples/state-color-cases.json`、`e2e/state-color.spec.ts`と同一mount読取試験が回帰入口。画面直下の追従は同じファイルの`stateColorSources`／`resolveScreenStateColor`（`ObjectPainting.svelte`の`screenObjects`で解決。配色元は`boolDisplay`付きText）で、`screen-state-color.test.ts`と`e2e/screen-state-color.spec.ts`が回帰入口。[契約](../design/equipment/state-color-following.md)。

状態の点滅（#310）は状態の行（`equipment.ts`の`SlotStateLabel`、schemaの`$defs/slotStateLabel`と`slotStateDisplay`の行）の`blink`・`blinkColor`。既知の状態への載せ替えは`slot-state.ts`の`evaluateSlotState`（`blink`）、色と点滅の組の解決は`state-color.ts`の`StatePaint`（`slotStatePaint`・`stateTextPaint`・`resolveStatePaint`・`resolveScreenStatePaint`。従来の`*Color`は色だけ）、画面直下の bool は`screen-bool-display.ts`の`presentScreenBool`の`blink`、表のセルは`table-cell-slot.ts`の`tableCellView`の`blink`、分岐の点は`line-junction.ts`の`WorldLine`・`LineJunction`の`blink`。描画は`state-blink.ts`（消灯側の色`blinkOffColor`、要素に付ける attachment`stateBlink`、端末で 1 つの拍＝`animationstart`で開始時刻を 0 に揃える`syncBlinkPhase`）と`state-blink.css`（keyframes、編集モードの`[data-blink-still]`・動きを減らす設定の枠の印、印刷）で、`Primitive`・`TextPrimitive`・`TablePrimitive`・`LineJunctionDots`が使う。`ObjectPainting`は`resolveStatePaint`／`resolveScreenStatePaint`を`Primitive`の`stateColor`・`stateColorBlink`へ渡し、`Renderer`は`blinkStill`（`editable`とは別。編集画面の本体は`CanvasWorkspace`が`editable`を、ミニマップは App が編集モードのとき渡す）のとき`data-blink-still`を付ける。警報の小札（`AlarmBadgePainting`）・未確認の下線も同じ拍を使う。編集欄は機器種別の`designer/SlotDisplayEditor.svelte`（選択の変換と行の検査は`slot-display-edit.ts`の`blinkMode`・`blinkPatch`・`labelProblem`）と、Text・表のセル共有の`designer/BoolDisplayFields.svelte`（初期値は`forms/bool-display.ts`の`blinkFieldValues`、読取は`parseBoolDisplay`。欄の無いときは保存済みの点滅を保つ）。`state-blink.test.ts`・`examples/state-blink-cases.json`（Rust `shared_state_blink_contract`と共通）・`slot-display-edit.test.ts`・`screen-bool-display.test.ts`・`e2e/state-blink.spec.ts`・`e2e/state-blink-edit.spec.ts`が回帰入口。[仕様](../design/graphics/bool-text-colors.md#点滅310)。
図形・線が bit のタグと色を直接持つ保存形式（#343 B1）は、矩形・楕円・多角形・Polylineの`shape.binding`（既存の`$defs/tagBinding`）と`shape.boolColor`（`$defs/boolColor`・`$defs/boolColorState`。`blink`・`blinkColor`の規則は`slotStateLabel`と同じ）。`binding`と`boolColor`は両方あるか両方ないか、`stateColor`とは同時に持てない（schemaの`dependentRequired`・`not`）。意味検証は面の図形が有効な単色塗りのときだけ（`state-color.ts`の`supportsStateColor`と同じ条件）、Symbol定義内の拒否、`unknownColor`と真・偽の色の一致（大文字小文字を区別しない）の拒否をTSの`lib/bool-color.ts`の`validateBoolColors`（`project.ts`の`parseProject`から呼ぶ）とRustの`Project::from_json`が同じ理由で行う。参照一覧・一括置換・レイヤー検索・貼り付けは`shape-bindings.ts`の`shapeTagBindings`、Rustは`Project::text_bindings`が図形の`binding`を返す。共通の契約ケースは`examples/shape-bit-color-cases.json`（`shape-bit-color-contract.test.ts`と`shape_bit_color_shares_the_browser_contract`）。Inspector（B3）・参照一覧・サンプル（B4）はまだない。[設計](../design/graphics/shape-bit-color.md)。

図形・線の bit の色の描画（#343 B2）は、`bool-color-paint.ts`の`resolveBoolColorPaint`（`presentScreenBool`でtrue／falseの色と`blink`、Good以外・読取なしは`unknownColor`・点滅なし・`unavailable`＝理由の文と`unknownMarkColor`の印の色）を、画面直下の`state-color.ts`の`resolveScreenStatePaint`が`stateColor`の追従より先に呼ぶ。`ObjectPainting.svelte`・`line-junction.ts`の`worldLines`（分岐の点）が同じ関数を通るので、主画面・埋め込み・小窓・ミニマップ・表示プレビュー・運転表示と分岐の点がそろう。`StatePaint`は`color`・`blink`に`unavailable`を足し、`Primitive.svelte`は`stateColor`・`stateColorBlink`の描画（塗り・線の色と`stateBlink`）をそのまま使い、取得不能のあいだだけ面の外周へ破線の印（`data-bool-color-unknown`・幅2・`6 4`）を重ね、線は`data-bool-color-unknown`を付けて`6 4`の破線にし、端を`butt`にする（矢印は実線）。線には線種・太さ・長さに依らない「!」の印（`data-bool-color-unknown-badge`、経路の長さの中点＝`polylineMidpoint`、回転・反転を打ち消す`uprightBadgeTransform`）も付ける。印は配置の不透明度を掛けないよう`BoolColorBadge.svelte`が描き、画面直下の線を描く`Renderer`・`ScreenView`（埋め込み）・`ScreenPainting`（小窓）が opacity のグループの外、全部の配置と分岐の点の後に描く。取得不能の理由は`Renderer.svelte`が画面直下の配置の`<title>`に`取得不能: 理由`で出し、文字の省略の全文があれば同じ`<title>`の次の行に並べる。`bool-color.test.ts`・`e2e/shape-bit-color.spec.ts`（両テーマ）が回帰入口。

図形・線のタグの色の編集（#343 B3）は、`designer/ShapeBoolColor.svelte`（Inspectorのobjectフォームの後ろ、画面直下の矩形・楕円・多角形・線だけ）と`designer/forms/bool-color.ts`の`boolColorCommand`（`form-commands.ts`の`"bool-color"`）。コマンドはEditorの`tagColor`パッチ（`editor/single-object-handler.ts`、`binding`と`boolColor`を一緒に付け外し）を作る。`stateColor`との排他は`bool-color.ts`と`forms/state-color.ts`の両方で理由つきで拒否する。「タグを選択」の窓は`InspectorPanel.svelte`の`openShapeTagPicker`が`expected: "bool"`で開く（Text・液位は`"number"`）。点滅の欄は`BoolDisplayFields.svelte`の`texts={false}`。文字の見本と既定の文字色は`shape-label.ts`の`boolColorSwatches`・`boolColorLabelColor`（塗りのαは塗りだけ、配置の不透明度は塗りと文字の両方）。参照の一覧・置換の差分の配置の表示名は`binding-references.ts`の`usageLabel`・`usageAccessibleLabel`（種類と順序、面の図形は文字も。面の図形の文字は検索にも入る）。`forms/bool-color.test.ts`・`e2e/shape-bool-color.spec.ts`（両テーマ）が回帰入口。

フロー図のサンプルのタグの色（#343 B4）は、`examples/shape-label-flow.project.json`の工程の箱10個と矢印1本の`binding`・`boolColor`。回帰は`e2e/shape-label-flow-tags.spec.ts`（試験用の読取の注入は`e2e/helpers/read-harness.ts`の`fixtureEntry`。`shape-bit-color.spec.ts`も使う）。

機器の読取詳細は`equipment-read-details.ts`が全採用slotの導出を持ち、機器の小窓の盤面（`faceplate-panel.ts`）が使う（一覧の部品`EquipmentReadDetails.svelte`は2026-12-05に小窓から外して削除）。`symbol-slots.ts`の`resolveEquipmentSlot`をSymbolと共用する。`preview-popups.ts`の`kind + targetId`を画面／機器小窓が共用し、枠・フォーカス・前後順は既存PreviewWindow／PreviewPopupsが担当する。`equipment-read-details.test.ts`・`preview-popups.test.ts`・`e2e/equipment-read-details.spec.ts`（小窓の枠・前後順）・`e2e/read-slot-session.spec.ts`（同じ導出をsessionの遷移ごとに読む）を変更時の入口にする。[詳細](../design/equipment/equipment-read-details.md)。 チューニングの窓（#311 F5a、`PopupKind`の`tuning`）は、機器の小窓の段 9「詳細」（`PreviewWindow`の`ondetail`、盤面の部品の外に置く）からPreviewPopupsの`showTuning`が開き、機器の小窓の配置を引き継ぐ。中身は`designer/TuningWindow.svelte`（左の項目の表・基本／全体のタブ・説明、右の盤面と「閉じる」）で、表の行は`tuning-table.ts`の`equipmentTuningTable`（`equipmentReadDetails`の上に基本／全体と既定のタブ）が作る。既定の寸法は`preview-popups.ts`の`TUNING_POPUP_SIZE`。小窓の高さを中身に合わせる処理は`equipment`だけ。表のデータの欄からの書込み（F5b）は、TuningWindowが右の`EquipmentOperationRows`を`bind:this`で持ち、その`canEditInput`（入力を持つ数値の行が今押せるか）と`submitInput`（入力の検査の誤りを返し、通れば今の確認の小窓を開く）を呼ぶ。検査・確認・送信・記録は盤面の部品のまま。回帰は`tuning-table.test.ts`・`preview-popups.test.ts`・`e2e/tuning-window.spec.ts`・`e2e/runtime-mode.spec.ts`のF5a／F5b。中央のトレンドの列（F6a）は`designer/TuningTrend.svelte`（ペンの選択・開始／停止／クリア・`TrendChart`）で、ペン・今の値・窓ごとの収集（`TuningCollector`: 1 秒に 1 点・1 ペン 3,600 点・観測点の系列）は`tuning-trend.ts`。窓が閉じると収集も捨てる。回帰は`tuning-trend.test.ts`と`e2e/tuning-window.spec.ts`のトレンド。記録のペン（F6b）は`tuning-trend.ts`の`tuningRecordedPens`（外部名で context の系列を引く）・`tuningTrendDefinition`（その場の定義）・`tuningChartModel`（記録と収集のペン・データを合わせる）で、`TuningTrend`が`live`（`LiveTrendHost`、`PreviewPopups`→`PreviewWindow`→`TuningWindow`と渡す）の`show`に`definition`を付けて渡す（鍵は`popup:tuning/<機器ID>`）。制御部は`LiveTrendShow.definition`があればProjectの保存定義の代わりに使い、`onContext`でcontextを`LiveTrendHost.context`へ出す。回帰は`live-trend-controller.test.ts`の「#311 F6b」と`e2e/live-trend.spec.ts`のF6b。縦軸（F6c）は`tuning-trend.ts`の`tuningAxisRange`（入力の検査）・`withTuningAxes`（ペンの`min`・`max`を替える）、収集中一覧は`tuning-collections.svelte.ts`（窓の`$props.id()`を鍵に、収集中の窓の停止・前面化の口を持つ）で、前面化は`PreviewWindow`の`onfront`を`TuningWindow`→`TuningTrend`へ渡す。回帰は`tuning-collections.test.ts`と`e2e/tuning-window.spec.ts`のF6c。罫線間隔は`TuningTrend.svelte`が`TrendChart`の`timeStepMs`／`onTimeGrid`（trend-v0.3.0）へ渡し、回帰は`e2e/tuning-window.spec.ts`の罫線間隔。CSV 出力（F6d1）は`tuning-trend-csv.ts`（問い合わせの分割・CSV の組立て）で、記録のペンの読み直しは`LiveTrendHost.read`（`live-trend-state.svelte.ts`→`LiveTrendController.read`。常時表示と同じ待ち行列に窓ごとの鍵で並び、履歴の窓の検索が先・ホストへは 1 本ずつ。窓を閉じると`retireRead`でその窓の鍵の行列ごと外す）。回帰は`tuning-trend-csv.test.ts`と`e2e/tuning-window.spec.ts`・`e2e/live-trend.spec.ts`のF6d。

機器の小窓を開く入口は、表示プレビュー上段の「機器一覧」（Appの`equipmentDetailsButton`→PreviewPopupsの`showPicker`）と、図面上の機器を押す入口だけである（2026-12-05。Inspectorと右クリックの「関連機器の読取詳細を開く」は外した）。既存窓の再前面化はPreviewPopupsの`showEquipment`が担当する。`e2e/equipment-read-entry.spec.ts`で、未適用の関連付けが離れるときに確定されること・ロック中・履歴不変・外した入口が出ないことを確認する。

表示プレビュー（全画面を含む）で機器を関連付けたSymbolを押すと、`Renderer`が`equipment-read-details.ts`の`previewEquipmentLink`で対象機器を決め、`onopenequipment`（`CanvasWorkspace`経由）からAppがPreviewPopupsの`showEquipment`を呼ぶ。編集中・関連付けなし・存在しない機器は入口を付けない。ツールバーの「機器一覧」は一覧からの入口（唯一のボタン）である。`preview-equipment-link.test.ts`と`e2e/preview-equipment-click.spec.ts`を変更時の入口にする。

TextPrimitiveの非表示計測の再試行はResizeObserver通知中にprobeへ書き込まず、requestAnimationFrameへ集約する。破棄時に予約を取り消す。隠れた部品パネルからの計測復帰はtext-style、mode／Modal切替でのResizeObserver配送エラー不在はequipment-read-entryで検証する。

機器種別の編集は`EquipmentTypes.svelte`が構造draftと採用数表示、`forms/equipment-type.ts`が入力・世代・種別の検査を持つ。`EquipmentLibrary.svelte`が機器割付との切替をdraft経路へ通す。既存`equipment-handler.ts`と最終Project検証が参照保護・原子性を維持する。`equipment-type-editing.test.ts`と`e2e/equipment-types.spec.ts`が回帰入口。slotの状態の定義（A4）は`SlotDisplayEditor.svelte`が行の編集（追加・並べ替え・削除・例・未割付を許す）を、`lib/slot-display-edit.ts`が次の値／ビットの提案と行ごとの問題の文言を持ち、`forms/equipment-type.ts`が適用前に同じ検査で拒否する。`slot-display-edit.test.ts`と`e2e/slot-state-rows-edit.spec.ts`で確認する。[詳細](../design/equipment/equipment-type-editing.md)。

割付の一覧表（A5）は`lib/equipment-binding-table.ts`がセルの意味（入力ありは割付、空欄は採用・未割付、表から未採用にはしない、外部名はtrimしない）・貼付けの配置・タグ一覧との照合・差分の導出と、`assign-equipment-tags`の候補適用（各セルを最初に編集した時点の保存値を`BindingDraft.origin`に持ち、適用時の保存値と一致しない変更が1件でもあれば全体を拒否）。照合は`catalogIndex`で外部名の索引を1回作って使うを持つ。`designer/EquipmentBindingTable.svelte`は機器種別ごとの表・貼付け・差分確認・破棄確認のModalで、Appが常時配置して`open`で切り替える（閉じたら開いた元へフォーカスを戻すため）。接頭辞と slot の`tagSuffix`からのタグ名の組み立て（A5b）も同じモジュールの`prefixFill`が持ち、接頭辞は表のModalだけが保持する（保存しない）。Hub 登録用 CSV の書き出し（A7）は`lib/hub-tag-csv.ts`が持つ（Hub のタグ CSV の列・BOM・引用、書き出し専用の外部名の 3 分割、タグ一覧にある名前の除外、同名のまとめ）。表の Modal はボタンと結果の表示だけで、保存は`lib/download.ts`（Project の保存と共通のブラウザのダウンロード）。ベンダーの I/O 一覧 CSV の取込みは`lib/equipment-io-csv.ts`が持つ（UTF-8／Shift_JIS の判定、RFC 4180 の読取り、見出しからの列の推定、機器番号・slot での照合と取り込まない行の理由）。Modal は列の選択と、結果を手入力と同じ下書きへ入れることだけを行う。`equipment-binding-table.test.ts`・`hub-tag-csv.test.ts`・`equipment-io-csv.test.ts`と`e2e/equipment-binding-table.spec.ts`で確認する。

機器台帳の検索と20件ページングはEquipmentLibrary内の一時UI状態。番号・名前・種別名をNFKCと大小文字の正規化で検索し、選択とフォームを検索結果から独立させる。`e2e/equipment-search.spec.ts`の55件台帳でDOM行数・ページ境界・検索・draft保持・保存不変を確認する。

機器の図面使用先は機器台帳（`EquipmentLibrary`の「機器の使用先」）だけに出す（機器の小窓からは2026-12-05に外した）。移動は`controllers/edit-view.svelte.ts`の`openSymbolUsage`で、世代・Symbol／機器参照の再確認と編集復帰、グループ選択を共用する。`e2e/equipment-usage-navigation.spec.ts`が非表示／ロック・別画面・グループ・保存不変を確認する。

別機器登録は`EquipmentLibrary`が登録元IDと新規入力を保持し、`forms/equipment.ts`が現行Projectの元機器から採用slotを未割付にして既存`create-equipment`へ渡す。戻る処理はクリック時のID・世代を固定し、登録後の自動選択と競合させない。`e2e/equipment-copy.spec.ts`で両テーマの独立登録・元機器と配置の不変・重複拒否・Undo／Redoとdraft分岐を確認する。

Symbolと機器の候補確認は`symbol-equipment-check.ts`が実使用slotを既存resolverで保存設定だけから導出する。`SymbolEquipmentCheck.svelte`は親フォームの現在値を読取専用で監視し、モデル反映後のtick・フォーム同一性・対象keyを保護する。`InspectorPanel`はobjectの世代key内、編集fieldset外へ置く。`symbol-equipment-check.test.ts`と`e2e/symbol-equipment-check.spec.ts`がhidden・未使用・設定状態と未適用／破棄／Undo・ロック・ページ境界を確認する。[詳細](../design/equipment/symbol-equipment-check.md)。

選択Symbolから機器台帳への移動は`App.openSelectedEquipmentSettings`がdraft解決・機器再取得を行う。`EquipmentLibrary.showEquipment`が一覧への切替とID選択を行い、tick後に同じ世代・対象・接続中のformだけを返す。Appは作業タブ「機器」を`selectNow`で選び、tick後に`showEquipment`を呼んで再照合・focusを担当する（W12）。`e2e/equipment-settings-entry.spec.ts`が作業タブ／種別view復帰とdraft全分岐を確認する。

機器のcontext操作は`designer-actions.ts`の`selectionContext`が単一・画面Symbolだけに「関連機器の台帳設定を開く」を追加し、hostの`openEquipmentSettings`へ委譲する（小窓を開く入口は右クリックに置かない。2026-12-05）。Appの既存起動関数を共用し、メニュー側に別の対象解決・draft処理を作らない。`e2e/equipment-context.spec.ts`でcanvas／レイヤーのShift＋F10・プロパティ非表示・ロック・未関連・複数選択・未適用割付を確認する。

配置画像の表示方式は`image-fit.ts`の閉じた型／SVG対応と、既存image handlerの`set-image-fit`が担当する。`ImageFitSettings`／`forms/image-fit.ts`が独立draft・実枠比率の見本と対象世代照合を持つ。`ObjectPainting`から共通`ImagePainting`へfitを渡し、crop矩形とviewportのclipを共用する。`image-fit-cases.json`をTS／Rustで検証し、`image-fit.test.ts`と`e2e/image-fit.spec.ts`・cropの全fit共通描画試験を変更時の入口とする。[具体設計](../design/images/image-fit-design.md)。

背景cropは`BackgroundImage.crop`と共通schema、TSの`imageCropViewBox`とRustの`validate_image_crop`で配置と同じ数値契約を使う。`ImageCrop`のbackgroundモードを背景設定へ置き、`forms/background-crop.ts`が対象世代とassetを照合して既存`set-background-image`へ渡す。`screen-handler`でProxy由来のcropをplain dataへコピーし未知属性は最終schemaへ残す。`ScreenBackground`はcrop時だけ共通`ImagePainting`を使い、originalの元画素配置とopacity一回を担当する。

`image-import.svelte.ts`の背景epochはasset＋cropの変更・往復を失効させ、fit／opacityだけは確定時の最新値を保持する。同hashではcropをコピーし別hashでは解除する。`background-crop.test.ts`／Rust共通fixtureと`e2e/background-crop.spec.ts`・既存background-imageが数値、Proxy、実画素、原本往復、遅延取込、全描画入口を検証する。[設計と実画面](../design/images/background-image-crop-design.md)。

### 原本プレビュー上の切出し操作

`designer/image-crop-gesture.ts`は原本内の移動・四辺／隅・範囲指定の幾何、`ImageCropSelection.svelte`はpointer候補・capture・取消・矢印操作、`ImageCrop.svelte`は数値欄とdraft保護への接続を担当する。Projectの更新は従来のcropフォーム／commandへ戻す。`image-crop-gesture.test.ts`と`e2e/image-crop-gesture.spec.ts`で境界・1画素・取消・保存とUndoを確認する。設計は[切出し操作](../design/images/image-crop-pointer-design.md)。

`cropAspect`／`cropWithAspect`と`cropGesture`の任意aspectは原本画素比率の取得・数値連動・比率付き幾何を共用する。`image-crop-fields.ts`が入力軸を渡し、`ImageCrop.svelte`が非永続の固定状態・対の欄の更新・native validityとIMEを担当する。Project／原本／SDKの契約は変えない。[比率固定の仕様](../design/images/image-crop-aspect-design.md)。

### 埋込Viewのclipboard

`clipboard-dependencies.ts`はView参照画面・Symbol・画像原本の閉包収集、`clipboard.ts`は必要データだけのv4 envelopeとsnapshotを担当する。`paste-handler.ts`は現行画面再利用を先に決め、実取込配置から定義・資産の対応表を作り、内部ID更新と外部参照を再配線する。`asset-clipboard.ts`のlease／decodeとcontrollerの所有者・切取保護は共用する。`screen-view-clipboard.test.ts`、`asset-clipboard.test.ts`、`e2e/screen-view-clipboard.spec.ts`で参照・原本・失敗時を確認する。[設計](../design/images/screen-view-clipboard-design.md)。

### 放射グラデーション

`project.ts`と共通schema／RustはradialGradientの中心・半径・有限描画範囲を検証し、`paintBaseColor`は始点色を返す。`Primitive.svelte`はinstanceごとのSVG IDとobjectBoundingBox描画、`designer/radial-gradient-fields.ts`は％入力・未変更値の往復、`ShapePaint.svelte`は種類別draftと未適用見本を担当する。既存shape-paintフォームで1回の編集へ戻す。共通`shape-paint-cases.json`、`radial-gradient.test.ts`、`e2e/radial-gradient.spec.ts`が検証入口。[設計](../design/graphics/radial-gradient-design.md)。

### フォルダーの兄弟順

`folder-order.ts`は同じ親の隣を判定し、`editor/folder-handler.ts`の`reorder-folder`はorderの交換だけを実施する。controllerの世代・draft照合とfolderContextメニューへ接続する。`layer-folders.test.ts`は通常／共有定義・境界・大きなorder・原子性・履歴、`e2e/folder-order.spec.ts`はツリー表示・図面画素の不変・検索・未適用名を確認する。

## 機器情報のText表示

- `lib/equipment-property.ts`: 保存済みmetadataのpure resolver、例示の明示と未関連表示。値・Qualityは扱わない。
- `ObjectPainting.svelte`／`Primitive.svelte`／`TextPrimitive.svelte`／`designer/SymbolThumbnail.svelte`: 配置context・定義例示と通常Textの省略表示。
- `symbol-slots.ts`／model schema／Rust検証: Symbol内限定・信号参照との排他。`single-object-handler.ts`と既存state-color検証で原子的変更。
- `designer/forms/object-form.ts`／`numeric-properties.ts`／`InspectorPanel.svelte`: 単一表示元、slot・metadata切替と既存draft保護。
- `equipment-property.test.ts`／`examples/symbol-slot-cases.json`／`e2e/equipment-property.spec.ts`: 解決・保存・no-op・Undo・コピー・実描画。`scripts/capture-equipment-property.mjs`が実画面を記録する。

## 隙間の均等化

`editor/gap-arrangement.ts`は`selectionUnits`／`unitBounds`を共用し、回転後外形の隙間と固定端を計算する。`commands.ts`／`object-handler.ts`／`selection-handler.ts`で原子的な`distribute-gaps`をroutingし、共通`designer-actions.ts`から実行する。`gap-arrangement.test.ts`と`e2e/gap-arrangement.spec.ts`で異幅・回転・矢印・グループ・拒否・no-op・Undoを確認する。中心等間隔の既存経路は維持する。

## 配列複製

- `lib/array-copy.ts`: 組数・ピッチ・配置予算の入力契約。
- `editor/duplicate-placement.ts`: 複数配置・配列で共用する配置／group／stateColorのID対応と参照保持。
- `editor/selection-handler.ts`: `duplicate-array`の行列展開と最終の原子的検証。
- `designer/controllers/array-copy.svelte.ts`／`ArrayCopyDialog.svelte`: draft解決、owner世代／revision、IMEと一時入力。Appは所有者と共通actionへ接続。
- `array-copy.test.ts`／`e2e/array-copy.spec.ts`: 順序・参照・group・予算・取消／Undo・失効。既存`geometric-groups`の回帰を併用する。

配列設定の実画面は`scripts/capture-array-copy.mjs`で記録し、入力値の実画素も確認する。

`e2e/toolbar-status-layout.spec.ts`は保存／dirty表示の寸法変化を検証する。Appの`.save-state`は固定領域と常設dirty行を持ち、数値blur中に作業領域の高さを変えない。`numeric-properties`／`range-input`／`edit-toolbar`の実操作回帰を併用する。

## Designer の枠（#331 D2、2026-11-21）

- Appの`<main>`の内側は`@banto/dock-svelte`の`ThreePaneDock`。左（id `left`）= Project、中央 = 画面プレビュー（`<section class="designer-center">`。キャンバス・作業画面・StatusRow を含む）、右（id `right`）= Inspector。レイヤー・部品・タグ参照は追加パネル（id `layers`・`parts`・`references`。タグ参照は D5、2026-12-03）。どの pane も`persistent`（組み替えでも中身を作り直さない）。
- `designer/dock-layout.ts`: pane の id と題、既定の幅`DESIGNER_PANE_WIDTHS`（左 360px・右 288px。左は 4 つのタブの題名が省略されない幅）、左のパネルの既定の表示`DEFAULT_LEFT_PANES`（タグ参照だけ隠す）、既定の配置`designerDockLayout`（左の 4 つを Project が表のタブにまとめる）、保存した配置が使えるかの`usableDesignerLayout`（使えなければ dock 自身の既定ではなくこの既定）、表に出ている左のパネル`frontLeftPanes`、「パネルの幅を標準に戻す」の`withDesignerPaneWidths`、狭い表示の境目`DESIGNER_NARROW_BREAKPOINT`（1099px、今までの 1100px 未満の切り替えと同じ）。単体は`dock-layout.test.ts`。
- `designer/controllers/designer-dock.svelte.ts`: 表示・非表示の 1 つの状態。アプリの状態（左の 4 つの表示・`showInspector`・モード・全画面プレビュー）から各 pane を出すかを決めて dock の`setVisible`へ渡し、dock の側の変化（✕・狭い表示の切り替え）を編集中ならアプリの状態へ写す。`showSidebar`・`activePanel`（表のタブ）・`setSidebar`・`showLeftPane`（狭い表示では引き出しも開く）・`setLeftPane`／`isLeftPaneShown`（D3b、「表示」メニューの左3つの個別の項目。App の`setLeftPaneVisibility`が出したパネルか常設メニューへフォーカスを移す）・`restore`（「標準レイアウトに戻す」・「パネルの幅を標準に戻す」。表のタブを保ち、置き換えが入ったかを返す）・`revealInspector`（狭い表示では Inspector の引き出しを開く。承認を待つ間は、左の一括の表示や狭い表示で帯へ並べる処理（`bandLeftPanes`）が引き出しの意図を奪わない。左のタブの明示の選択は勝つ）。Inspector の「タグを選択」の窓（`TagPicker`）は引き出しの中に描かれるので、開いている間に狭い表示へ切り替わると App の effect が`revealInspector`で引き出しを開き、窓を見えたままにする。幅が変わったら、組み替えで落ちた窓の中のフォーカスを`TagPicker.restoreFocus`（Inspector の`restoreTagPickerFocus`経由）で戻す（#331 D2 §2、e2e は`tag-picker.spec.ts`の最後の 3 本）。`setAuxPanelVisibility`・`setInspectorVisibility`・メニュー・ショートカットはここを通る。
- 浮動（2026-11-21 ユーザー決定で D2〜D4a は止めていた）: 自前の浮動（`floating-*`・`FloatingPanelHeader`・`inspector-layout.ts`・設定キー`scada.designer.inspector-placement`／`sidebar-placement`）は D4a（2026-12-03）で撤去した。D4b（同日）で dock の浮動・ピンを解禁した（App の`designerPaneCapabilities`が`undock`・`autoHide`を`true`。別ウィンドウは出さない）。`designer-dock`の帯の判定（`wasBanded`）は狭い表示の帯だけを数え、広い表示のピンの帯は数えない。分割の幅は dock の divider が持ち、左右は`sideWidthUnit="px"`で窓の幅が変わっても px を保つ。左右の`PanelResizeHandle`は外した（下の参照パネルの高さのハンドルは残る）。
- 配置の自動保存（D3a、2026-12-02）: `onLayoutCommit`の値（`layoutSnapshot()`）を設定キー`scada.designer.dock-layout`（`lib/banto/setup.ts`の`saveDesignerDockLayout`、起動時に先読み）へ保存し、次の起動の`initialLayout`にする。保存するのは編集モードの利用者の組み替えだけ（プレビュー・全画面プレビュー・作業画面〔プロパティを隠す〕・アプリの表示の依頼の途中は保存しない。dock は隠した pane の場所を覚えないため）。編集へ入るたび（起動はプレビューから）に保存値を`designerDock.restore(…, { keepFront: false })`で入れ直し、同じ依頼の中で各 pane の表示をアプリの状態へ合わせる。作業画面からキャンバスへ戻るときも`restore(…, { align: true })`で入れ直す（表のタブは今のまま。#331 D5）。D5 より前の保存値は`withReferencesPane`がタグ参照を左の組へ足してから読む。「パネルの幅を標準に戻す」は`restoreLayout`で幅だけを置き換えて自分で保存し、「標準レイアウトに戻す」は保存値を`null`（既定）に戻す。狭い表示・プレビュー・作業画面の間に選んだときは、広い表示のキャンバスの編集へ戻ってから（作業画面からは配置の入れ直しが済んでから）当てる（`pendingWidthReset`）。作業画面の間は組み替えの口（`designerPaneCapabilities`の移動・浮かせる・ピン・畳む、`designerGestureStart`の divider・浮動の window）を止め、✕で隠すことと表示メニューだけを使える（#423 レビュー）。置き換えは進行中の divider の操作を dock が先に取り消す（banto#796）。旧キー`panel-widths`は読まない（`panel-widths.ts`は撤去）。
- `designer/dock-focus.ts`の`isRearrangingBlur`: blur で確定する欄（`ShapeLabel`の文字サイズ、Inspector の数値の欄）は、dock の組み替え中の blur（`moveBefore`の無い WebView2・狭い表示へ移るとき）では確定しない。Tab などで離れたときは今までどおり 1 回確定する。
- e2e は`e2e/dock-frame.spec.ts`（左のタブ・隠す・表示・プレビュー・狭い表示・blur の保護）、`panel-visibility`・`layout-reset`・`panel-widths`（divider・幅の標準化・自動保存と復元・壊れた保存値・窓の幅の変化）。浮動・ピンは`e2e/dock-floating.spec.ts`。タグ参照のタブ（出す・隠す・入力の保持・作業画面とプレビューの往復・狭い表示の帯）は`e2e/dock-references.spec.ts`。

## UI の好みの保存

- `banto/setup.ts`: Banto UI設定の専用slot。書込成功時のみ保存済みsnapshotを更新する。各設定は`banto/ui-preference.ts`（上流`createSavedSetting`の包み。送信は1件ずつ・まとめ、通知の文言はSCADA）で持つ。単体は`ui-preference.test.ts`。
- 自前の浮動配置（`floating-panel-layout.ts`・`floating-*.svelte.ts`・`FloatingPanelHeader.svelte`・`inspector-layout.ts` と配置の設定キー）は #331 D4a（2026-12-03）で撤去した。浮動は dock（`@banto/dock-svelte`）が持つ。

## キャンバス周りの配置（UX精査 P1-3／§5.5 段階 (a)）

- `App.svelte`の`.canvas-area`がCanvasWorkspaceと`.canvas-navigation`（`FavoritesDock`・`Minimap`）を包み、ドックとミニマップを図面の上へ重ねる。空きは`pointer-events: none`で図面へ素通しにする。
- タグ参照は左のタブ（#331 D5）。ステータス行（`.status-row`）の「タグ参照 n」ボタン・表示メニュー・Project の入口は`designer-dock`の左のパネルの表示（`setLeftPaneVisibility("references", …)`）を切り替える。`designer/BindingReferences.svelte`は一覧本体だけで、隠しても dock の据え置き（persistent）で検索語と置換の途中を保つ。左の幅では表を「外部名・接続状態」と使用箇所の 2 行に組み直す（container query）。自前の高さの調整（`PanelResizeHandle`・`panel-height.ts`・設定キー`scada.designer.reference-height`）は D5 で撤去した。
- 画面の追加はAppの`addScreen`が唯一の入口で、`ScreenTabs`の「＋」（`onadd`）、`ProjectPanel`の`TreeSection`の`action`（画面見出しの「＋」、`onaddscreen`）、画面の⋮メニューから呼ぶ。画面の複製・並べ替え・削除は画面一覧の行と画面タブの⋮メニュー（`screenContextItems`）だけが入口（左の「画面管理」のボタンは Issue #223 WT0 で削除）。e2e は `e2e/helpers/designer.ts` の `addScreen`・`currentScreenAction` を使う。
- `e2e/canvas-area.spec.ts`が1280×800／1440×900の寸法・重ね・素通し・タグ参照の開閉・画面の追加・編集⇄プレビューの高さ差を確認する。

## メイン領域の作業タブ（Issue #223 WT1a・WT1b・WT2・WT3）

- `designer/controllers/work-tabs.svelte.ts`の`createWorkTabsController`が、開いている作業タブ（「機器」「警報の定義」「プロジェクト設定」の各1枚）と選択中のタブ（`null`は画面タブ）を所有する。利用者の操作の入口`open`／`select`／`close`はAppの`transition`（`drafts.allow`）を1回だけ通し、`selectNow`はゲートを通さない同期の切替（`revealDraftForm`・Undo／Redo・`edit()`や`allow`済みactionの中だけ）。`reset`はProjectの採用（`adopt`）で全部閉じる。`changing`は書換え直前に同期で呼ぶ。
- Appは導出値だけを持つ: `workTabsShown`（編集モード、かつSymbol定義の編集中でない）、`workScreenShown`、`canvasActive`（キャンバスに向く操作の可否）、`inspectorShown`（`showInspector && canvasActive`。`showInspector`と配置の保存は書き換えない）。作業タブの出入りは`designer/controllers/edit-view.svelte.ts`の`createEditViewController`（R7g、Appの`editView`）が持ち、`createWorkTabsController`の`changing`から`editView.workTabChanging`を呼ぶ。`workTabChanging`がキャンバスを隠す直前の`stopPlacement`・`cancelInteractions`・`rememberEditView`と、画面タブへ戻ったときの`restoreEditView`（同じ画面で、タブの選択・閉じる・画面を開く・Undoのときだけ）とフォーカス移動を行う。`editView.showCanvas`（`selectNow(null)`）は画面・定義の編集対象が変わる処理とInspector・画面設定・タグ置換へのrevealの前に呼ぶ。
- 無効化はaction builderの`host.editing.canvasBlocked`で群ごと（履歴以外のtoolbar、clipboard、selection／folder context、挿入、画像を配置）、`host.view.workScreenShown`でInspector・タグ参照・ルーラーの表示項目、Appの`clipboardScope`と`designer-shortcuts.svelte.ts`のDelete・F・F2・Ctrl+A／G／D、`CanvasControls`の`disabled`、左の「レイヤー」「部品」の`inert`で行う。表示は`designer/WorkTabs.svelte`（`nav aria-label="作業タブ"`、×はタブの外の兄弟）と`.canvas-stack`内の`[data-work-screen]`（非選択は`hidden`で保持）。
- 作業画面の中身（WT1b）: 「プロジェクト設定」は`App.svelte`の`[data-work-screen="project-settings"]`にプロジェクト名（`data-editor-form="project"`）・運転表示の設定（`operator-frame`）・記録希望設定を開くボタンを置く。「警報の定義」（WT2）は`[data-work-screen="alarm-definitions"]`に`AlarmSettings`を置き、表（`.list`）と詳細（`.detail`）の2列は作業画面の container query（720px 以上）で切り替える。「機器」（WT3）は`[data-work-screen="equipment"]`に`EquipmentLibrary`（`bind:this`）を置き、一覧と登録／割付、種別の選択と編集フォームを同じ container query で2列にする。左の「機器」区画は件数・「機器台帳を開く」・見出しの「＋」（`newEquipment`→`selectNow`→`tick`→`EquipmentLibrary.startNew`、W12）だけ。左の「設定」は作業タブを開く2行と記録希望設定の行で、フォームは置かない。左ペインにフォームが無くなったので、`revealDraftForm`は作業画面の外なら常に画面タブを選ぶ。`revealDraftForm`は`[data-work-screen]`の中のフォームならその作業タブを`selectNow`で選ぶ（W6）。メニュー「プロジェクト名を変更」は`renameProject`（表示が変わるときだけゲートを通す）→`focusProjectName`（`selectNow`→`tick`→フォーカス、W12）。
- 試験の入口: `controllers/work-tabs.svelte.test.ts`（開閉・切替・戻り先・ゲート・`selectNow`）と`e2e/work-tabs.spec.ts`（フォーカス、W4の無効、倍率・中心・選択とプレビューの往復、定義の編集中、Inspectorの非表示、Undoでの切替、未適用入力の確定と不正入力の拒否、左の「設定」・「プロジェクト名を変更」・最小幅での到達性、警報の定義の2列・明示適用の確認・不正入力の引戻し、機器の2列・「＋」・種別の表示の保持）。プロジェクト設定のフォームは`e2e/sidebar-tree.spec.ts`・`operator-frame.spec.ts`・`standard-names.spec.ts`・`recording-plan-editor.spec.ts`も使う（入口は`e2e/helpers/designer.ts`の`openProjectSettings`）。警報の定義は`e2e/alarm-settings.spec.ts`・`alarm-badge.spec.ts`が`openAlarmDefinitions`から、機器は`e2e/equipment*.spec.ts`・`catalog-selection.spec.ts`・`slot-state-rows-edit.spec.ts`が`openEquipmentLedger`から開く。撮影の`scripts/capture-equipment*.mjs`は表示メニューから開く。

## 往復での選択と表示位置の保持（UX精査 F-1）

- 編集→表示プレビュー→編集と、画面→Symbol 定義→「画面へ戻る」の往復で、`controllers/edit-view.svelte.ts`（R7g）の`rememberEditView`／`restoreEditView`が画面ごとの選択ID・倍率・表示中心を控えて戻す。同じ controller が定義の編集への出入り（`openDefinition`・`returnFromDefinition`・`withDefinition`）・Symbol の使用先への移動（`openSymbolUsage`・`openPreviewEquipmentUsage`）・Symbol 一覧のコマンド・削除確認（`deleteConfirm`・`confirmDelete`）・Undo／Redo の画面遷移（`travel`、W11）・選択範囲の表示（`showSelection`）を持つ。draft のゲート（`transition`・`drafts.allow`）と履歴の計算・確定は App が host の callback で渡す。画面・定義が変わったら画面タブを選ぶ`$effect`（W10 の安全網）は App に残り、`editView.showCanvas`を呼ぶ。控えは`workspaceGeneration`ごとで、Project の読込で捨てる。選択と表示位置は Undo 履歴に入れない。
- 判定は`designer/return-view.ts`の純関数（`rememberReturnView`・`restoredSelection`）。存在しない配置を落とし、定義から戻るときはその定義を参照する配置（入口）を選ぶ。グループは丸ごと選ぶ。表示中心は`CanvasWorkspace.centerOn`で戻す。
- `openDefinition`は左タブを切り替えない。
- `return-view.test.ts`・`controllers/edit-view.svelte.test.ts`（表示位置の記憶と復元・W5・定義の編集からの戻り・削除確認の取消）と`e2e/roundtrip-selection.spec.ts`を変更時の入口にする。

## 複数配置の不透明度

`set-opacity`を`commands.ts`のobject分類から`object-handler.ts`の共通lock／group guardを経て`selection-handler.ts`へ送る。全対象・値検証後に既存opacityだけを更新する。`designer/SelectionOpacity.svelte`／`forms/selection-opacity.ts`は既存の選択snapshot・draft guardを使い、成功時にこの入力だけを解除する。`selection-opacity.test.ts`／`e2e/selection-opacity.spec.ts`で値・所有者・参照・拒否・Undo・IME・複数フォームを検証する。実画面は`scripts/capture-selection-opacity.mjs`で記録する。

## 複数配置のサイズ統一

`set-size`はobject分類・lock／group guardから`editor/size-arrangement.ts`へ送る。全候補の中心・回転・描画範囲と桁落ちを検証してから反映する。`designer/SelectionSize.svelte`／`forms/selection-size.ts`は寸法別の混在値と空欄の明示patch、既存のsnapshot／draft guardを使う。`selection-size.test.ts`と`e2e/selection-size.spec.ts`が幾何・参照・原子性・入力を検証し、`scripts/capture-selection-size.mjs`が両テーマの実画面を記録する。

## Textの一括文字書式

`set-text-style`はobject分類と共通guardを経て`selection-handler.ts`でpatchと全対象を検証する。`designer/SelectionTextStyle.svelte`／`forms/selection-text-style.ts`はTextだけの選択を明示し、未指定項目をpatchへ含めない。`selection-text-style.test.ts`が保存・所有者・表示元保持・原子性を、`e2e/selection-text-style.spec.ts`がIME・draft・両テーマ・描画を確認する。実画面は`scripts/capture-selection-text-style.mjs`で記録する。

## 静的複数行Text

`multiline-text-layout.ts`の`normalizeTextNewlines`／`fitTextWidth`／`fitStaticLines`は純粋な文字計測adapterを受け取り、空行と幅／高さの省略・実inkのunionを計算する。`multiline-text-layout.test.ts`で字体・grapheme・縦省略と一時cacheを検証する。`text-content.ts`がTS公開読込・編集・保存のLF正規化を担い、Rust・schema・共有ケースを揃える。`Primitive.svelte`は静的かつLFを含む配置だけ`MultilineTextPrimitive.svelte`へ渡し、従来の一行描画を保つ。`InspectorPanel.svelte`のtextareaと`object-form.ts`がIME・確定・入力保護を接続する。`multiline-text.spec.ts`が両テーマ、動的表示・再利用・保存・clipboardを確認する。Project0.32.0の契約と範囲は[具体設計](../design/graphics/multiline-text-design.md)を参照する。

浮動Inspectorのgestureは開始時のnative window寸法も保持し、入力捕捉時に照合する。通知遅延の確定競合を再現していた`e2e/inspector-floating.spec.ts`は2026-11-22に削除した（上記）。

左右の浮動配置は`App.svelte`で一つのworkspaceへ接続し、表示・上位層・作図操作・固定幅と連携する。sidebarはプレビュー時だけ浮動を休止する。`setup.ts`は各slotを独立して明示保存し、`designer-actions.ts`は復帰と前面表示を提供する。`sidebar-floating.spec.ts`と`inspector-floating.spec.ts`で同じDOM・入力保持・排他・永続化を確認する。

Banto v6.9.0の`Menu`が可用高・内部scroll・初回フォーカス・resize・Esc復帰を所有する。Designerの局所adapterとmount前のcapture listenerは撤去した。`DesignerMenubar.svelte`は横方向のメニュー移動、`ContextActions.svelte`はSCADA対象の選択と起動、画面外へ残った仮想trigger座標の高さ補正を担う。contextKeyごとにMenuの子のMenuGroup／MenuItemだけを再生成し、項目差替え後も上流の登録順を表示順へ揃える。Menu・popover・⋮ triggerを維持して、effectによる同じpopupのcloseとclosed()のorigin消去・条件付きfocus復帰、dialogへ渡したopenerの寿命を保つ。openedKeyの実行前照合も維持する。同じcontext内のMenuItemは表示位置ごとに再利用する。`selection-context.spec.ts`が選択／空白contextの往復、初期フォーカス・全有効項目の矢印巡回・Home／End・Esc復帰を確認する。`selection-context.spec.ts`のCtrl／Command＋Aはcanvas／行へのfocus復帰・次のキー操作・他へ移ったfocusの保持も検証する。`screen-context.spec.ts`は⋮からの複製・未適用入力dialog確定後のtrigger identity／focus／再操作を検証する。`menu-viewport.spec.ts`が内部／外部scroll・キー・resize・狭幅と両テーマを確認する。[Menuの責務と受入](../design/editor/designer-menu-viewport.md)。

### レイヤーの兄弟内挿入

`relative-layer-order.ts`は同じ親のfolder順と単一配置／グループの描画順を純粋計算し、所属・順序・グループのsnapshotを返す。`reorder-folder-relative`はfolder handler、`reorder-relative`はselection handlerへ分類し、既存lock・group guardを通す。`designer/layer-drag.ts`が行内位置と挿入可否、layer-tree controllerがtoken・snapshot・入力確認後の再検証、`LayerTree.svelte`が挿入線と案内を担当する。単体`relative-layer-order.test.ts`／`layer-drag.test.ts`、E2E`layer-relative-order.spec.ts`と既存folder／membership／orderが入口。[仕様](../design/editor/layer-relative-order-design.md)。

### 静的Textの折返し

`static-text-wrap.ts`はLFなし段落の語／書記素境界と幅計測を使って原文を欠落させずに分割する。`fitStaticLines`の一時cacheを共用し、既存の空行・高さ省略・ink境界へ接続する。TextStyleのwrapは共通schema／TS・Rustで検証し、object-form／numeric-propertiesが既存draftと値を往復する。Primitiveは静的な非空本文だけMultilineTextPrimitiveへ渡し、wrapを再計測keyへ含める。動的表示は変更しない。`static-text-wrap*.test.ts`、共通text-style-cases、Rustの往復／旧形式拒否、`e2e/multiline-text.spec.ts`が入口。[仕様](../design/graphics/static-text-wrap-design.md)。

## 塗り・枠線のα一括編集（I4）

`selection-paint-alpha.ts`は項目別適用可否・現在値・全件検査後の変更を担当する。`editor/selection-handler.ts`から呼び、`designer/SelectionPaintAlpha.svelte`とフォーム変換で所有者・選択・draftを接続する。`selection-paint-alpha.test.ts`が原子性・no-op・Undo・共有定義、`e2e/selection-paint-alpha.spec.ts`が実操作・入力保護を担当する。[採用仕様](../design/graphics/selection-paint-alpha-design.md)に従う。

## 混在図面の計測とSVG文字計測（I5）

`apps/banto-scada/scripts/mixed-editor-fixture.mjs`は公開サンプル＋自作PNG、`benchmark-mixed-editor.mjs`は本番ブラウザでの実操作・保存原本・資源寿命・投影比較を担当する。`svg-text-measure.ts`は複数行Textの一時SVG probeとfont／SVG座標変換・finally解放を担当し、`MultilineTextPrimitive.svelte`の既存折返し計算へ接続する。大域cacheやProject属性は追加しない。`e2e/svg-text-measure.spec.ts`は変換・文字寸法・失敗時解放、`e2e/multiline-text.spec.ts`は共通描画・入力と保存を確認する。[条件と結果](../performance/mixed-editor-quality.md)を参照。

I5bでは`benchmark-editor.mjs --mixed`が同じ混在fixtureのドメイン費用を担当し、`benchmark-mixed-editor.mjs`の`keyBreakdown`はwarmup2回＋移動9回＋Undo9回のCDP差を保存する。`history.ts`の復元候補はrevision変更後に一度再検証し、snapshot入口と現在状態の検証を維持する。`history.test.ts`はUndo／Redo両方向の不正履歴・現在状態・revision上限での原子的拒否とテキスト正規化を追加確認する。[I5bの根拠](../performance/mixed-editor-quality.md)を参照。

I5cの診断は`profile-editor.mjs`（独立したCPU採取）、`summarize-editor-profile.mjs`（source mapで関数開始位置へ対応、self／inclusive集計）、`compare-editor-load.mjs`（別buildをA/B/B/A順に読込）に分ける。通常の性能値は既存`benchmark-mixed-editor.mjs`へ残す。AppのProjectとproject-files controllerの確認待ちcandidateはルート差替えを監視し、ネストした変更通知には使わない。編集入口はcommand・history・adopt。`save-state.spec.ts`で確認置換後の編集・Undo／Redoと保存baselineも確認する。[I5cの根拠](../performance/mixed-editor-quality.md)を参照。

I5dの一律隔離候補は速度面の採用条件を満たさず未採用。現行`TextPrimitive.svelte`は図面側の直接計測、`MultilineTextPrimitive.svelte`は既存の隔離計測を維持する。`profile-text-load.mjs`はnative getBBoxの場所別回数・時間、CDP差、全Text投影を診断する。`svg-text-measure.spec.ts`の単一行fit両テーマ288条件比較は残し、従来の寸法・非表示／失敗時解放も維持する。候補patchと比較専用Vite configは`docs/performance/i5d-*`へ保管し、通常buildでは読み込まない。[I5dの結果](../performance/mixed-editor-quality.md)を参照。

## タグ参照名の置換基盤（I6a）

`lib/binding-replacement.ts`の`previewBindingReplacement`が完全一致の全画面差分・既存参照先・ロック／グループの拒否理由を算出する。`applyBindingReplacement`はsnapshotを照合して対象を再収集し、`editor/project-handler.ts`の`replace-binding-reference`から候補Projectへ適用する。最終検証・revision・履歴は従来の`applyCommand`／`recordEdit`が所有する。`binding-replacement.test.ts`が不正・no-op・原子性・世代・Undo／Redoを検証する。I6bの`designer/BindingReplacement.svelte`を`BindingReferences.svelte`から開き、全画面差分・取消・明示適用を表示する。AppからProject・編集scope・既存draft guard・editを渡し、`revealDraftForm`／`validateDrafts`が未適用の置換を保護する。`e2e/binding-replacement.spec.ts`は両テーマ・IME・履歴・保存・Project差替えを検証する。[詳細仕様](../design/equipment/text-reference-replacement-design.md)を参照。

## Symbol内画像へ向けた資産参照基盤（I7a）

`lib/asset-references.ts:imageAssetReferences`は画面背景・直接Image・全Symbol定義から所有者付き参照を投影する。`project.ts:referencedAssets`とRustの`referenced_assets`は保存対象の集合を作る。`clipboard-dependencies.ts`は選択配置から到達する定義／埋込画面だけを収集する。両者の範囲を混同しない。共通低層fixtureは`examples/image-reference-cases.json`、TSの契約試験は`asset-references.test.ts`。I7aでは公開validatorのSymbol内Image拒否を維持した。保存・paste再配線・描画は[I7b](../design/images/symbol-image-design.md)。

## Symbol内Imageの保存・共通表示（I7b）

Project0.34.0のSymbol定義はImageを許可する。`editor/paste-handler.ts`は実取込する定義を決めてから内部画像の原本登録・ID再配線を行い、現行定義再利用の境界で古い資産の展開を止める。`ObjectPainting.svelte`／`designer/SymbolThumbnail.svelte`はImagePaintingを呼び、Appからパレット・定義一覧・レイヤー・お気に入りへ画像Mapを渡す。親Symbolのopacity／colorAlphaは従来の合成位置を保つ。`symbol-image.test.ts`、RustのSymbol画像契約、`e2e/symbol-image.spec.ts`と原本同梱サンプルが受入入口。[段階設計](../design/images/symbol-image-design.md)のI7cでは下記の既存入口へ接続する。

## Symbol内Imageの取込・編集（I7c）

`editor/image-handler.ts`は画面とSymbol定義に共通の配置・差替え・fit／cropを扱う。owner／lock／mode検査とfinish・履歴は従来どおり呼出側に残す。`designer/controllers/image-import.svelte.ts`のscreenIdは現在のキャンバス（定義なら定義ID）を指し、既存epochを使って往復後の遅延適用を止める。背景だけは定義で拒否する。clipboard controllerの画像拒否を外し、定義で非対応のgroup／Symbol／View／タグ付きTextはpaste-handlerに残す。Inspectorとfit／cropフォームは同じdraft・IME・対象照合を使用する。`symbol-image-authoring.test.ts`と`e2e/symbol-image-authoring.spec.ts`が受入入口。

## 接続・配管追従の幾何（I8a）

`lib/connection-geometry.ts`は接続先の4種（Symbol配置・矩形・楕円・多角形、`isConnectionTarget`）のanchorを`connectionAnchorPoint`でworld座標へ投影し（多角形の辺は`polygonAnchorRatio`で割合の空間の中心線と外周の交点、Rustの`polygon_anchor_ratio`と同じ式。Issue #306 E1）、辺の上の位置`at`（Issue #313 P1）は`connectionAnchorRatio`が割合の空間の点にする（矩形・Symbolは辺の上の点、楕円は外周との交点、多角形は`polygonAnchorRatio`の中心線を`at`へ動かしたもの。Rustの`anchor_ratio`と同じ式）。Polylineの両端を同時に変更して暗黙pivotの差を補正する。中間点と自由端点のworld座標を保つ。ID解決・lock／group・保存・UIは所有せず、`connection-geometry.test.ts`で幾何だけを確認する。公開Projectへの接続は[I8b以降](../design/editor/connection-follow-design.md)。

## 接続の保存・全編集・コピー（I8b）

Project0.35.0の`Polyline.shape.connections`は同一画面の接続先4種の配置IDを参照する（図形はIssue #306 E1、保存版は変えない）。`connections.ts`のvalidate／resolve／remapを保存読込・finish・Renderer一時操作・各複製とclipboardへ接続する。画面の依存取込はrenewOwnerIds、root貼付はplacementIdsで別々に対応付ける。Rustは`scada-model/src/connections.rs`、共通ケースは`examples/connection-cases.json`、native sampleは`connection.project.json`。serde_jsonの`float_roundtrip`とTS同順の角度演算も保存精度の契約。頂点のドラッグ中のRendererの接続候補は`polygon-frame.ts`の`reframedPolygonVertex`（`move-vertex`の確定と共用）を通す。候補・接続中の表示の名前は`connectionTargetLabel`（名前の無い図形は種類と配置順）、辺と位置は`connectionAnchorLabel`（例「左 · 25%」）。`at`が0.5なら`set-line-connection`の`normalizeEndpointConnection`が消す。線の端のドラッグでの吸着（Issue #306 E3）は`connection-snap.ts`の`snappableEndpoint`・`findConnectionSnap`が判定し（辺の候補は`CONNECTION_SNAP_ATS`の1/8刻み、中央は`at`を持たない。#313 P1）、Rendererが輪を描いて離したときに`onvertexconnect`→Appの`set-line-connection`を1回送る（端点は`finish`の追従で動く）。`connection-snap.test.ts`が判定の入口。連続配置で線・配管を選んだときの作図（E4）は`line-drawing.ts`（頂点・Shift・始点と終点の吸着・確定の条件）が判定し、`designer/CanvasWorkspace.svelte`が作図中の線と輪を描き、`part-placement.svelte.ts`の`drawArmed`が`add-polyline`（`editor/placement-handler.ts`の`applyPolylineDrawing`）を1回送る。`line-drawing.test.ts`が入口。`connections.test.ts`、`connections-area.test.ts`（図形の接続先）、`connection-contract.test.ts`、`e2e/connections.spec.ts`、`e2e/connection-edge-positions.spec.ts`（辺の上の位置）が受入入口。接続設定UIはI8c。

## 接続・解除の設定UI（I8c）

`designer/ConnectionSettings.svelte`は端点ごとの明示フォーム・配置順付き候補・適用済み状態・lock／group／候補なしの表示を担当する。`designer/forms/line-connection.ts`はAppのcommand構築と一括draft事前検証から共用し、generation／owner／対象・候補・anchorとIME状態を検査する。候補は接続先4種で種類を併記し、候補が無くても既存の接続は解除できる。Inspectorの接続先側（4種）は`connectionUsages`を投影するだけで、別の参照台帳を持たない。`line-connection-form.test.ts`と`e2e/connection-settings.spec.ts`でUndo・保存往復・両テーマ・同名候補・複数draftの部分適用防止を確認する。

## 保持中履歴の資産索引（I5g）

`history-assets.ts:createHistoryAssetCollector`はAppごとのclosureに、現在のpast／futureのsnapshot文字列→hash配列だけを保持する。現在Projectのassetsは毎回読み、脱落snapshotを捨てる。全抽出成功後にStore.collect、collect成功後に索引を置換する。Store／Blob／URL／pin／leaseとProject検証は所有しない。App.collectAssetsはこのhelperへ委譲し、既存のeffectと画像処理の回収入口を共用する。`history-assets.test.ts`が保持集合・再利用・失敗・脱落・初期化を、`image-replacement.spec.ts`が実原本のRedo破棄／50履歴上限・保存を、`symbol-image.spec.ts`が同一package再読込時のStore更新／URL解放を確認する。

`compare-editor-load.mjs`の`--keys`／`--history`は通常の交互操作比較、`profile-editor.mjs --history`は50履歴を事前投入した別CPU診断。`summarize-editor-profile.mjs`の任意filterは上位30件から落ちた対象関数も抽出する。I5fの画像Map候補は速度根拠がなく未採用で、patch／source overlay configだけを保管する。[採否と測定条件](../performance/mixed-editor-quality.md#history-asset-index)を参照。

### I5hの読込診断

`apps/banto-scada/scripts/profile-editor-load.mjs`は初回取込／同一package再読込だけを計測し、通常runと`--cpu`を分ける。`--direct-file-query`で計測側の入力欄検索を比較できる。時間計測後に文字投影・原本SHA・旧URL解放を確認する。`summarize-editor-profile.mjs`はnative呼出しを最も近いmapped callerへ集計する。[結果と制限](../performance/mixed-editor-quality.md#load-diagnostics-i5h)。通常アプリへの計測APIは追加しない。

## S7 SOAK中の読取開発（P1）

`scada-runtime::project_view(plan, state)`／`read_slot_view(plan, state)`はSDKの同一世代snapshotから投影する。`projection.rs`はresolutionの要求対応・型・Quality・値側sourceを検証し、`slots.rs`は機器contextへ配る。別catalog取得・ネットワーク・session寿命は所有しない。表示DTOはRustのschemaと`lib/read-slot-session.ts`で共有し、Unboundの無値診断を受け入れる。関連検証は`tests/sdk_projection.rs`、`examples/read-slot-view-cases.json`、`read-slot-session.test.ts`、`e2e/read-slot-session.spec.ts`。[工程・未実装境界](../project/soak-independent-runtime-plan.md)を参照する。

## Project単位の読取Host（P2）

`crates/scada-runtime/src/host.rs`の`ReadHost`がProjectのText／slot要求とSDK handleの所有者。`ReadPlan`が重複排除、`Running`がSDKとpumpの終了、`publish_if_current`が同じwatch slot内のsession照合を担当する。`RuntimeView::pending`／`ReadSlotView::pending`は無値DTOの共通生成。SDKの再試行・再解決を複製しない。関連検証は`tests/read_host.rs`とHostの旧token拒否試験。[API・取消・drop・未接続境界](../design/runtime/read-host.md)を参照する。画面のHost transportはまだ接続していない。

## 表示DTOとAppのsession配布（P3a）

`display.rs:ReadDisplayStream`はHost sessionに束縛した連番付き`ReadDisplayUpdate`を生成する。ローカルtokenは直列化しない。`schema/{runtime-view,read-display-update}.schema.json`は既存slot schemaを参照する。`lib/read-presentation.ts`は両DTOの一括検証、旧sequence／SDK世代の拒否、guard付きreadingsとequipment contextを所有する。

`designer/controllers/read-presentation.svelte.ts`はAppから現在Project／任意ReadSourceのgetterを受け、session reset、購読解除、旧callback拒否を所有する。Project・編集履歴はAppに残す。CanvasWorkspace・Minimap・PreviewPopupsは同じcontextを受け、Primitiveの数値TextもQualityと由来を描画する。通常entrypointにはsourceを渡さない。

関連検証は`display.rs`のRust単体、`examples/read-display-cases.json`、`lib/read-presentation.test.ts`、`e2e/read-presentation.spec.ts`。既存`read-slot-session`と型付きslot表示を再利用する。[製品transport未実装の境界](../design/runtime/read-presentation.md)を維持する。

## Host catalogとタグ選択（P4）

`crates/scada-runtime/src/catalog.rs`の`CatalogHost`がSDK REST clientとProject／要求tokenを所有する。`request().fetch()`は一度だけ取得し、`accept`が最新要求と一致した結果だけを公開する。`catalog_view`はSDKの重複名検査を再利用して表示metadataへ投影する（段階3の操作O2aから、Hubが書込みを受けるかの`writable`も出す。アドレス・式・現在値は出さない）。`schema/catalog-view.schema.json`と`examples/catalog-view.json`をRust／TSで共有する。値購読・再接続・自動pollを所有しない。

`lib/catalog-session.ts`はProject所有者・payload検証・immutableな候補・旧delivery拒否を担当し、`designer/controllers/catalog.svelte.ts`は任意CatalogSourceの購読寿命と要求の失効（`@banto/admin-core`の`createRequestOwner`、key `"scope"`と`"delivery"`）を担当する。`tag-catalog.ts`はmetadata階層と型互換、`TagPicker.svelte`は検索・確認・明示選択、InspectorPanelとEquipmentLibraryは現在の配置／機器／slotと入力要素の再確認を所有する。適用・保存・履歴は既存フォームに残す。

関連検証はRust `tests/catalog.rs`、`catalog-session.test.ts`、`e2e/catalog-selection.spec.ts`と既存tag-picker／equipment系。製品transportと資格情報は[P3b](../design/runtime/transport-boundary.md)に残し、通常entrypointはsourceを渡さない。

## Historian／Trendの設計入口（P5、未実装）

[Historian／Trend契約](../design/runtime/historian-trend-contract.md)と[ChronoGazer固定版の共通利用調査](../reviews/chronogazer-historian-reuse.md)を後続実装の入口にする。現行の`ReadHost`／`ReadDisplayStream`とSDK watchは最新snapshotの表示用であり、全変化の永続記録には使わない。記録設定・系列identity・History API・liveとの接続・障害分離は新契約の実装を必要とする。共有crateの切出しやアプリの取込みはこの文書工程に含めない。

## Historianの純粋契約（H1）

`crates/scada-historian/schema/history-contract.schema.json`が版付きquery／sampleBatch／resultの構造を規定する。`scada-historian::validate_history_contract`と`lib/history-contract.ts`は同じSchemaの検査後、期間・点数・identity・record／segment参照・Quality／sourceと値・順序・coverage・watermarkの関係を検査する。JSON整数の1／1.0を同じ意味で扱い、unsafe整数は構造検査で拒否する。

`examples/history-contract-cases.json`の110 fixtureをRust／TSで共有する。`crates/scada-historian/tests/contracts.rs`、`history-contract.test.ts`が検証入口。通常Appはこのmoduleをimportせず、UI／ネットワーク／DBへ接続しない。[H1の保証範囲](../design/runtime/historian-contract-fixtures.md)と[H2の保存設計](../design/runtime/historian-storage-decision.md)を混同しない。ブラウザ境界（外部要求なし・App保存bytes不変・代表ケース）は`e2e/recording-browser-boundary.spec.ts`が1本で確認する。

## Historianの原子append adapter（H2a）

`crates/scada-historian/src/store/mod.rs`の`SqliteStore`が専用directoryのOS writer lock、format／deployment照合、固定session開始・終了・interrupted検出、1tickのtransactionとreceipt再送を所有する。`store/types.rs`がRust入力型、全member・同周期・H1意味規則・同Hub世代の照合、型付きlogical payloadの正規化を所有し、source世代のu64は内部canonicalで10進文字列として保持する。

`store/schema.sql`は独立DB format 4のDDLとidentity／record FK・値CHECK・時刻索引を規定する。`lib.rs`のprivate identity検査はH1 canonical定義を再利用し、空のsampleBatchへ変更しない。`store/tests.rs`は使い捨てDBとprivate fault hook／child processで原子性・冪等性・型・世代・排他・再openを確認する。H2a自体は保存コアに限定し、検索・coverage生成・保持は下記H2b／H2c1が担当する。UIのDB直読は追加せず、容量運用・常時recorderは後続へ残す。

## Historianのraw snapshot検索（H2b1）

`crates/scada-historian/src/store/query/mod.rs`の`HistoryReader`が専用READ_ONLY接続、同一snapshot内のmetadata／raw／watermark投影、H1 result検査、typed error、transaction終了を所有する。`query/control.rs`は共有取消token・単調deadline・VM／decode行／結果bytesの有限予算を所有し、SQLごとの端数も保守的に計上する。公開factoryは`SqliteStore::reader()`で、最大2個のidleを含むreader leaseがwriter lockを共有し、全接続の終了まで排他を維持する。

`query/tests.rs`が競合・取消・処理量・cleanupのunit試験、`store/test_support.rs`がH2a／H2b共通の一時DB・型付き入力fixtureを担当する。`tests/query_fixtures.rs`が`examples/history-query-cases.json`の実SQLite出力を照合し、TS `history-contract.test.ts`も同じ期待resultを検証する。coverageと期限除去は下記H2b4／H2c1で追加した。通常Appからの利用・容量運用は後続へ残し、UIのDB直読は追加しない。

## Historianのmin/max集約（H2b2）

`store/query/mod.rs`の`query_minmax`はrawとsnapshot・metadata・watermark・予算・cleanupを共有し、`query/minmax.rs`が整数共通grid・SQL要約の検査・bin状態・空binのmetadata根拠を所有する。`query/minmax.sql`はbound parameterの有限descriptor対応表と既存時刻索引を使い、SQL内で値／無値／破損・domain混在・極値・件数をbinへ集約する。Rustへ全rawを展開しない。

`query/minmax/tests.rs`が具体的な境界・ピーク・件数、混在・破損・NUL・取消、9,001tickの集約とH1 sample理由の一致を確認する。`tests/query_fixtures.rs`が新しい`examples/history-minmax-cases.json`の6成功／1失敗を実SQLiteと比較し、成功resultは既存TS／ブラウザ契約テストでも共有する。公開JSON SchemaやDB formatを緩めて通さない。[H2b2設計・残り](../design/runtime/historian-minmax-query.md)を参照する。

## Historianの記録期間と欠測証拠（H2b3）

`store/evidence.rs`がPlanRef／TimedStart／ClockStamp／GapEvidenceと、timed begin／close・interrupt・gap保存・session_evidence照会を所有する。`store/mod.rs`は既存begin／closeと原子transactionを共有し、新tickのreceipt再送判定後に証拠frontierを同transactionで進める。SQL／I/O失敗のNeedsReopenとwriter／reader所有を維持する。

`store/schema.sql`のDB format 2はimmutable plan snapshot、sessionの時刻根拠、局所gap ledgerと索引・FKを追加する。format 1や版不一致はopenで拒否し、自動migrationしない。`evidence/tests.rs`は一時DBとエラー／process終了で、根拠・状態・counterの原子性、再送、clock規則と区間矛盾、非変更拒否を確認する。証拠保存と公開coverage投影を分け、後者は以下のH2b4で同snapshotから検証する。

## Historianの証拠からのcoverage投影（H2b4）

`store/query/coverage.rs`がsession／plan／永久descriptor／gapの参照・状態検証、他domainの可能期間を除く区間演算、残存欠測内recordのSQL EXISTS確認、結合・unknown補集合・最大256区間を所有する。`query/mod.rs`はraw／minmaxから同じ関数をsnapshot内で呼び、EvidenceLimit／CoverageLimitを公開する。`query/control.rs`は既存予算に加えて証拠JSON本文64 KiB／要求入力合計8 MiBをparse前に検査する。入力合計は利用者が下げられる出力bytesとは独立し、全系列で共有する。

`query/coverage/tests.rs`が他session・未確定終了・untimed、snapshot競合、端点、上限、破損参照・永久descriptor照合と取消後cleanupの14単体試験を担当する。`tests/query_fixtures.rs`はtimed開始／gap／終了を組み立て、`examples/history-coverage-cases.json`の6成功出力を実SQLiteと比較する。TS `history-contract.test.ts`も同じ期待resultを共有する。[H2b4設計](../design/runtime/historian-coverage-projection.md)を参照。保持・容量・復旧・recorder・製品API／画面接続は後続。

## Historianの原子trimとexpired（H2c1）

`store/retention.rs`がTrimRequest／TrimReceipt、記録停止中のCAS付きcutoff、全member tick単位の候補・receipt照合、ledger／削除／fenceの原子commit、有限予算を所有する。cleanupは以下のmaintenance共通guardで、失敗時はpanic中もwriterをNeedsReopenへ固定する。同moduleのfence検証をappend／trim／queryで共有し、`store/mod.rs`は既存tick receipt再送の後で新tickのcutoffを検査する。`next_commit`は同transaction内のConnectionを受け、呼出側がSQLごとの予算を課金する。

`schema.sql`のformat 3はretention_state／retention_operations／expired_samplesと全store時刻・tick member検索の索引を追加する。`query/coverage/expired.rs`が同snapshotの実削除timestampの検証と優先overlay、`coverage.rs`が全証拠の最終coalesce／256区間・残存record確認を所有する。`query/control.rs`のBudgetはstore内部で共用し、公開APIを増やさない。

`retention/tests.rs`の13単体は原子性・receipt再送・fence・上限・異常時刻・SQL failure・process終了・取消／panic cleanupを担当する。`query/coverage/expired/tests.rs`の5単体がsnapshot競合とcoverage・上限・破損を検証する。`tests/query_fixtures.rs`は`examples/history-retention-cases.json`の6ケースを実SQLiteから照合し、TS／ブラウザも期待resultを共有する。自動保持・物理消去・receipt GC・容量運用は[後続](../design/runtime/historian-retention.md)。

## Historianの容量診断と明示checkpoint（H2c2）

`store/maintenance.rs`のStorageDiagnostics／CheckpointReportとSqliteStoreの2 APIが、SQL page snapshot・filesystemの別sample・reader lease数、64 MiB事前guard、一度だけのPASSIVE結果分類を所有する。DB fileは両APIのSQL開始前に検査し、diagnosticsは後段でもfile長をsampleする。Complete／Incomplete／Busy／NoWalを区別し、成功後のlate cancellationではreportを捨てない。内部I/Oのhard deadlineは保証しない。

同moduleの`Operation`がprogress handler解除→rollbackと直接needs_reopen保持を共通化し、retentionもこのguardを使う。`maintenance/tests.rs`の15単体（child worker含む）が診断・free page・上限・各失敗とprocess終了後の整合を担当する。`query/tests.rs`の追加1単体がreader snapshot pin中のIncompleteと旧query維持、解放後Completeと所有を確認する。既存ブラウザ契約5件も回帰する。公開History JSONやTS/UIへ新DTOを接続せず、[H2c2設計](../design/runtime/historian-maintenance.md)のlibrary境界を維持する。

所有者不在を前提とする`store/test_support.rs::reopen_unowned`は、並列process試験のFD寿命と整合する一時的なlock競合に備え、Busyだけを最大1秒retryする。TempStore::openと、形式／identityなどの非Busy結果を検証するfixtureで共用する。他のエラーは即失敗する。Unixの複製FD回帰で待機と製品の即時Busy拒否を確認し、所有競合の試験は製品APIを直接使い続ける。

## HistorianのSQLite FULLと復旧（H2c3）

`store/maintenance.rs::sqlite_failure`がSQL原因と協調取消の境界を所有し、retention／maintenanceが共用する。primary OperationInterruptedかつ対応control失敗の場合だけControlへ変換する。FULL／I/O等を隠さず既存after_writeでwriterをNeedsReopenにする。公開error型とformat 3は維持する。

`store/write_failure_tests.rs`の6単体が、通常append自然増大のFULL、TEMP triggerでのappend／plan／gap／close／trimの実FULL、rollbackとreceipt／session／fenceの復旧を担当する。pressure table／trigger／max_page_countはprivateな使い捨てDBだけへ適用する。`maintenance/tests.rs`が同writerのFULL＋取消と期限切れでの分類、`retention/tests.rs`がaux SQLiteの実FULLをhookから渡す取消併発を検証する。両者を本writer trimのFULL試験と混同しない。既存process終了とブラウザ契約5件を回帰し、[H2c3設計](../design/runtime/historian-write-failure-recovery.md)の未検証境界を維持する。

## Historianの永続保持job（H2c4）

`store/retention/jobs.rs`がJobRequest／JobStepRequest、begin／step／status、連番とstable receipt、quiescent gate、pendingから公開証拠への移動、完了fenceを所有する。`retention.rs::validate_ticks`は単発trimとjobで対象member／receiptの照合を共有する。begin／appendはreceipt再送を先に判定し、active jobがあれば新規操作を拒否する。共通run_maintenance／Operationで有限予算・取消・rollback・NeedsReopenを維持する。

format 4のretention_jobs／retention_job_steps／retention_job_pending／job_expired_samplesが進捗を保存する。`query/coverage/expired.sql`は単発／job両sourceの参照・最新step／累積件数・重複を検証し、連続msを最大256 islandへ集約する。`expired.rs`は有限行の検査とoverlayを担当し、最終coverage256区間と残存rawの拒否は既存coverage.rsへ残す。

`retention/jobs/tests.rs`の18単体（child worker含む）が1025集中／連続、入場・再送・破損・FULL・process終了・取消とcleanupを確認する。`query/tests.rs`の追加1単体が途中stepとsnapshotを確認し、`tests/query_fixtures.rs`が`examples/history-retention-job-cases.json`の6ケースを実SQLiteと照合する。TS／ブラウザも同じ期待resultを共有する。[H2c4設計](../design/runtime/historian-retention-jobs.md)の後続範囲を維持する。

## Historianの復旧状態照会（H2c5）

`store/recovery.rs`がStoreRecoveryState／RetentionFence／FenceSource／ActiveJobRecovery／StepRecoveryと`SqliteStore::recovery_state`を所有する。最初のlast_commit readでsnapshotを固定し、fenceの最新出典と同率重複、active session／jobの小件数照会、active sessionの型付きspec・sequence・最新receipt headerを検査する。論理状態を更新せず、内部commit位置をH1 snapshotIdへ混ぜない。

`retention/jobs.rs`はJob::into_statusを既存statusと共用し、recover_active／validate_completed_source／check_headで型付きjob・最新step・実MAX stepとfenceの整合を検証する。共通run_maintenance／Operationで予算・read transaction cleanup・poison規律を維持する。

`recovery/tests.rs`の15単体（child worker含む）が初期状態・active session・IDなし再起動発見・途中／完了・正確な再送・出典更新・stale値・同snapshot・読取専用性・破損・失敗とcleanupを確認する。既存ブラウザ契約6件も回帰する。新APIはRust library内に限定し、自動driver・製品transportは[後続](../design/runtime/historian-recovery-state.md)。

## Historianの保持候補の時刻安全判定（H2c6）

`store/retention/clock_guard.rs`がRetentionClockPolicy／ClockSample／GuardStateと純粋関数`assess_retention`を所有する。full policy snapshot、2 sampleのwarmup、wall／monotonic連続性、sticky Suspendedと明示rearmを扱い、候補上限・既存job・記録停止待ちからactionを返す。OS時計やtimezoneを読まず、job ID生成・DB操作をしない。

`clock_guard/validate.rs`はpolicy／保存guard／recovery DTO／safe cutoffの構造・相互関係を検証する。jobの直近receiptを差し引いた過去tick・観測数の範囲もu128で検査する。新sampleの不正はInvalidInputへ逃がさず停止状態に残す。proposalは判断時点の説明で、実行tokenではない。

`clock_guard/tests.rs`は状態・優先順位・算術境界、`tests/invalid.rs`は不正入力と累積件数、`tests/integration.rs`は隔離DBの無変更性・明示job実行・記録close・stale拒否を担当する。新規22単体のうちDB統合4件、既存ブラウザ契約6件を回帰する。自動host・製品policy／信頼時計・recorder調停は[後続](../design/runtime/historian-retention-clock-guard.md)。

## Historianの一回分の保持coordinator（H2c7）

`store/retention/coordinator.rs`がCoordinatorInput／Intent／Report／Outcome／Errorと`SqliteStore::coordinate_retention_once`を所有する。recoveryを一回、assessを一回、明示beginまたはstepを最大一回呼び、観測と適用を別transactionのまま接続する。Beginはproposalとのcutoff／fence一致、ContinueExistingはactive job ID一致を確認し、正確なrequestを既存APIへ渡す。

reportは評価済みのnext_state／assessment／recoveryを操作エラーでも保持する。InvalidInput時だけrearm_required=true。既存job／maintenanceの予算・cleanup・poisonを再利用し、同controlのdeadline／tokenを渡す。自前loop・retry・ID生成・次step選択・session終了は追加しない。

`coordinator/tests.rs`の9単体がread-only観測、開始条件、再送・発見、時計停止と明示継続を、`tests/failures.rs`の7単体が取消・予算・入力不正・競合・SQL／実FULLとreport保持を担当する。既存ブラウザ契約6件を回帰する。製品scheduler／信頼時計／recorder協調は[後続](../design/runtime/historian-retention-coordinator.md)。

## Historianの明示duration policy（H2c8）

`store/retention/policy.rs`がCutoffRule／DerivedCutoff／CutoffErrorと純粋`derive_cutoff`を所有する。elapsed msをreference UTC msから広い整数で引き、safe範囲を検査する。policy検証は`clock_guard/validate.rs`を共用し、default・丸め・timezone・DB操作を持たない。

`clock_guard.rs`はcutoff_ruleを全policy snapshotに含め、ExplicitCandidate／SomeとElapsed／Noneのmodeを検査する。clock評価・active job・非stable待機の後、安定した新候補だけを内部導出し、失敗はCutoffComputationFailedへ停止を保持する。`coordinator.rs`はOptionをそのまま渡し、従来のproposal一致とreport保持を使う。

`policy/tests.rs`の7単体が整数・policy／mode・時計停止・rearmを、`tests/integration.rs`の5単体が実DBの停止待ち・canonical Begin・削除境界とraw／expired・上限・既存job継続を担当する。既存Explicit guard／coordinator試験は明示mode／Someへ移行し、ブラウザ契約6件を回帰する。暦日保持・製品policy／短縮プレビューは[後続](../design/runtime/historian-retention-duration.md)。

## Historianの保持変更の実データ影響preview（H2c9）

`store/retention/preview.rs`がRetentionPreviewRequest／RetentionPreview、policy影響・差分・件数DTOと`preview_retention_change`を所有する。elapsed policyを同referenceで導出し、提案／比較／非空差分側の最大3集約とtick／observation partitionを検証する。比較policyをappliedと扱わず、削除や適用を行わない。

`preview/validate.sql`はmax cutoffで選択されたtickの全memberを検査し、member集合・時刻／clock／commit・session／参照・ASCII IDとNULを照合する。spec／receipt JSON本文や値の全監査は実stepへ残す。`counts.sql`はrawをRustへdecodeせず、tick／observation／distinct seriesとsample extremaを集約する。単一Budgetで部分countを返さない。

`recovery.rs::read_snapshot`へ既存復旧照会のtransaction内部読取を抽出した。既存`recovery_state`とpreviewが同じhelperを使い、各callerがBEGIN／ROLLBACKを所有する。last_commit初回readのsnapshot pinと既存hook／予算・cleanup・poisonを維持する。

`preview/tests.rs`の6単体が件数・差分・境界・active／partialを、`tests/failures.rs`の8単体がreadonly、同snapshot、破損／NUL、1025tick／有限予算、取消・panic・SQLfailure／rollback poisonを担当する。既存recovery15単体とブラウザ契約6件を回帰する。永続policy適用・製品管理口は[後続](../design/runtime/historian-retention-preview.md)。

## Historianの保持policy原子適用（H2c10）

`retention/application.rs`がAppliedRetentionPolicy／PolicyPreparationRequest／Preparation／PolicyApplyRequest／Receiptと実applied比較preview・原子適用を所有する。同request再送を先に照合し、新規要求ではapplied revisionとpreview snapshotをCAS、active job拒否、同transactionのfresh preview、immutable定義／operation／current pointerを保存する。削除やguard rearmは行わない。

`application/read.rs`がdefinition起点、current pointerと最新世代／commit、型付きrequest／receipt／保存previewを検証する。直前世代はmetadataだけで比較し、前receiptを再帰decodeしない。`recovery::read_snapshot`は実appliedを同snapshotで返す。`preview::build_preview`と`validate_saved_preview`は新規集約と保存結果の意味検証を共有する。

format 5のpolicy定義／適用／stateとjob.policy_applied_revisionが永続根拠を所有する。`jobs.rs`はcoordinator専用bound beginのwrite transaction内で現在appliedの世代・全文を再照合し、内部StoredJobRequestと列のoriginを一致させる。`coordinator.rs`は新Beginの未適用／不一致をNoWriteとし、Observe／固定job継続と直接保守APIを維持する。policy／preview／recovery保存DTOのDeserializeを追加し、GuardState復元は増やさない。

`application/tests.rs`の5単体が適用・実比較・CAS・記録／job・再送・bound source、`tests/failures.rs`の10単体（child worker含む）が容量不足・取消／fault・破損・旧format・origin・非再帰・SQLpoison・process5境界を確認する。coordinatorの新1単体が判定とbegin間のpolicy変更を検証する。既存coordinatorの正常Begin試験は適用済みElapsedへ移行し、counterは適用commitを含める。ブラウザ契約6件を回帰し、[製品統合](../design/runtime/historian-retention-policy-application.md)は後続とする。

## Historianの位相固定周期recorder（H3a）

`src/recorder.rs`がRecorderのstart／step／stop、固定anchorとslot計算、clock連続性、capture後のslot再評価、実UTC tick、missed gap、terminal cleanupを所有する。最大一capture／一gap／一tickで同期実行し、source／DB処理完了を次anchorへ加算しない。予定slotと連続commit sequenceを分離し、horizon外にtickを押し込まない。

`recorder/types.rs`が明示Config、Clock／Source trait、counter／ObservedSlot／Report、停止原因とcleanup結果を所有する。`recorder/clock.rs`はInstant originと実SystemTime、取消確認付きabsolute waitを担当する。無制限のイベントvector・背景task・queue・実SDK接続は追加しない。

`store/types.rs`の既存ID／SessionSpec／Tick検証をcrate内で共用し、検査を複製・弱体化しない。test_supportのcrate内可視性とconnection accessorはcfg(test)のfixtureだけに限定する。製品のwriter lock／再open規律は維持する。

`recorder/tests.rs`の5単体が仮想1h／各系列3600点・相対sleep対照、overrun／gap／raw・minmax、capture境界／horizon、無値・固定source・sourceTime、early wakeを担当する。`tests/failures.rs`の11単体が取消・clock／epoch／source異常・overflow・実FULL／gap成功後失敗・std時計待機を担当する。ブラウザ契約6件を回帰する。専用SDK所有・永続slot台帳・複数group／queue・保持協調は[後続](../design/runtime/historian-periodic-recorder.md)。

## Historianの専用SDK入力（H3b）

`crates/scada-runtime/src/recorder_source.rs`がUIに依存しないSDK handleとSnapshotSource実装、sticky error、世代の前進、shutdown／取消／再呼出しの結果保持を所有する。SDK状態を一度cloneし、別pumpや表示watch cacheを挟まない。正常joinが未確認なら終了再呼出しでも成功へ変えない。

`recorder_source/plan.rs`がSessionSpecと選択時catalog／binding pinを検証し、固定groupの要求を生成する。`projection.rs`が件数上限、同世代metadata、identity／値側source、Quality／無値・sourceTime／SourceEpochを検査する。catalog収集周期をHistorian記録周期へ読み替えず、identity変更時はwholegroup停止する。

`scada-historian/src/store/types.rs`の公開`SessionSpec::validate`が既存内部検証へ委譲する。SDKの依存方向はruntime→historianとし、HistorianコアにSDK／tokioを持ち込まない。DB format 5・H1・周期計算は維持する。

`recorder_source/tests.rs`の8単体がpin・epoch・Quality／source・値の境界とsnapshot上限を担当する。`crates/scada-runtime/tests/recorder_source.rs`の9統合がloopback Hub→SDK→spawn_blocking上のH3a→実SQLite、exact replayによるepoch保存、raw／minmax、未解決／切断／再接続、source変更、UI寿命独立、Unauthorized・shutdown取消／再呼出し・Dropを検証する。[設計・SDKの限界・後続](../design/runtime/historian-sdk-source.md)を参照する。

## Historianの単一group実行Host（H3c）

`crates/scada-runtime/src/recording_host.rs`がwriterと一つのblocking JoinHandleを所有し、start／request_stop／取消安全join／take_storeを提供する。開始は受理、FinishedUnjoinedは未join、Joinedは結果付きのidleとして区別する。Dropは取消要求だけで、blocking workerの完了・lock即時解放を偽称しない。

`recording_host/types.rs`がoptions、opaque run token、phase、sanitized progress／status、詳細completionを所有する。`worker.rs`がH3a反復・専用SDK shutdown・writer返却を担当する。status更新は同runへ限定し、StoppingをRunningで上書きしない。最新観測／各receiptを固定個数で残し、観測とreceiptが別stepである可能性を維持する。詳細エラーを監視statusへ流さない。

`scada-historian/src/recorder/types.rs`のRecorderConfig検証と`store/evidence.rs`のPlanRef検証を公開し、既存start／TimedStartでも同じ検証を共用する。保存形式と位相固定周期は変更しない。

`recording_host/tests.rs`の6単体が制御gate、取消・Drop中writer所有、panic／Faulted、開始前取消、旧run／phase、receiptと診断を担当する。`crates/scada-runtime/tests/recording_host.rs`の7統合がcurrent-thread SDK→Host→実SQLite、有限終了／raw照会、再join／差替え、開始／SDK終了失敗を検証する。既存source統合と共有するloopback fixtureは`tests/support/recorder_hub.rs`。実FULL／時計異常はH3aから継承し、Host固有試験の範囲と[後続](../design/runtime/historian-recording-host.md)を区別する。

## Historianの記録pauseと保持協調（H3d）

`crates/scada-runtime/src/recording_host/retention.rs`がturn入力／token／completion、Host所有guard snapshot、保持workerと取消安全joinを所有する。既存coordinate_retention_onceを一回呼ぶだけに限定し、予算・applied照合・exact step再送は既存store契約へ委ねる。

`recording_host.rs`が記録workerとの相互Busy、clean pause、新session／直前epoch差、job_pending／rearm_requiredによる再開拒否を適用する。保持中も元のclean completionを維持し、join時にwriter・next_stateを必ず回収する。Dropは両workerの取消を要求し、完了前のlock解放を偽称しない。新recording開始で過去turn completionを無効化し、guard／停止状態は消さない。

`recording_host/retention/tests.rs`の7単体がguard／失敗停止状態、全clean拒否条件、保持join取消・Drop／panicを担当する。`crates/scada-runtime/tests/recording_retention.rs`の5統合がmock Hub→記録→実applied保持job→step再送／expired→明示再開、異常・未適用／再利用拒否を検証する。既存Host差替え試験もfresh epochへ揃えた。[設計・状態の意味・試験範囲](../design/runtime/historian-recording-retention.md)を参照する。

## Historianの非同期History読取Host（H4a）

`crates/scada-runtime/src/history_host.rs`が一つのHistoryReaderと一つのblocking JoinHandleを所有し、start_query／exact tokenのcancel・join／take_readerを提供する。結果watchや無制限queue、暗黙fallback／再試行は作らない。未join Busy、通常エラー後再利用、ReaderUnusableとpanicの停止、Drop中lease保持を担当する。

`history_host/types.rs`がopaque要求token、軽いphase、H1結果またはQueryErrorを持つcompletionを所有する。coreの`store/query/mod.rs`に共有validate_query_request／HistoryQueryModeを抽出し、受理前8KiB／H1検証と既存readerのmode一致検査を共用する。QueryControlは同じdeadline／token／予算をworkerへ渡す。

`history_host/tests.rs`の7単体が拒否・token・取消join・待機中deadline・reader再利用・Drop／panic分類を担当する。`crates/scada-runtime/tests/history_host.rs`の5統合がraw／minmax・無値・unknownSeries、2lease、結果不変性、mock Hubの記録中検索から保持後expiredまでを検証する。製品transport／画面接続とは分けて[設計と試験境界](../design/runtime/historian-history-host.md)を参照する。

## History配送と共通Trend表示（H4b1）

`apps/banto-scada/src/lib/history/presentation.ts`が差替え可能なHistorySourceとcontrollerを所有する。一実行＋最新一待機、opaque token、query全文照合、Abort後のquiescence待ち、旧結果／sourceの拒否、状態通知の再入を扱う。`owned-json.ts`がaccessorを評価しないplain JSON所有とbyte／depth／node制限・凍結を担当する。H1 moduleは公開type aliasだけを追加し、validatorを複製しない。

2026-11-21（#359）に minmax の描画を共通部品へ置き換えた: `TrendView.svelte`は minmax を`@banto-industrial/trend`の`TrendChart`で1枚に重ね（segment ごとにペンを分ける・bool は 0／1 を固定した段線・凡例に系列IDと目盛りの持ち主）、raw は上流の点の表示（banto-industrial#1274）が整うまで旧表示の`RawTrendView.svelte`を出す。H1 → 部品の区間とペンの写し（`historyTrendPens`。segment ごとの別の path、bool は `boolSteps` で段の形）と hex に近い色の枠の選択は`history/trend-adapter.ts`。`history/trend-model.ts`は旧表示のための投影（validated H1から観測／bin／coverageを変えずにsegment別laneへ）を持つ。設計は[置き換えの節](../design/runtime/historian-history-presentation.md#共通部品への置き換え3592026-11-21日本時間)。

2単体fileの新規36件が配送・所有・再入・budgetと既存SQL結果projectionを担当する。`history/__fixtures__/HistoryPresentation.svelte`はe2e entry差替えだけでmountし、`e2e/history-presentation.spec.ts`の6件で両テーマと表示・取消・旧応答を受け入れる。既存H1 browser6件も回帰した。通常main／App／Projectは変更せず、[次の接続と限界](../design/runtime/historian-history-presentation.md)を分ける。

## 通常Appの履歴検索workspace（H4b2）

`lib/history/workspace-model.ts`がinprocess HistoryService／context契約、1MiBのplain JSON所有、H1 ID grammarを共用するAJV検証、Project ID／revision照合、canonical UTCとform予算からのH1 query生成を担当する。Hub tag名や最新metadataから系列IDを推測しない。

`lib/history/time-input.ts`が履歴の時刻入力の純関数（UTCとローカル時刻の相互変換、直近N分の範囲、期間の単位付き表示）を担当する。offsetは引数で受けTZに依存しない。内部・IPCの値はUTCのまま。

`lib/history/HistoryWorkspace.svelte`がModalの外に一つのcontrollerを保持し、Project object／workspaceGeneration／service identity／openのtupleと即時derived guardで表示・取得の寿命を扱う。form編集・close・差替えはsourceを一度undefinedにして旧結果を退役するが、未終了Promiseの物理slotは維持する。Appはoptional historyService、open flag、Project採用時closeと編集shortcut遮断を所有する。`designer-actions.ts`の表示menuに共通actionを追加し、常設menuも同じ入口を使う。

`workspace-model.test.ts`の新規39件がcontext所有・制限・UTC・選択とquery予算を検証する。`e2e/history-workspace.spec.ts`の新規8件は通常Appを保ちテストentryでserviceだけを注入し、両テーマ・未接続・寿命・検索・Project書出し不変を受け入れる。既存History／menu／Projectの24件も回帰した。正式wire API／adapter、永続Trend shape、Project schemaはこの工程で変更しない。[設計と限界](../design/runtime/historian-history-workspace.md)を参照する。

## 永続Trend定義・画面参照の設計入口（H4c）

[採用設計](../design/runtime/historian-trend-definition.md)が、独立した共通SchemaとRust／TS validator、ProjectのTrend原本とscreen参照shape、描画actionから既存HistoryWorkspaceへ渡す境界、接続namespaceの照合と寿命、copy／Undo／Symbol制限、受入・PR分割を定める。H4c1の独立契約とH4c2のProject 0.36.0保存・静的参照shapeを以下に実装する。保存定義からの履歴取得は下記H4c3へ分ける。

## 独立Trend定義の共通契約（H4c1）

`crates/scada-model/schema/trend-definition.schema.json`はstandalone文書と再利用するdefinition／penを所有する。H1のcanonical ID resourceへ外部参照し、Rust `scada-model/src/trend_definitions.rs`とTS `lib/trend-definitions.ts`が同梱schemaをローカル登録する。nativeは未登録retrieverを拒否し、ネットワーク取得へfallbackしない。crate依存を増やさない。

nativeの`validate_trend_definitions(&Value)`／`TrendDefinitions::from_value`／`as_value`と、TSの`validateTrendDefinitions`／`parseTrendDefinitions`が有限走査・Schema・意味検査・owned snapshotを担当する。JSON byte計数では有効な整数値の表記を揃え、TSだけに存在するaccessor／prototype／cycle等は既存`history/owned-json.ts`で拒否する。新しいscalar検査はTrend側に閉じ、H1や既存HistoryContextの受理を変えない。

`examples/trend-definition-cases.json`85件をnative `trend_definitions/tests.rs`、TS単体、`e2e/trend-definitions.spec.ts`で受け入れる。大きい入力はTS `lib/__fixtures__/trend-definition-cases.ts`とnative test helperの同じrecipeで生成し、fixture本体へ1MiBの値を重複保存しない。新規native4単体・TS96件・Chromium2件が所有／Unicode／予算／H1参照を担当し、既存History browser14件も回帰する。fixtureはテスト専用であり、validatorはH4c2のProject経路から呼び出す。[Projectへの組込み条件](../design/runtime/historian-trend-definition.md)を残す。

## ProjectのTrend定義と静的参照配置（H4c2）

`project.schema.json`のoptional trendsとtrendInstance、TS `project.ts`とnative `lib.rs`がProject 0.36.0を所有する。Trend／H1 resourceのローカル登録、H4c1 wrapperによる意味検査／予算再利用、内部参照存在・Symbol禁止を担当する。`trend_definitions::schema_options`がnativeの同梱resourceと外部取得拒否を共用する。global UUIDとTrend原本のID poolは分ける。

`editor/trend-handler.ts`がsave-trend／remove-trend、`single-object-handler.ts`がmake-trend-uniqueと参照変更を扱う。finish／recordEditが候補検証・no-op・revision・Undoを維持する。`TrendDefinitionsDialog.svelte`はlocal draftと有限pen編集、`designer/controllers/recording-trend-windows.svelte.ts`（R7e2）がProject object／generation／screenを捕捉したowner（`trendRequest`・`currentTrendRequest`）とcallback（`openTrendDefinitions`・`saveTrend`・`removeTrend`）を持ち、Appは`withScreen`・`edit`・配置の枠を host で渡す。Inspectorは参照とdraft baselineを所有する。メニューは既存action生成を共用する。

`TrendPainting.svelte`は値・queryを持たないSVGカード。metadataをApp→CanvasWorkspace／Minimap→Renderer→ObjectPainting／ScreenViewと、PreviewWindow→ScreenPaintingへ渡す。`clipboard.ts`はTrendを含むsystem clipboardを依存screenまで含めて拒否する。通常のduplicate／array／screen duplicateは原本参照を維持する。

`examples/trend.project.json`と`trend-placement-cases.json`18件をTS `__fixtures__/trend-placement-cases.ts`・`project-trends.test.ts`、native `trend_project_tests.rs`で受け入れる。新規TS26／native1が原子性・意味検査・参照・共有／独立化・拒否経路を検証する。`e2e/project-trends.spec.ts`の新規6件は通常Appの保存・再読込・Undo・draft・全投影とsystem clipboard拒否を担当する。H4c3の[検索接続と寿命](../design/runtime/historian-trend-definition.md)は下記の単一workspace側で担当する。

## 保存Trendの検索と接続宣言（H4c3）

`history/workspace-model.ts`がcontext v1／v2の同じ所有・予算検証、v2必須namespaceと全pen解決、共通Trend validatorによる定義snapshot、明示終了UTCからの安全な差引・四桁年roundtrip、定義順H1 query生成を担当する。namespaceはH1へ追加せず、このservice宣言の照合に限る。`saved-preset.test.ts`18件と既存context39件が純粋境界を検証する。

`designer/controllers/recording-trend-windows.svelte.ts`（R7e2、`openTrendHistory`・`historyPreset`・`currentHistoryPreset`・`historyOpen`）がProject／世代／起点画面・配置／openごとのtokenを持つpreset要求を所有し（読取の枠の`historyController`は運転表示の出入りで描き直すため`App.svelte`が持つ）、現在Projectから配置・定義を再取得する。`HistoryWorkspace.svelte`は既存のcontroller一つを維持し、preset identityも即時guardへ含め、未完了Promiseを残したまま条件・結果をclearする。preset中は終了UTCだけを編集でき、明示解除で手動formへ戻る。`TrendView.svelte`は検証済みpen presentationをseriesIdで対応させ、別名を凡例に、系列IDを凡例の添え書きに出す。

`TrendPainting.svelte`の任意SVG actionを`ObjectPainting`→`Renderer`／`CanvasWorkspace`ではpreviewだけ、`ScreenPainting`／`PreviewWindow`では独立Popupだけに接続する。`ScreenView`と`Minimap`へcallbackを流さない。`PreviewPopups.svelte`は画面targetと別にinstance tokenを持ち、close／destroyでAppの当該presetを退役する。Inspectorは編集時の同じ入口を呼ぶ。SVG focusはBanto公開Modal fallbackで戻す。Rendererのroleは操作可能な可視Trendがあるpreviewだけgroupとし、通常画像・非表示Trend・editのimgを維持する。`project-trends.spec.ts`でroleとkeyboard／focusの切替を受け入れる。

`e2e/saved-trend-history.spec.ts`は通常Appにテストentryだけからserviceを注入し、両テーマ・raw／minmax・namespace／系列不足・v1 gate・unknownSeries・保存不変・起点寿命・別preset／service差替え・Abort非協力時active1・色／別名・keyboard／focusを検証する。実adapter、Project版、H1、native、記録Hostはこの工程で変更しない。

## 記録計画の管理・適用の設計入口（H5）

[記録計画管理の設計](../design/runtime/historian-recording-plan.md)は、P5のdesired／deployment／applied分離、有限な独立JSON契約、永続適用のCAS／receipt、単一group supervisorと復元・失敗境界を定める。設計PR #42は文書のみの変更で、以下H5aから工程ごとに実装・検証責務を追加する。H5a〜H5cの台帳・activation・supervisorの実装責務は下記へ分離している。[H5d詳細設計](../design/runtime/historian-recording-project.md)のd1でProject保存を実装し、編集・管理画面はd2〜d4へ分ける。

現行の`scada-historian/src/store/evidence.rs::PlanRef`はID／revisionのsession根拠で、計画本体・hash・配布台帳ではない。`scada-runtime/src/recorder_source/plan.rs::SdkRecorderPlan`が一つのHub・周期と固定member／SDK pinを検証する。`recording_host.rs::RecordingHost`はwriterとworkerを所有し、startの受理とRunning、停止要求とjoin完了を区別する。新しい管理層はこれらの契約とH3d保持gateを迂回しない。

## 独立desired記録計画の共通検証（H5a）

`crates/scada-model/schema/recording-plan.schema.json`が版付きDesiredRecordingPlanの構造とcanonical H1 ID参照を持つ。native `recording_plan.rs`とTS `recording-plan.ts`が予算・member/name一意性・blank/scalarを含む受理、owned wrapper／frozen snapshotを所有する。未知fieldを全階層で拒否し、順序・文字列・disabled設定を保持する。ProjectのSchemaへはまだ組み込まない。

native `json_contract.rs`がTrendと記録計画のcompact JSON byte・node・depth walkとblank定義、TS `json-text.ts`がbounded owned JSONのscalar／blankを共有する。`history/owned-json.ts`はH5a用node上限引数を受け、従来callerの既定250,000を維持する。予算計数や名前の判定を各契約に再実装しない。

`examples/recording-plan-cases.json`139件をnative `recording_plan/tests.rs`、TS `recording-plan.test.ts`で共用する。TSの`__fixtures__/recording-plan-cases.ts`とnative test helperが大きな不正入力のrecipeを同じ値へ展開する。browserは通常Appを保ちmoduleを評価し、remote schema取得なし、所有／member順、Project書出し不変、未知Project fieldの拒否を確認する。通常mainへテスト用serviceやvalidator画面を追加しない。

## 記録計画の永続台帳（H5b1）

`scada-historian/src/store/recording_plan/types.rs`は管理APIのowned型、`canonical.rs`はH5a再利用・mapping検証・member順／整数表記の正規化・SHA-256・完全な解決照合を持つ。`mod.rs`はQueryControlを保持する同期API、`write.rs`はreceipt先行のCASと一つのapply transactionを担当する。

`read.rs`は必須singleton／head／count、直前commit、canonical request・receipt、desiredの初利用、過去mapping／保持版の有限検証を行う。applied／desired／mapping／previous commitはindexed JOINで取得し、standalone readと共通の純粋validatorへ渡す。保持applicationのreadも定義／previousを同様に結合し、本文bytesとSQL／VM課金を維持する。`reservations.rs`は恒久metadataと検索非公開の予約を照合し、first-use applicationのenabledな解決内容を非再帰で検証する。同一apply transactionのread区間でfirst revision単位のEvidenceCacheを旧applied／新mappingの両検証へ共有し、過去全receiptへの再帰と重複decodeを避ける。256行上限・予約検証・使用時のcommit境界は維持する。format6の`schema.sql`は台帳・予約・適用member索引を所有し、`store/mod.rs`の共通begin入口が過去session再送後にmanagedな新規開始を拒否する。

`query/control.rs`の`bounded_text`は新管理本文128KiBまでの共有8MiB計数を持ち、既存`evidence_text`は64KiBを維持する。新APIはdecoded rowsを最大256に絞り、既存maintenanceの取消・VM・rollback・poison／writer所有を共有する。`recording_plan/tests.rs`と`tests/validation.rs`／`failures.rs`がCAS／再送・8member・identity・job・容量・破損・FULL・各境界のprocess exitを一時DBで検証する。H1出力と通常Appの既存browser契約を回帰し、SDK／supervisor／UI／製品transportは追加しない。

## 停止前の記録計画チェック（H5c2a）

[採用設計](../design/runtime/historian-recording-supervisor.md)に従い、`store/recording_plan/preflight.rs`が既存HistoryReader上のmapping／apply候補検査を公開する。`prepare.rs`はwriteとread-only snapshotで共有するReplay／候補判定、CAS、immutable本文、容量、解決、予約identity検査を所有する。writerはactive session／jobを引き続き拒否し、preflightだけがactive sessionを候補に含める。

`query/management.rs`は管理StoreErrorを保つread-only snapshot実行と既存guardの共有を担当する。HistoryReaderのhealthy fieldはpanic時のcleanup失敗も保持し、Historyと管理の双方で再利用を拒否する。新connection／lease枠／writer転送は作らず、2reader上限、元deadline/token、256行・文書128KiB・入力8MiB・VM/出力上限を維持する。

`preflight/tests.rs`と`query/management.rs`の14新規テストが、稼働中の検査、writerとのsnapshot一貫性、Replay／競合、予算、readonly authorizer、取消／panic／cleanup失敗、SQL障害、2leaseとlockを確認する。既存validationへ4,096mapping版と32 origins／異なる保持版／8memberの稼働中・停止後チェックを追加した。Host停止・管理turn・SDK再解決・再開supervisorはc2b/cである。

## 記録開始の原子的bindingと復元照会（H5b2）

`store/recording_plan/activation/types.rs`は専用要求、immutable receipt、mutable SessionStatusとlatest snapshotを所有する。`mod.rs`はQueryControl付きAPI・必須head/countと索引によるmanaged session/evidence/永久metadataの関係検査、`write.rs`は現在版CAS／fence／新session・epochと同commit保存、`read.rs`は過去applied・開始receipt・session member・最新tick receipt・timed evidence・recording_plans初利用の有限照合を担当する。

`evidence::save_start`はconnectionと任意Budgetを受ける共通helperへ一般化し、独自transactionや採番を行わない。manual beginは従来のgateと検証順を維持し、activationは同transactionで予約／恒久metadataを照合後に未存在metadataと全member/sessionを保存する。`types.rs`のSessionState／SessionStatusへSerializeを追加したが、H1や製品transportの契約は変更しない。schema.sqlはDB7のactivation ledger/stateとepoch／first-use索引を所有する。

`activation/tests.rs`と`tests/failures.rs`はnative20件（process worker含む）。通常開始・再apply・旧再送・restart、異なる8予約元の8member、4,096件上限、metadata欠落、FULL＋取消、cleanup拒否、各COMMIT境界を一時DBで検証する。既存query/manual/保持/hostを回帰し、browserはH1／desired契約を維持する。worker開始とSDK fresh pin、Runningの管理はH5cに残す。

## managed計画からのRecorder開始（H5c1）

`scada-historian/src/recorder/managed.rs`がManagedRecorderStartの純粋検証、既存activation拒否、同writer上の保存spec/PlanRef照合、clock anchorとnative activationを担当する。`recorder.rs`のmanual/managedは有限horizonとfrom_anchorを共用し、stepの絶対deadline・実測時刻・欠測／close／interruptを変更しない。新RecorderStartErrorはAlreadyActivated／ManagedBindingMismatch／ActivationUnconfirmedを区別する。

`recording_host.rs::start_with`は両開始戦略で同じ所有・latch・clean-pause guardを使い、DB処理をblocking Workerへ渡す。`worker.rs::Start`が専用開始を選び、managed controlの取消tokenをrun全体へ共有する。成功receiptはRecordingCompletionへだけ保持し、watchの開始診断は有限固定文字列とする。SDK shutdown/join、取消中の所有とFaulted経路は共通である。

`recorder/tests/managed.rs`の12件と、activation側の`tests/managed_recorder.rs`の実FULL1件がnative境界を受け入れる。32 originsの既存回帰は最大8memberの専用開始も確認する。runtime unit2件が開始前取消とlatch/純粋検証、integration6件がmockHub/実値保存・executor・shutdown・join取消/Busy・新domain・Drop/reader leaseを検証する。`tests/support/managed_recording.rs`は両runtime試験で使うnative計画fixtureだけを持ち、製品初期化へ流用しない。

## 正常pause後の計画適用（H5c2b）

`recording_host/plan_turn.rs`がprocess-local操作token、元RecordingRun照合、mapping/applyの一回turn、borrowed join、Drop時取消、結果と各種最新成功record、sticky recovery要求を所有する。`RecordingHost::writer_busy`でrecording／retention／planの実worker所有を共通に検査し、正常pauseと保持latchの検査を共有する。`types.rs`へManagingPlanと安全な入口error分類を追加した。詳細StoreErrorはcompletionに限定する。

`recording_plan/types.rs`のrequest.validateは既存canonical／pure validatorのwrapperで、runtimeへ型・文書予算規則を複製しない。新しいDB transaction、schema／依存は追加しない。`plan_turn/tests.rs`の12unitと`tests/recording_host/plan_turn.rs`の3integrationで、exact token、gate、元control、join取消、Drop/reader lease、latecancel／応答喪失／I/O注入、成功receipt保持、同HostのmockHub→SQLite→raw/minmaxを受け入れる。actual FULL／rollback拒否は既存native回帰で確認する。

## 単一supervisorの候補検査・明示停止・適用（H5c2c1）

`recording_host/supervisor.rs`が同storeのHost/reader factory、記録開始と安全停止の委譲、検査候補のrun/session束縛、pause/join確認、同一intentの一回実行・consume、回復時のstore返却を所有する。公開host_mut/任意callbackを設けない。`supervisor/preflight.rs`が専用readerの物理一枠、元QueryControl、borrowed join、exact token、終了後結果とreader障害を保持する。`supervisor/types.rs`は操作token、typed report、有限stateとstoreを失わないInitErrorを担当する。

`supervisor/tests.rs`と`supervisor/preflight/tests.rs`の15unitで、factory/2lease、古いtoken、同期拒否、元control、join取消、consumeの復活拒否、CAS再検査、reader障害とDrop lock、候補破棄・開始時の結果無効化を確認する。`tests/recording_host/supervisor.rs`の3integrationはmockHub録画継続、Replay/Conflictのno-stop、自然完了、pause/join/map/applyとcaller-confirmed再録画・raw/minmaxを受け入れる。nativeのread APIやDB schema、SDKfresh解決を追加したことにはしない。

## 同snapshotの復旧診断と明示再開（H5c2c2）

`store/recording_plan/resume.rs`が専用複合readとRecordingResumeStateを所有する。`read::state_from_heads`と`activation::latest_with_cache/load_with_cache`は同snapshot/Budgetで再利用する。`EvidenceCache`はfull applicationとfirst-use証拠を分け、cache hitでもledger/revision/snapshot条件を保つ。新APIだけ768行、既存API256行・VM・8MiB・期限は不変である。

`recorder_source/resolution.rs`のSdkRecorderPlan::from_generationはSDK行数と文字列総8MiBを先に検査し、最大8pinsの抽出と既存projectionを再利用する。大きなsnapshot全体をコピーせず、提供snapshotの値を記録しない。`recording_host/supervisor/resume.rs`は既存readerをloanするinspection worker、diagnosticとresume gateの分離、inspection/prepare/resume token、owned plan/options/bindingと受理時consumeを担当する。

native7新規（`recording_plan/resume/tests.rs`）・SDK4新規（`recorder_source/resolution/tests.rs`）・resume単体10新規・mockHub統合3新規を追加する。実SDK handleで取得したsnapshot→別ownerの新記録→raw/minmax、reopen/interrupted、新SDK世代変更停止、元control/lease/Drop/latch、32 origins disjointの複合768行境界と古いreceipt破損を検証する。readerのactual cleanup拒否とSQL FULLは既存native回帰を維持する。

## Project記録希望設定の保存（H5d1）

[Astra詳細設計](../design/runtime/historian-recording-project.md)に従い、`project.ts`と`scada-model/src/lib.rs`がProject0.37.0のoptional単一`recordingPlan`を受け入れる。Project schemaは同梱H5a resourceを参照し、両parserはH5a semantic validatorを呼ぶ。独立64KiB/4096node/depth32予算と文字列判定を複製せず、省略とnullを区別する。既存text本文だけの正規化は維持し、externalNameへ作用させない。

`recording_project_tests.rs`／`project-recording.test.ts`／`__fixtures__/project-recording-cases.ts`は独立H5a139とProject共通16ケースを扱う。`e2e/project-recording.spec.ts`はbrowserの共通受入・通常App保存再読込と不正replacement時不変を担当する。`project-package.test.ts`はwhole packageでのdesired保持を含み、部分clipboardの非同伴もTSで検証する。0.37へ揃えたJSONと画像同梱サンプルの原本整合を維持する。編集commandはH5d2で追加し、管理serviceはd3以降へ分ける。

## 記録希望設定のローカル編集（H5d2）

`recording-plan-edit.ts`はH5aの再利用、raw整数文字列の検査、固定fieldの全比較とmemberId順の意味比較、同IDのdesired増版、編集対象全文照合を担当する。`editor/recording-plan-handler.ts`と`commands.ts`がsave/removeをProject commandへ登録し、`project-handler.ts`から一回の既存editor transactionへ委譲する。Project revision／Undo／Redoの責務は既存editor/historyから移していない。

`designer/RecordingPlanDialog.svelte`はowned draftとdirty保護、最大8member、数値の明示入力と外部名の無操作保持を持つ。`designer/controllers/recording-trend-windows.svelte.ts`（R7e2、試験`recording-trend-windows.svelte.test.ts`）がrequestにProject object/世代/画面/modeを束縛し、各callbackの元requestを照合する（外れたrequestを捨てる`$effect`とProject採用時の`resetRecordingPlan`はAppから呼ぶ）。論理資格を閉じた後もfocus復帰用viewを一枠だけ保持し、Bantoのopen→closed遷移を通す。次のopenで新しいdraftを作り、Project置換でviewも破棄する。`designer-actions.ts`がFile menuと常設メニュー、AppのProject設定がsidebar入口を提供する。`recording-plan-edit.test.ts`の27件は増版/no-op/対象/Undo/数値・文字列を、`e2e/recording-plan-editor.spec.ts`は通常Appの編集寿命・両theme・原子保存と入力保護を検証する。

## 記録管理状態の共通契約（H5d3a）

設計は[管理状態の読取契約](../design/runtime/historian-recording-management.md)。共有schemaは`crates/scada-model/schema/recording-management.schema.json`で、H1 ID／H5a desired resourceをローカル登録する。Project schemaとは独立している。Rustの公開入口は`recording_management`で、private Value wrapperとpure validator、`semantic.rs`のDB内整合、`comparison.rs`のdesired比較・全文request一致に分ける。

TSの公開入口は`lib/recording-management-contract.ts`。`recording-management/types.ts`はreadonly DTO、`semantic.ts`はschema検査後のDB整合、`recording-plan-comparison.ts`は編集とも共用する固定field本文比較。`history/owned-json.ts`が有限JSONを所有し、root／nested request・contextとH5a desiredへ独立予算を使う。Host／SDKは別時点であり、DBとのsession一致やRunningから接続状態を導出しない。

`examples/recording-management-cases.json`は受理447・比較18・全文request9を共有する。Rust `recording_management/tests.rs`、TS `recording-management-contract.test.ts`と`__fixtures__/recording-management-cases.ts`で同じ期待値、H5a139のネスト、予算端点・所有権を確認する。TS比較はunknownを再検証し、Rust比較は検証済みwrapperのみ。このpure moduleから副作用を呼ばない。service／controller／通常App管理表示はd3bで追加し、native projectionは後続。

## 記録管理状態のworkspace（H5d3b）

`lib/recording-management/service.ts`はreadonly `RecordingManagementService`とProject対象照合、context／desiredのsnapshotとinspect関数の捕捉を所有する。`controller.ts`は一実行・最新一待機の物理枠、論理token／取消、絶対単調deadline、応答のowned検証と要求全文一致を担当する。`RecordingManagementWorkspace.svelte`はApp常設で、openOwner／Project object／generation／service identityによるeffect前のrender／action資格を守る。`RecordingPlanView.svelte`は希望／適用設定のreadonly表示、`labels.ts`は有限状態の表示文言である。`summary.ts`は最後の照会結果から「記録中／記録停止中／記録中断／記録要確認」の一行を導き（DBのactive sessionが基準、Hostが記録できないphaseなら要確認）、ダイアログ先頭とAppヘッダーのバッジが使う。照会の自動実行はせず、照会時刻を添える。記録の停止は重ねたModalで確認してから実行する。`expected.ts`は同じ照会結果から新しい変更の期待版（適用版・現在のmapping版・現在の保持適用版）を取り出し、Appが`onsummary`で受けて記録計画の操作へ渡す。操作側の`recording-operations/ExpectedRevisionFields.svelte`は対象（Project ID・revision・deployment・store・namespace）が同じときだけ欄を埋め、手で直した後は埋めない（`expected.test.ts`、`e2e/recording-operations-expected.spec.ts`）。

`App.svelte`はoptional `recordingManagementService`、明示openの新ownerとProject採用時のclose、背後shortcut保護を接続する。`designer-actions.ts`の表示menuが入口。`main.ts`には注入やmockを追加しない。応答でProject・Undo・writer ownerを変更しない。`controller.test.ts`が再入・期限・cleanup／物理枠を、`e2e/recording-management-workspace.spec.ts`が通常Appの両theme・寿命・保存不変を検証する。既存Historyとは別controllerで、別App間の物理制限は将来adapterのgate責務である。

## 記録計画の明示操作契約（H5d4a共通検証実装）

[Astra詳細契約](../design/runtime/historian-recording-operations.md)が登録済みmappingのapply workflowと、d3 read serviceから分離するoptional操作capabilityの基準である。現在あるnative実装は`recording_host/supervisor.rs`の`start_preflight`／`request_pause`／`join_pause`／`execute_candidate`と、`plan_turn.rs`のcancel／join／guard。opaque run／candidateはnative所有で、文字列IDから再構築しない。

`scada-historian/src/store/recording_plan/mod.rs`の`recording_plan_receipt`はstoreのread-only照会であり、同APIのbrowser serviceやlatch下のsupervisor経由reconciliationが既に完成しているとは扱わない。d4aのpure DTO検証は実装済み。d4bの外部owner／monitorと通常App注入操作UIは実装済み、d4cのnative投影・結果照会は未実装であり、新契約をProject保存やd3 inspectionへ組み込まない。

共有schemaは`crates/scada-model/schema/recording-operations.schema.json`。Rust公開入口は`recording_operations`、`semantic.rs`は検証後のreceipt・stage・回復整合、`equality.rs`はprivate wrapper同士の数値表記を無視する全文一致を担当する。TS公開入口は`lib/recording-operations-contract.ts`で、`recording-operations/types.ts`と`semantic.ts`に分ける。種類別のrootとnested envelopeの128KiB／4096node、resultの256KiB／8192node、H5a desiredの64KiBを維持する。

`examples/recording-operations-cases.json`の受理925・全文一致102と、H5aネスト695・d3 target447をRust `recording_operations/tests.rs`、TS `recording-operations-contract.test.ts`／`__fixtures__/recording-operations-cases.ts`で共有する。pure検証は過去receipt／latchの記憶やnative実行の証拠を持たない。通常Appの保存不変と既存d3管理表示もbrowserで確認する。ブラウザ境界（外部要求なし・App保存bytes不変・代表ケース）は`e2e/recording-browser-boundary.spec.ts`が1本で確認する。

## 記録計画の操作workspace（H5d4b）

`lib/recording-operations/service.ts`はd3と独立したoptional操作service、opaque handle／cached owner view、未dispatch同期拒否とProject対象bindingを定義する。`view.ts`はbounded JSONだけの所有検証、元request／receiptの一致、単調な結果統合を担当する。`monitor.ts`はApp寿命の一workflow（最大3stage）と一read、発行前の同期gate、期限表示、明示取消、旧ownerの保持と安全な明示discard／再接続を担当する。nativeの物理gate・run所有とregistryはproviderの責務であり、ここで実装しない。

`RecordingOperationsWorkspace.svelte`は即時render／action資格、期待版入力、三段階の独立button、元対象ラベルと手動reconcileを所有する。三段階は`OperationSteps.svelte`の番号付き手順（1 検査・2 停止とjoin・3 適用・4 再開は記録管理状態へ）で示し、次に押す1つだけを主ボタンにする。次の段の判定は`steps.ts`（`steps.test.ts`）で、同期版・非同期版が共用する。照会・切替と破棄・取消は手順の外に分け、破棄・取消は右寄せの危険色にする。`labels.ts`は有限error／phaseの表示文言である。`App.svelte`の別prop・常設workspaceと`designer-actions.ts`の表示menuだけに接続し、通常`main.ts`は未接続のまま。`__fixtures__/recording-operations-service.ts`はUIから独立して受理handleとcompletionを保持するtest-only provider。`monitor.test.ts`と`e2e/recording-operations-workspace.spec.ts`で再入、逆順通知、旧対象、安全な破棄、期限後結果、手動照会とremountを検証する。d4aのpure validator、d3 inspection、Project保存を拡張解釈しない。

## 元apply全文に対するnative receipt読取（H5d4c1）

`scada-historian/src/store/recording_plan/receipt.rs`は`HistoryReader::recording_plan_receipt_for_request`と`RecordingPlanReceiptSnapshot`を公開する。元QueryControlの検証後に既存256行capと`query/management.rs`のsnapshot guardを使い、`read::heads`／`find`／`read::application`で同snapshotの保存証拠を検証してからcanonical要求全文を照合する。native member順の意味同値と、d4a元owned要求の表示順echoは別の責務である。writer API・latch・supervisorの所有を変更しない。

`receipt/tests.rs`と`receipt/tests/failures.rs`は過去receipt、現在CASとの分離、並行commit、実FULL／応答喪失、保存証拠の破損、予算・取消・panicと既存leaseを検証する。`query/management.rs`の既存authorizer／cleanup試験でreadonlyとpoisoned readerを確認し、`recording_plan/tests/validation.rs`の8member／32origins試験で同じ256行上限を確認する。共有native ownerとregistryはc2、owner内read統合はc3で提供し、browserへDB照会を直接公開しない。

## 記録操作の共有native owner（H5d4c2）

公開入口は`scada_runtime::recording_operations`、実体は`recording_host/supervisor/operations`。`mod.rs`が共有gateとcached state、四枠予約後の受付、同期discard／handoffを担当し、`types.rs`がopaque token・immutable完了watch・有限errorとevidenceを定義する。`registry.rs`は役割付きID4096件と未使用credit、`projection.rs`はU1/nullのchecked変換・全文echo・d4a結果検証・typed error対応、`driver.rs`は一stageだけのSupervisor loan・native start/join・返却後の結果確定とDrop guardを所有する。

`supervisor.rs`はinitとstart_preflightの純粋gateを`recording_operations_context`へ共有し、true方向だけの`latch_recording_operations_recovery`でowner-only blockをnativeへ伝える。Historianの`QueryControl::validate`を公開し、元予算の検査をruntimeへ複製しない。c3 read統合も実装済みで、JS clockとのbridgeは後続。

`operations/tests.rs`と`registry.rs`の単体30件、`tests/recording_host/operations.rs`の公開API／SDK loopback2件で所有・期限・競合・失敗と履歴保持を確認する。既存native候補／worker起動のprivate seamを試験で共有し、runtime dev-dependencyだけで既存pinのrusqliteを使う。Historianの実FULL／rollback試験とownerの型付きFULL注入は区別する。公開test-support featureやproduction fault APIを設けない。

## 同owner内の明示結果照会（H5d4c3）

公開入口はc2と同じ`scada_runtime::recording_operations`。`supervisor/receipt_read.rs`が既存readerの限定read gate・spawn_blockingとborrowed join・返却を担当する。`operations/reconciliation/mod.rs`は元apply Arc照合、read用4096 IDと受付、`types.rs`は有限completion／read phase、`driver.rs`はSupervisor loan・read実行・元completionを変えないDTO投影／最新結果統合を所有する。mutation用gateは緩和せず、private helper以外へ回復時の読取例外を広げない。

`reconciliation/tests/outcomes.rs`は実commit後の応答喪失／panicと同snapshotの元receipt、不在・破損・全文echo・投影失敗を扱う。`lifecycle.rs`は実blocking worker中の取消／期限／Drop・Runtime終了・poison、`gates.rs`は全caller・ID上限・opaque identity・既存leaseを扱う。`tests/recording_host/operations.rs`には実SDKで出力予算rollback→同owner notFound→非再開・履歴不変の公開API試験を追加した。通常AppのJS bridge、回復latch解除と製品transportは実装しない。

## 非同期admissionの共通JSON（H5d4c4a）

`scada-model/schema/recording-admission.schema.json`は独立v1の五rootと閉じたfield／errorを定める。`recording_admission.rs`はowned wrapper・ローカルschema登録・既知document相互照合、`recording_admission/semantic.rs`は全nested d4aの独立検証とstage／ref／全文echo、`capacity.rs`は受付前の最大返信九分岐を担当する。native `json_contract.rs`のadmission profileだけが外側の保守計数を使用し、既存compact予算は維持する。

TSの`recording-admission-contract.ts`と`recording-admission/{types,semantic,capacity}.ts`は同じ境界を持つ。`history/owned-json.ts`へadmission opt-inを追加し、既定のcompact／depth32を変えない。`json-equality.ts`は既存d4aと共有するowned JSON比較で、配列順を保持する。

`examples/recording-admission-cases.json`とtest-only `__fixtures__/recording-admission-cases.ts`をRust `recording_admission/tests.rs`、TS `recording-admission-contract.test.ts`で共有する。予算境界、最大reply、再帰closure回避、nested契約、所有・Unicode・外部取得なしと通常App保存不変を確認する。c4bのasync monitor／UIは下節、実lease／registry／IPC／製品hostは未実装で、pure JSON受理をnative実行の証拠にしない。ブラウザ境界の代表ケースも`e2e/recording-browser-boundary.spec.ts`が確認する。

## 非同期の記録操作monitor／UI（H5d4c4b）

[詳細設計](../design/runtime/historian-recording-async-monitor.md)に沿い、`recording-async/port.ts`は同realm test-only port、`state.ts`はclient／ViewLeaseと独立した受付・native・read・呼出状態を定める。`coordinator.ts`はAppより長寿命の外部管理root、一枠のlease→admit、元要求照合、既受理refの観測、sticky recoveryと証拠保持を担当する。closeは新送信を閉じるだけでnative取消ではない。

`ids.ts`は五role各4096のchecked counter、初回workflowのmutation4／callerOperation2予約、retryの追加予約とread独立枠を持つ。`local-validation.ts`はlease／cancel metadataと完全frameを安全にowned検証する。`history/owned-json.ts`のlocalMetadata（128KiB・4096node・depth32）とlocalFrame（1MiB・32768node・depth64）は保守計数を使い、c4a admission（depth48）と既定compact（depth32）は維持する。

`recording-async/monitor.ts`は一つの旧clientと現在選択を保持し、Project object／generation／openOwner／raw選択clientが変わったviewを退役させる。Workspaceからlive propsのqualificationを渡し、effect前のlease後着もcoordinatorの送信直前gateで拒否する。旧clientが正常終端になるまで自動切替せず、App disposeでもrootをcloseしない。選択clientの撤去後、閉じて安全に終端した旧clientだけは`releaseFinished`で手放し、未接続へ戻す（`monitor.test.ts`と`e2e/native-recording-operations.spec.ts`）。`AsyncRecordingOperationsWorkspace.svelte`は三段階操作・受付照会・元apply結果照会・切断／不明の閉集合表示を担当する。

`recording-operations/RecordingOperationsEntry.svelte`は最初の有効な単独注入でsync／async modeを固定し、二重注入と異mode交換を拒否する。両Workspaceは常設し、旧monitorをunmountしない。既存同期`RecordingOperationsWorkspace.svelte`のblocked guardは新送信だけを制限する。`App.svelte`の `recordingAsyncOperations` は任意注入で、通常entryは未注入のまま。

`__fixtures__/recording-async-port.ts`は制御Promiseとmock native lease期限を持つtest-only provider。`recording-async/{coordinator,monitor}.test.ts`は正常unknown復帰／fault停止、通知再入、frameと元Promiseの順序、close／再読込／service交換／unmount、実4096上限・後続予約・read独立性を検証する。`e2e/recording-async-workspace.spec.ts`は両theme、三段階操作・照会・寿命・mode固定・安全なerror表示・Project保存不変を通常Appで確認し、`recording-operations-workspace.spec.ts`で同期回帰を維持する。実native／wire／認証・製品transportは後続。

## 記録操作wireの純粋契約（H5d4c4c-prep1）

`scada-model/schema/recording-wire.schema.json`は独立wire v1の14rootとscope／OwnerSnapshotを定め、c4a／d4aのlocal resourceを参照する。`recording_wire.rs`はローカルschema登録・有限のnested検証・owned wrapper・既知文書照合、`recording_wire/semantic.rs`は新旧scopeの区別、全文echo、branchとsnapshotの独立検査を担当する。`capacity.rs`は未知snapshot／結果の保守上界と固定envelopeから最大replyと元call照会包絡を計算し、公開validatorを呼ばない。

TSの`recording-wire-contract.ts`と`recording-wire/{types,budget,semantic,capacity}.ts`も同じ責務を持つ。`history/owned-json.ts`とRust `json_contract.rs`はopt-inの保守会計・node／depth計数を提供し、既存compact／admission／local profileの既定上限は変えない。raw bytes受信・registryの空き容量と認可はこの純粋境界に含まない。

`examples/recording-wire-cases.json`とtest-only `__fixtures__/recording-wire-cases.ts`をRust `recording_wire/tests.rs`、TS `recording-wire-contract.test.ts`で共有する。14root、最長ID、独立nested契約、自己照会排除、容量のexact／1不足byte・node・depth、会計上限、所有と通常App保存不変を検証する。実lease発行、registry adapter、native配送・認証・製品hostは後続で、c4b local portへ透過的に接続しない。ブラウザ境界の代表ケースも`e2e/recording-browser-boundary.spec.ts`が確認する。

## 記録操作registryの純粋状態モデル（H5d4c4c-prep2a）

`scada_runtime::recording_registry_model`は仮想時計・単一scopeとprincipal binding・役割別有限資源を保持する決定的モデル。`types.rs`はcheckedなsession／limitsと非Deserializeのinstance-bound SimulationTicket、`lease.rs`は一admission一lease・仮想期限・exact replay、`admission.rs`は原子登録とproof／元terminalの独立保持を担当する。`inspection.rs`は現在知識のsnapshotと元call照会のID bindingを保持し、未登録の元callを実行しない。実clock・native owner／SDK・DB・executor・transportを参照しない。

保守bytesは`scada-model::recording_wire::conservative_recording_json_bound`が既存JsonBudgetから計数する。最大profileより大きいcaller limitを拒否し、schema-validやnative実行資格の判定には使わない。raw session scopeも複製前に同walkerで打ち切る。admissionのrequest＋二返信・completionの要求由来予約とread別枠はモデル終了まで維持する。

`recording_registry_model/tests.rs`は`examples/recording-registry-model-cases.json`の55シナリオを実行して期待DTOへ照合する。`tests/boundaries.rs`はraw scope・instance ticket・ID／lease4上限と原子性を検証する。TSのtest-only `__fixtures__/recording-registry-model-cases.ts`、`recording-registry-model-contract.test.ts`は同じtranscriptの既存validator適合・所有を確認し、第二のregistryは実装しない。Accepted後の新mutation停止、後続prep2bとP3bのgateを維持する。

## 記録registryモデルの結果観測（H5d4c4c-prep2b1）

`recording_registry_model/handle.rs`はAccepted refとmodel instance／元admission sequenceの束縛、readの元apply全文照合、予約済み容量内の不変completionを担当する。`observation.rs`はread-only requestのID binding、未知refの不変unavailable、operation/read独立ID・pending slotと明示terminal回収を担当する。結果は既存wire DTOへ投影するだけで元call終端・受付知識・業務phaseを変えない。`types.rs`のSimulatedHandleTicketは非Deserializeで、JSON refから発行しない。

`admission.rs`は要求由来のknowledge／元terminal／completion保持予約を受付前に確保し、Accepted保存とhandle登録を原子的に行う。rootのModelStatsはhandle数・観測数・未回収slot・模擬native recoveryのsticky ORを表示する。実時計／native owner／DB／SDK／transportは引き続き参照しない。

`examples/recording-observation-model-cases.json`の48シナリオ480ステップを既存Rust scenario driverへ追加し、`tests/observation_boundaries.rs`でinstance固有ticket・ref競合・上限・二重回収の境界を確認する。test-only `__fixtures__/recording-observation-model-cases.ts`、`recording-observation-model-contract.test.ts`は期待DTOの既存validator受入を確認する。既存prep2a fixtureの容量期待値は追加予約へ合わせる。schemaや第二のTS registryは追加しない。

## 記録registryモデルの取消（H5d4c4c-prep2b2）

`recording_registry_model/cancel.rs`は受理前のscope／ID／slot／最大reply予約、登録時target binding、handleごとの模擬通知一回性、不変decisionと元call終端を担当する。`types.rs`のModelCancelTicketはinstance＋sequence＋cancelIdに束縛する非Deserializeの型であり、native tokenではない。`inspection.rs`はCancel originalを未登録notFound／未終端pending／保存済みreplyへ照合し、notifyやfinishを呼ばない。

rootはCancelRecordと4096 ID・未終端1枠、`handle.rs`はcancel_notifiedのfalse→trueだけを追加する。通知・ackは既存operation/read completion・admission・観測slot・recoveryを変更しない。JSONの論理completionから返すalreadyCompletedを実native task静止の証拠にしない。

`examples/recording-cancel-model-cases.json`の41シナリオ415ステップをRustの共通driverで実行し、`tests/cancel_boundaries.rs`でticket所有・改変・counter overflow・受付拒否原子性・他軸不変を検証する。test-only `__fixtures__/recording-cancel-model-cases.ts`、`recording-cancel-model-contract.test.ts`は既存JSON契約だけを確認する。prep2aのoriginal fixtureはprep2b3で未登録AttachのnotFoundへ更新し、取消の第二のTSモデルを作らない。

## 記録registryモデルのsnapshotと購読（H5d4c4c-prep2b3）

`recording_registry_model/projection.rs`は三つの独立head、不変snapshot descriptor、受付前の将来投影上界とrevision credit、core変更前のcandidate検証、最新一件slotへの公開を担当する。admission／handle側はproof・completionを保存する前に同じ投影を検証し、失敗時にcoreやslotを変更しない。元call terminalや取消・観測だけではrevisionを進めない。

`subscription.rs`は原子的attach、request全文へ束縛した不変attach／control返信、明示detachとlive slotだけの一回返却、state／controlの独立takeを担当する。rootは単一ownerのinitial descriptor 1KiB、typesは縮小専用limitsとstatsを追加する。`inspection.rs`は保存済みAttach／Controlを再構築し、未知originalを実行しない。

`examples/recording-subscription-model-cases.json`の48シナリオ293ステップをRust共通driverで実行し、`tests/subscription_boundaries.rs`で三次元投影容量・revision／ID境界・不変返信・返却一回性と既存schema分岐の上界を検証する。TSのtest-only `__fixtures__/recording-subscription-model-cases.ts`、`recording-subscription-model-contract.test.ts`は141期待DTOの独立validator適合・所有・既知document対応だけを確認する。第二のregistry／受信state machineは作らない。既存三fixtureのread予約期待へ初期descriptor 1KiBを加算した。

## 記録registryの単一workflow（H5d4c4c-prep2b4a）

`recording_registry_model/reservation.rs`は既知requestから独立reply二個とcompletionのlifetime上界を算出し、保存前の実測も検査する。Standalone／Workflowで共有し、既存rootやlegacy compact予算を変更しない。`admission.rs`は独立reconciliation IDと256bytesをread admissionの予約へ原子的に含める。

`workflow/mod.rs`はprivate instance ticket、元changeへの束縛、lease／beginの明示入口とnative identity登録planを担当する。`workflow/escrow.rs`は4stageの将来request／lease上界、projection high-water、11revision＋close1の予約・移管と未発行stageだけの返却を担当する。`workflow/state.rs`は元call／knowledge／immutable completionに基づくphaseとread gateを判定し、sourceを実行しない。通常mutation入口からWorkflow modeの予約を迂回できない。

`examples/recording-workflow-model-cases.json`の47シナリオ597ステップと`tests/workflow_boundaries.rs`の10境界試験をRustの共通driverで実行する。test-only `recording-model-budget.ts`は独立した要求由来の会計oracle、`__fixtures__/recording-workflow-model-cases.ts`、`recording-workflow-model-contract.test.ts`は92期待DTO・全入力の既存validator受入を確認する。既存四fixtureの会計を同期した。TS registry／workflow実行機構やnative接続は追加しない。

## 記録registryの次workflow受入（H5d4c4c-prep2b4b）

[次workflow受入](../design/runtime/historian-recording-registry-workflow-renewal.md)の`workflow/renewal.rs`は初回／専用次予約API、creationとpredecessorの再送束縛、履歴台帳の累積予約と各1024bytes管理費用、全静止gate、current accepted apply限定の新read検査を担当する。`workflow/mod.rs`はrecordsとcurrentを分離し、旧ticketによる新操作を防ぎ、proofを元recordへ保存する。caller／native IDのcollisionは全履歴attemptへ検査する。`state.rs`／`escrow.rs`は累積used／reservedと正常終了時の未発行枠だけの返却を維持する。`handle.rs`は正常paused保存時のsticky ever_clean_joinedを更新する。

`examples/recording-workflow-renewal-cases.json`の50シナリオ947ステップと`tests/renewal_boundaries.rs`の10境界試験を共通Rust driverで実行する。test-only `__fixtures__/recording-workflow-renewal-cases.ts`、`recording-workflow-renewal-contract.test.ts`は154期待DTO・全入力の契約、累積保持会計を検査する。既存47workflow fixtureへ初回管理費用だけを加算した。複数scopeの全量予約は次節のdomainへ追加済み。受信frame順序／矛盾の検査は後述prep2cの純粋TS receiverへ分離し、実接続は後続である。

## 記録registryの複数scope資源（H5d4c4c-prep2b5a）

[複数scope資源のAstra設計](../design/runtime/historian-recording-registry-global-budget.md)に沿い、`recording_registry_model/domain/mod.rs`は有限登録・resource／ownerRefの寿命中一意束縛・容量と購読枠の全量予約・opaque ticket・共通仮想時計・seal・予約統計を担当する。`domain/facade.rs`は25の既存typed APIを転送する。独立advance／DerefMut／modelの持ち出しを提供せず、既存scopeの各gate・結果保持を再利用する。

`domain/tests.rs`の14境界試験とcompile-fail2件は予約と実使用の区別、32scope／購読と16MiBの上限、回復read・将来completion、再送・帰属・clock・Dropを検証する。`tests.rs`の共通driverは既存289シナリオを単独／domain両経路で実行し、全domainケース後の登録再送も照合する。TS／browserの既存wire契約試験を再利用し、新しいwire／schemaや第二のTS registryを追加しない。実adapter／hostの共有native gateと物理資源の保証、受信frame検査は別工程である。

## 記録wireの受信frame（H5d4c4c-prep2c）

[Astraの採用設計](../design/runtime/historian-recording-wire-receiver.md)に沿うpure TS receiver。公開入口`recording-wire-receiver.ts`はfactory・全mutationの再入guard・直前commit済みpoll状態を提供する。`recording-wire-receiver/types.ts`はopaque AttachGeneration/ControlCallとreadonly結果、`core.ts`は固定Scope・有限台帳・資格/予約・公開view、`calls.ts`はexact登録と元reply保存/表示昇格の二段階、`frames.ts`はparse前の世代資格・state/control別slot、`snapshots.ts`は全文履歴と昇順の原子的promotionを担当する。既存`recording-wire-contract.ts`と`json-equality.ts`の検証・同値判定を再利用する。

`examples/recording-wire-receiver-cases.json`の59シナリオはtest-only `__fixtures__/recording-wire-receiver-cases.ts`を通じて実receiverへ入力する。これはtest command DSLで、第二のserver registryではない。`recording-wire-receiver.test.ts`は共有シナリオに加え、独立予算oracle・全mutationへのProxy再入・ownership・terminal保持・容量exact/1不足を検査する。ブラウザ境界の代表ケースも`e2e/recording-browser-boundary.spec.ts`が確認する。

callback／Promise終端／I/Oやnative registryの複製は含めない。`recording-async/port.ts`とcoordinatorは同realm test-only契約のままで、wireのownerEpoch／closed／ControlFrameを捨てた透過接続を作らない。snapshot64件/8MiBとcall8MiBは返却しない有限保持で、長時間運用を保証しない。通常Appへの投影契約と実host・P3bは別工程である。

## 記録wireのclient境界（H5d4c4c-prep2d1）

[Astraのclient境界設計](../design/runtime/historian-recording-wire-client-boundary.md)に沿い、`recording-wire-receiver.ts`へ`currentDisplay()`／`attachTerminal()`／`controlTerminal()`を追加した。`recording-wire-receiver/readout.ts`はcommit済みstateからの純粋表示と、元recordの不変参照を共有する小wrapperを担当する。`types.ts`は独立したRecordingWireDisplay／StoredTerminalを公開する。読取は既存guardを共有しつつ再publishせず、更新中はbusy、表示だけは直前のcommit済みcacheを返す。新ledger／copy／quota返却は追加しない。

`examples/recording-wire-readout-cases.json`の19追加シナリオは既存test-only receiver driverで実行する。同driverは既存59シナリオ全stepでも元配送のACK全文・pending／terminal・read後のcache identity／旧poll不変を照合する。`recording-wire-readout.test.ts`と既存receiver testの拡張はforeign／wrong-kind token、参照共有、全入力mutationのProxy再入、getter反復と容量停止後の回収を確認する。

`recording-async/coordinator.ts`／`state.ts`／`port.ts`は変更しない。表示をLocalOwnerFrameへcastせず、Promise完了・native操作資格を生成しない。元call配送台帳の具体型と上限、local-v2、通常App注入は次の詳細設計・実装へ分ける。

## 記録wireの元call配送台帳（H5d4c4c-prep2d2a）

[Astraの採用設計](../design/runtime/historian-recording-wire-delivery-ledger.md)に沿うpure TS実装。公開入口`recording-wire-delivery-ledger.ts`はfactory・全mutation/getterのguard・dirty時だけのpoll commitを担当する。`recording-wire-delivery-ledger/types.ts`はopaque元call/query/attempt tokenとreadonly状態、`core.ts`は固定Scope・有限台帳・未回収枠・pool/credit・options、`validation.ts`は既存parser・kind別scope/ID/roleとQ/R/I、`original.ts`は原子的登録と不変元reply、`inspection.ts`はquery/attempt・初回credit移管・repeat・正規化返信の二段階保存を担当する。

`examples/recording-wire-delivery-ledger-cases.json`の61シナリオをtest-only `__fixtures__/recording-wire-delivery-ledger-cases.ts`経由で実台帳へ流す。driverは正常DTOを既存wire/c4a validatorへ照合し、元返信・attempt全文と旧poll結果を確認する。`recording-wire-delivery-ledger.test.ts`は共通シナリオと独立Q/R/I oracle・exact/1不足・credit/未回収枠・ownershipを確認する。`recording-wire-delivery-boundaries.test.ts`は全parse入口のprototype/descriptor再入とR/I故障注入を確認する。独立oracleは既存receiver fixtureの保守計数を再利用し、production walkerを参照しない。ブラウザ境界の代表ケースも`e2e/recording-browser-boundary.spec.ts`が確認する。

元replyは元record、query/attemptは専用recordへ保持する。inspection包絡全体は永続複製せず、query request・closed outcome・元reply参照へ正規化する。mutation6MiB/read2MiB内で元begin時に初回probeも先取りし、履歴/creditを返却しない有限モデル。getterは新たな内部cacheを増やさない。既存receiverのAttach/Controlと本文を二重所有せず、Observationは次節へ分離する。通常App／coordinator／port／Promise adapter／実transport／nativeは未接続である。

## 記録wireのObservation配送台帳（H5d4c4c-prep2d2b）

`recording-wire-delivery-ledger/observation.ts`が既存台帳内にAccepted由来のtarget、論理query、正常返信ごとのattemptを保存する。公開入口と`types.ts`はopaque tokenとgetterを追加し、`core.ts`は独立4MiB pool・各4096 ID・未回収attempt最大1を管理する。元Admission返信やCallInspectionの保存内容は変更せず、target結果とquery terminalを別に保持する。返信喪失・malformed時は未回収枠を消さず、retire／dispose／sticky停止後も登録済みattemptの正常後着返信を保存する。pendingで終わった2回目以降のattemptは件数と管理bytesを返す（C6）。

`examples/recording-wire-observation-ledger-cases.json`のoperation／reconciliation／unavailable共通シナリオを`__fixtures__/recording-wire-observation-ledger-cases.ts`でNodeへ流す。`recording-wire-observation-ledger.test.ts`はさらにAdmissionInspection、pending→terminal、同一ID、参照衝突、容量、二段階保存、再入を検証する。local-v2、Promise adapter、実transport、native ownerはこのpure台帳の外に残る。

## 記録wireのlocal-v2配送（C4）

[採用設計](../design/runtime/historian-recording-wire-local-v2.md)に沿い、`recording-wire-local-v2.ts`が実factory由来のledger／receiverのopaque tokenを六経路の同realm Promiseへ結ぶ。`recording-wire-delivery-ledger.ts`と`recording-wire-receiver.ts`のprivate WeakSetがsource instanceを検査する。明示`pump()`は元getterに保存済みの正常返信だけを一度配送する。`recording-async`、通常App、native owner、transportへの接続は後続工程である。

`examples/recording-wire-local-v2-cases.json`と`__fixtures__/recording-wire-local-v2-cases.ts`はNodeで配送経路を実moduleで実行する。`recording-wire-local-v2.test.ts`はforeign source／token、未配送、Observationのattemptとquery、後着、有限容量を確認する。ブラウザ境界の代表ケースも`e2e/recording-browser-boundary.spec.ts`が確認する。

## 記録wire coordinator-v2（削除済み）

test-onlyのcoordinator-v2（`recording-wire-coordinator-v2.ts`、test、fixture、`examples/recording-wire-coordinator-v2-cases.json`）は、[製品owner設計](../design/runtime/historian-recording-product-owner.md) §11に従い2026-11-22に削除した（履歴はgitに残る）。

## native registryへのowner引渡し（C4、seed）

[採用設計](../design/runtime/historian-recording-native-registry-adapter.md)の最初の安全gate。`scada-runtime/src/recording_registry.rs`は非Cloneの`RecordingRegistryOwnerSeed`へ実`RecordingOperationsOwner`を消費し、失敗時は理由と元ownerを返す。`recording_host/supervisor/operations/mod.rs`は公開clientの発行履歴と未使用Coreを照合し、`registry.rs`と`reconciliation/mod.rs`は各台帳のpristine判定を持つ。seedからのhandoffは既存の静止・回復gateへ委譲する。Rust `operations/tests.rs`は未使用成功、drop済みclient拒否、ロック競合後再試行、handoff済み拒否を確認する。seedはscope、認可、lease、admission、native結果配送をまだ持たない。

## 記録registryの純粋予算kernel（C4）

`scada-runtime/src/recording_registry/kernel/budget.rs`は検証済みAdmission一件のrequest／受付証拠reply／不変元reply／completionの生存期間上界をbytes・nodes・depthで計算する。`recording_registry_model.rs`は計測不正と容量不足を既存`ModelError`へ写し、`admission.rs`、`workflow/escrow.rs`、`projection.rs`が同じkernelを使う。simulationの時計・principal・判定・completionはkernelへ入れず、native受付資格も生成しない。既存`recording_registry_model`の境界・共有scenarioとRust全体試験で意味を保つ。

## 記録registryの実時計lease（C4、native root）

`scada-runtime/src/recording_registry/lease.rs`の非Clone `RecordingRegistryRoot`は排他的seed、固定scope、実`Instant`の期限、role別の有限lease台帳を保持する。factoryはnative ownerのcontext全文を照合し、失敗時にseedを返す。`recording_host/supervisor/operations/mod.rs`のcrate内context読取はこの照合専用。sessionはroot identity・scope・principal・roleを束縛するopaque capabilityで、issuerはRust unit testだけに置く。lease再取得は元replyと期限を保持し、別principal／scope／epoch／roleや同ID別本文を拒否する。handoff成功は新規lease受付を閉じる。`operations/tests.rs`で実ownerを使い、失敗時返却、再取得、期限後の同時枠、role、異rootを確認する。native admissionと製品session発行は後続。

## 記録registryの初回workflow予約（C4）

`recording_registry/kernel/workflow.rs`は四段階の最大ID・最大lease時間を使い、Admissionの生存期間保存bytesとlease往復bytes、snapshotのbytes／nodes／depth上界を純粋計算する。`recording_registry_model/workflow/escrow.rs`も同じstage templateを使う。`recording_registry/workflow.rs`は実ownerの既存Supervisor資格を確認し、同一principal・changeの初回ticketを一件だけ登録して保持bytesを先取りする。再取得は再課金せず、以前の汎用mutation leaseがあれば期限後も予約しない。予約後は汎用mutation leaseの新規発行を止める。`operations/tests.rs`はsimulationの予約増分とnative rootの確保量を比較し、容量exact／1不足・別caller・handoffを検証する。この段階ではstage別creditとrevisionの実使用、lease消費、元Admission、native呼出しは未接続。

## 記録registryのpreflight原本登録（C4）

`recording_registry/workflow.rs`の`issue_preflight_lease`は初回の予約済みlease保持量を移管し、期限切れretryだけ別のID・保存量・revision枠を追加予約する。`register_preflight`はroot／principal／workflow ticket、元change全文、lease refと期限、Admissionの生存期間上界を確認し、commit直前の実`Instant`で期限を判定する。成功時だけlease消費と元request・登録sequenceを同じ更新で確定する。登録済み同一要求の再取得は時計もnativeも使わず`Existing`を返す。read履歴はmutation件数に算入しない。`dispatch_preflight`は登録済み原本とleaseの絶対期限から実ownerを一度だけ呼び、実handleを保持して元replyを固定する。`preflight_reply`は同じ元返信、`preflight_completion`は保存済みhandleの完了を読む。`operations/mod.rs`のcrate内clientは排他的seedの所有下でのみ使い、外部へ公開しない。`lease.rs`は不確定dispatch時のhandoffを拒否する。`operations/tests.rs`は期限境界、retryのexact／1不足、role分離、別caller／別root、受理と同期拒否・同一reply再取得・完了を実ownerで確認する。後続native stageと製品session issuerは後続。

## 記録registryの実preflight受付照会（C4）

`recording_registry/inspection.rs`はread roleの同一root・principal・workflowと元Admission全文を照合し、保存済み実handleから現在の受付証拠を投影する。同じinspection IDの初回replyは固定し、新しいIDだけが後着証拠を読む。元dispatcher replyの`unknown`は書き換えない。Accepted証拠はread容量の確定後に登録recordへ保存し、後の投影障害でも後退させない。照会request＋replyを2MiB read枠へ原子課金し、最大4,096件に制限する。`workflow.rs`のAccepted投影helperはnative初回返信と受付照会で共有する。`operations/tests.rs`は未登録NotFound、登録後Unknown、実handle Accepted、panic後の証拠分離、容量exact／1不足、replayと権限を確認する。pause/join leaseの資格確認は次の区切り、製品session issuerは後続。

## 記録registryの初回pause/join lease（C4）

`recording_registry/pause.rs`は元preflightのAccepted証拠、保存済み実handleのCandidate完了、confirmed quiescence、回復不要、元request全文を照合してから、予約済みpause/join leaseを一件発行する。callerのoperation IDをworkflowへ固定し、preflightと同じleaseRequestId／admissionIdを拒否する。同一pause要求の再取得は元replyと期限を保つ。`operations/tests.rs`は実Candidate・受付照会で回収したAccepted・未完了・容量境界・ID再利用・別principalを確認する。native pause実行と元pause Admission登録は次の区切りで扱う。

## 記録registryの実pause/join配送（C4）

`recording_registry/pause.rs`はpause専用ticketを発行して元Admission全文と実期限を検査し、lease消費と登録を同時に確定する。登録済みticketから保存済み実change handleへ一回だけnative pause/joinを配送し、元受付replyとjoin completionを別に保持する。元`unknown`や`Calling`ではhandoffを止める。`recording_host/worker.rs`の試験専用shutdown gateは停止要求後のcleanup待機を作り、`operations/tests.rs`がRunning recorderの期限超過中もjoinを打ち切らないことをmock Hub・一時SQLiteで確認する。discardと製品session issuerは後続。

## 記録registryの初回apply lease（C4）

`recording_registry/apply.rs`は同一root・principal・scopeとpause専用ticketを照合し、保存済みpreflight Accepted、元pause Accepted、実pause handleの`paused / confirmed / recoveryRequired=false`完了、ownerのPaused状態から初回apply leaseを発行する。preflight／pauseとoperation ID、leaseRequestId／admissionIdの再使用を拒否し、既予約apply枠を移管する。同一全文の再取得は期限後も元replyを返す。`operations/tests.rs`はRunning cleanup待機中の拒否、正常join後の発行、preflight元unknownの独立Accepted回収、pause元unknownの停止、容量と別root／scope／principalを確認する。

## 記録registryの実apply Admission（C4）

`recording_registry/apply.rs`はapply専用ticketに元Admission全文・lease・実change handleを束縛し、登録とlease消費を一度に確定する。登録ticketから実native applyへ一回だけ配送し、元受付replyと実apply handleの完了を別に読む。元`unknown`と配送中はhandoffを止める。`operations/tests.rs`は一時SQLiteの適用revisionと試験専用native apply呼出回数を別々に確認し、commit後の応答喪失・投影失敗・SQLite FULL・期限切れを検証する。製品session issuerは後続。

## 記録registryの初回reconcile（C4）

`recording_registry/reconciliation.rs`はread roleの同一root・principal・workflow・元apply ticketを照合する。保存済み実apply handleと完了の全文一致、回復対象の結果、独立read lease・ID／2MiB容量を登録前に検査し、lease消費と元Admissionを一度に確定する。絶対期限でnative `reconcile`を高々一回呼び、実read handleを先に保存して元replyを固定する。`reconciliation_delivery`はそのhandleからのみ結果／readUncertainを読み、元applyのreply・completion・recoveryを変更しない。retryは新しいread leaseとadmissionIdごとに登録し、全先行readが確定返信（acceptedなら実handle完了）に達するまで`Busy`とする。同admissionId同本文は既存ticket、別本文はProtocolViolation。readはroot内の配列に順に保持し、Observation／cancelはreadRefで引く。`lease.rs`のhandoffはいずれかの不確定readを拒否する。`operations/tests.rs`は実SQLiteのcommit後応答喪失／FULLをreceiptFound／notFoundへ分け、元applyの投影失敗、期限と容量1byte不足、二重配送を検証する。`operations/tests/registry_read_retry.rs`は進行中readへのretry拒否とlease未消費、新readRefでの再読、使用済みIDの`consumed`、`readUncertain`後の停止を検証する。製品session issuerは後続。

## 記録registryのObservation（C4）

`recording_registry/observation.rs`の`observe_result`はread roleの同一root・principal・scopeを照合し、kindとrefで保存済み実handle（preflight／pause／apply／初回reconcile）を引いて元request全文を比較する。各段階の`completion()`／`delivery()`は`workflow.rs`／`pause.rs`／`apply.rs`／`reconciliation.rs`の登録recordに置き、ticket付きの既存読取とObservationが同じ照合を使う。照会はwatchの現在値を読むだけで、native task・待機・再配送を追加しない。未知refと実handleのない同期拒否はIDごとに不変の`unavailable`、新IDはrequest bytesだけをread枠へ課金し、各kind4096件・pending2枠とする。Rust `operations/tests/registry_observation.rs`で、一時SQLiteとmock Hubを使うpreflight→pause/join→apply→Observationの完走、pending→terminal、早期unknown ref、role・principal・epoch・同ID別本文の拒否、同期拒否・handle保存前panic・投影panic後のunknown・SQLite FULL後のfailedとreconcile delivery、受理後に期限を越えてowner処理へ入らなかったapply／pause/joinのfailed・`notDispatched`（元Accepted不変、native apply呼出し一回、SQLite不変、Blocked、handoffでのrecovery証拠引継ぎ）を確認する。

## 記録registryの元cancel call（C4）

`recording_registry/cancel.rs`の`request_cancel`は、operation対象をmutation role、reconciliation対象をread roleの同一root・principal・scopeで受ける。cancelIdは登録時にkindとrefで保存済み実handle（preflight／pause／apply／初回reconcile）へ一度だけ束縛し、未知refは不変の`rejected`とする。副作用なしの判定（pause/joinは`notSupported`、完了済みは`alreadyCompleted`、通知済みは`requested`）の後、残りだけ実handleの`request_cancel`を一回呼ぶ。通知済みhandleはrootの`cancel_notified`集合で全IDを通じて一回に限る。request＋reply上界をread枠へ一回課金し、4096件まで保持する。同ID同本文はclose後も元replyを返す。Rust `operations/tests/registry_cancel.rs`で、gate中applyへのcancelと重複・別ID・late結果後の`alreadyCompleted`、Observation pendingの明示再照会、pause/joinの`notSupported`と停止継続、完了済みpreflight、namespace分離、role・principal・epoch・容量exact／1不足、handoff後のreplayとClosed、read cancelが元applyのfailedとrecoveryを変えないことを確認する。

## 記録registryの初回discard（C4）

`recording_registry/discard.rs`は保存済みpreflight Accepted、対応する実handleのCandidate完了とownerのCandidate／Paused状態を照合し、discard専用leaseとAdmissionを原子登録する。pause／applyの有効な意図と配送中・不確定な結果は競合として止める。登録ticketから実native discardへ一回だけ配送し、元返信を固定する。`completedDiscard`時だけ未発行のpause／apply枠を一度返却し、元preflightのunknownが独立Acceptedへ回収済みならhandoffを許す。discard自身のunknownはhandoffを止める。`operations/tests.rs`はRunning recorder、Paused、apply拒否、期限切れ、応答喪失、呼出回数、SQLite不変、予約返却を確認する。

## 記録registryの容量poolと境界試験（C4）

`recording_registry/lease.rs`の`CountLimits`はrootの件数上限（AdmissionInspection・CallInspection・cancel・kind別Observation・pending Observation・live購読・attach・control）をまとめ、本番値は`CountLimits::DEFAULT`に固定する。試験専用の`test_set_count_limit`は上限を下げるだけで、bytes枠より先に件数枠の境界へ届かせる。`operations/tests/registry_capacity.rs`は全poolのexact／1不足を一つの表で確認し、`CountPool`の追加は網羅matchで表への追加を強制する。最大長IDの一workflowで元返信が予約上界内に保存されること、同ID別leaseと配送待機中の期限も同じファイルで確認する。

## 警報の状態機械（段階3-A）

3-C2c の入口は `crates/scada-host/src/alarm_project.rs`（保存済み Project の検証・条件展開）、`alarm_service.rs`（端末全体の監視対象、適用・切替・起動時復元）、`alarm_runtime.rs`（同一 session での定義更新）、`alarm_db.rs`（適用 transaction 内の未確認回の再照合と切替終端）。Tauri の `apps/banto-scada/src-tauri/src/alarm.rs` が認証済み Hub client と IPC・event を接続し、`main.rs` の `alarm_operation` が Hub 接続と警報適用の順を画面読取の lock と別に守る。`project.rs` の `project_save.apply` は書込みと適用を別に返す。webview は `src/lib/alarm-mirror.ts` で世代番号と連番を照合し、`src/native/project-file.ts` がファイルを `fileId` だけで指す。ループバック Hub・一時 DB の統合試験、`alarm-mirror.test.ts`、Project 保存 controller 試験が回帰入口。Tauri 実機・実 Hub は未確認。

`src/lib/alarm-refresh-queue.ts` は通知が重なる間も進行中の snapshot を受け取り、追加の要求を最後に1回へまとめる。`App.svelte` が `alarm-mirror.ts` の世代番号・連番判定を通して表示に反映する。`alarm-refresh-queue.test.ts` が連続通知を検証する。Engine の端末領域や認証フェーズが利用できない保存では `project_save.apply` を `skippedUnavailable` として返し、保存 controller は案内を同じ理由につき1回に抑える。

明示的な別 Project への切替は `alarm_service.rs` の `ApplyMode::Explicit` が監視中 Project id の再確認を求め、`project-files.svelte.ts` が未確認回の終了確認と別に扱う。適用の失敗の理由コード（`alarm.rs`の`reason`・`apply_failure_reason`など）は`project-file-service.ts`の`alarmApplyReasonText`が原因の文とコードにして通知へ出す（回帰入口は`project-files.svelte.test.ts`）。ACK の権限は `desktop_auth.rs` の `authorize_alarm_ack`（現段階は Admin）で保存権限から独立して検査する。

`crates/scada-alarm`は入出力を持たない警報の状態機械で、[段階3の警報設計](../design/runtime/alarm-stage3-design.md)§4を実装する。`spec.rs`の`ConditionSpec`がconditionの評価に関わる定義（しきい値の1つの限界かbit、on／off delay、`ackMode`）と単体の検査、状態の引継ぎに使う`evaluation_key`を持つ。名前・message・severityはhostが持つ。`state.rs`の`ConditionState`が§4.1の値（`reportedUnavailable`は始まりを書いて終わりをまだ書いていない理由）と表示の状態、「最後の状態」の行`LastState`を持つ。`engine.rs`の`Engine::step`が6種の入力（値・タイマー満了・ACK・Engine単位の評価不能・定義の終了・復元）から次の状態とイベントを`Transition`で返し、`self`は変えない。hostはDBに書けたら`commit`で確定する。時刻（単調時計と壁時計）・occurrenceのid（`OccurrenceIds`）・sessionの世代番号はhostが渡し、Engineの変更の連番だけを状態に持つ。

`examples/alarm-cases.json`が全遷移の正本で、`crates/scada-alarm/tests/cases.rs`が当てる。同じ試験が、状態（初期値待ち・Normal・発生待ち・発生中の未確認／確認済み・復帰待ち・復帰の未確認・再発生待ち・評価不能・Engine単位の評価不能）×入力（成立・不成立・評価不能の値、満了、ACK、Engine、終了、復元）の組と、4つの`ackMode`の発生と復帰がfixtureにすべて現れることを確かめる。DB・購読・IPCは3-Cで足す。

3-C2a の保存基盤は `crates/scada-host/src/alarm_terminal.rs`（端末全体の排他 lock・監視中の Project・切替中の記録・session 世代番号の先行永続化と警報 DB の世代番号照合）と `alarm_db.rs`（Project ごとの警報 DB、適用済み定義・イベント・最後の状態・session の transaction、評価 hash・接続先による復元計画）に置く。警報 DB は `Arc<AlarmTerminal>` で端末 lock の所有権を保持し、端末設定は DB を開いたまま更新でき、書込みは `BEGIN IMMEDIATE` で始める。適用時に有効な condition の評価 hash と表示情報の id 集合を照合し、復元計画は ConditionSpec から評価 hash を計算し、session 開始 transaction ではその hash の全件一致と端末で直近に予約した未使用の世代番号を一度消費する。適用と session 開始は終了理由を DB 内の定義・無効 id 集合・接続先と照合し、condition イベントには同じ transaction の状態更新または削除を要求する。Engine は session 開始の commit 後に占有ガード付きの `StartedAlarmSession` として返す。評価器へ渡す前に破棄しても占有は解放される。condition のイベントは transaction ごとに一度読んだ適用済み定義の表示情報から名前・message・severity・限界名を写し、削除済みの condition は過去イベントの表示情報を引き継ぐ。前者の単体6件、後者の隔離一時 DB 13件が、世代番号の非再利用と設定喪失・巻戻しの停止、空の DB と初回適用だけの DB の受理、適用の原子性、強制終了の証拠と状態不明期間、別 Project へ切り替えた後の旧 session の終端、古い session の拒否、別 Project の適用済み定義の拒否、条件の引継ぎと終了、DB を開いた間の端末 lock の保持を検証する。隔離 DB のパスに `%` を含む試験も通し、`SqliteConnectOptions::filename` の経路を確認する。既存 format 1 DB にも履歴表示の索引を追加し、同一 process の session は1件に制限する。

3-C2b の `crates/scada-host/src/alarm_runtime.rs` は適用済み接続先から専用の TagClient SDK 購読を作り、値・接続状態・単調時計の満了・ACK を一列に処理する。SDK の `Unbound` はタグ未解決として評価し、watch が中間の切断を省略しても generation の変化で待ちを破棄する。`AlarmEvaluator` は DB の適用済み定義・session と呼出し側の値を照合し、毎入力で `Engine::step` を呼ぶ。変更したイベント・最後の状態・Engine 評価不能を警報 DB へ transaction で書いた後にだけ `Engine::commit` する。`AlarmRuntime` は変更通知、現在 Engine の snapshot、異常終了を含む稼働状態を公開する。ループバック Hub と一時警報 DB の試験で購読・未解決・発生・停止を、単体試験で値→タイマー→ACK、世代変更、接続先不一致、DB 失敗時の非 commit と異常終了通知を確認する。3-C2c の保存済みファイルからの適用・IPC は上記の入口に接続する。

3-C3a の警報 DB の書込み失敗は `alarm_runtime.rs` の `AlarmEvaluator` が扱う。`AlarmDbError::is_storage_outage`（I/O と SQLite の BUSY・LOCKED・NOMEM・READONLY・IOERR・FULL・CANTOPEN）だけを書込みの失敗とし、評価を続けて書けなかったイベントを `HistoryWriteFailure` に数え、ACK と適用を `HistoryUnwritable` で拒否する。`run_inner` が 5 秒ごとに `recover_history` を呼び、`alarm_db.rs` の `record_unrecorded_period` が `unrecordedPeriod` イベントと「最後の状態」の全件書直しを一つの transaction で行う。停止時に書き直せなければ session を停止なしで残す。`AlarmService` の snapshot が `historyWriteFailure` を返し、失敗の始まりと終わりは lagged 通知で snapshot の取り直しを促す。`alarm_runtime` の試験（`PRAGMA query_only` で書込みを失敗させる2件）と `alarm_service` の適用拒否の試験が回帰入口。

3-C3b の鮮度（REST の読み直し・購読の張り直し・受信の途絶）は `crates/scada-host/src/alarm_runtime/freshness.rs` の `Freshness` が状態を持つ。読み直しの周期・送信時の到着数・接続の世代（`epoch`）・失敗の連続と期限・張り直しの連続失敗を数え、§4.5 の優先で Engine 単位の理由（`desired`）を決める。`alarm_runtime.rs` の `run_inner` が読み直しの送信と応答（`reread_done`）、食い違いのときの読んだ値の採用と張り直し、`sync_availability` による理由の反映と回復後の値の入れ直しを行う。Hub への接続は `HubClients`（呼ぶたびに適用済みの接続先の client を作る関数）で受け、Tauri の `alarm.rs` の `hub_context` が保存済みの Hub の記録と接続先が一致するときだけ作る。`AlarmService` の snapshot が `rereadFailure` を返し、画面のヘッダーが「値の読み直しに失敗（n 回）」を出す。`freshness.rs` の単体試験（理由の優先・失敗の連続・client を作れない場合・値の比べ方）と、ループバック Hub の REST 応答を差し替える `alarm_runtime/freshness_tests.rs`（食い違いの採用と張り直し、読み直しの連続失敗、張り直しの連続失敗）が回帰入口。

警報の端末設定（[設計](../design/runtime/alarm-terminal-settings.md) T1a）は `crates/scada-host/src/alarm_terminal/alarm_settings.rs` が保持・読み直しの値の範囲と相互関係の検査、読込み時の組ごとの既定値への戻し（`StoredAlarm::normalize`）を持ち、`alarm_terminal.rs` が端末設定の `alarm` 欄として世代番号と同じ排他・全体置換で保存する（`set_alarm`）。`AlarmService` の `alarm_settings`／`set_alarm_settings` が Tauri の `alarm_settings_get`／`alarm_settings_set`（`authorize_alarm_settings` とフェーズの検査）を受け、session 開始時は `start_with_config` に、動いている Engine には `AlarmRuntime::reconfigure`（`Freshness::reconfigure`）で読み直しの値を渡す。回帰入口は `alarm_settings.rs`・`alarm_terminal.rs` の単体試験、`freshness_tests.rs` の `saved_reread_values_apply_to_the_running_engine`、`alarm_service.rs` の `alarm_settings_are_read_checked_saved_and_applied_to_the_engine`。 T1b の保持の上限による削除は `alarm_db/retention.rs`（`AlarmDb::prune`: `require_session` の下で残すイベントを飛ばし、期限内で止まる 1 回 10,000 件までの削除と、`retention_status` の現況）に置き、`AlarmEvaluator::prune_history` を評価の処理列（`run_inner` のタイマー、session 開始直後と `reconfigure` で即時、続きは 5 秒・それ以外は 1 時間）から呼ぶ。回帰入口は `alarm_db/retention/tests.rs` と `alarm_runtime.rs` の `retention_rounds_skip_outages_survive_transient_failures_and_stop_on_ownership_loss`。 T2 の音は `alarm_terminal/alarm_sound.rs`（WAV の検査 `check_wav`、設定の `SoundSetting`、ファイルの hash と検査で鳴らす音と代替の理由を決める `resolve`）に置き、`AlarmTerminal::import_sound`／`reset_sound` がファイルと設定を決めた順番で書き、`AlarmService` が `BuzzerDriver::set_sound`（鳴り続けなら鳴らし直す）・`play_test`（鳴り続けなら拒否）と `alarm_snapshot.buzzerSound` に渡す。Tauri の `alarm_sound_import`／`reset`／`test` は `src-tauri/src/alarm.rs`、buffer を持つ player は `buzzer.rs`。回帰入口は `alarm_sound.rs`・`alarm_terminal.rs`・`alarm_buzzer.rs` の単体試験と `alarm_service.rs` の `sound_import_and_reset_reach_the_player_and_the_snapshot`。 T3 の画面は `apps/banto-scada/src/lib/alarm-list/AlarmSettingsWindow.svelte`（入口はファイルのメニューとアラーム一覧の窓の「端末設定」。開閉・使えない理由・フォーカスの戻り先は `designer/controllers/runtime-windows.svelte.ts` の `openAlarmSettings`・`alarmSettingsReason`・`takeAlarmSettingsOpener`（R7e1）、`AlarmFeed` の任意のメソッド `alarmSettings`／`setAlarmSettings`／`importAlarmSound`／`resetAlarmSound`／`testAlarmSound`）で、範囲の検査・host の理由の文言・代替の知らせは `src/lib/alarm-settings.ts` の純粋な関数に置く。回帰入口は `alarm-settings.test.ts`、`src/native/project-file.test.ts` の command 名の試験、モックの feed（`mock-alarm-feed.ts`）を使う `e2e/alarm-terminal-settings.spec.ts`。

段階3の操作の実行記録（[設計](../design/runtime/operation-stage3-design.md) §5・§9、O2b-1）は `crates/scada-host/src/operation_db.rs` に置く。`OperationDb` が端末に 1 つの `operations.db`（format 1、WAL、要求 1 件を 1 行、`outcome` は `pending` から 1 回だけ確定）を持ち、開くときに前のプロセスの `pending` を `uncertain`／`interrupted` に直す。`classify_write_error` と `Finish::of_write` が tagclient の `ErrorKind` を §5 の区分に写す（知らない種別は `uncertain`）。`OperationLog` は送信中の行（端末で 1 つ、`begin` の `Busy`）と記録できなかった結果をプロセスの中で持ち、`latest` が `pending` の行を `Sending`／`Unrecorded` に読み分ける。回帰入口は `operation_db/tests.rs`（SQLite の trigger で書込みを失敗させる試験を含む）。

段階3の操作の書込み（同設計 §4〜§6、O2b-2a）は `crates/scada-host/src/operation_write.rs` に置く。`operation_write` が §4 の検査の順（1 要求の形 → 2 mode・認証・フェーズ・権限 → 3 適用中の Project（`resolve_target` → `write.when` → `resolve_value`）→ 4 catalog → 5 書込み契約・書き用キー・`busy` → 6 `pending` の行 → 7 申告 → 8 `AuthHost::gate()` の下での再照合と送信の開始）で進め、7〜8 と結果の確定は `begin` の直後に起動する別タスクで行う（呼び手が去っても送信枠と `pending` の行を残さない）。要求の形と Project での解決（入力の表記・小数桁・範囲）は純関数の `operation_write/resolve.rs`、catalog の型と値域（§4.2）は `operation_write/catalog.rs`。slot の `write.when`（#311 F4a、[計器の小窓](../design/runtime/instrument-faceplate.md) §2）は `operation_write/condition.rs` に置き、条件の slot のタグを読み用キーの `fetch_values` で読み直して（`condition_met`。同時に catalog も読み、`condition_tag_readable` でタグが有効で slot の型に合うこと（bool は `bit`、state は数値の型）を Runtime の読取と同じに確かめ、`snapshot_matches` で値と catalog の revision・run・収集の形が同じことも求める。出どころが模擬（`simulation`・`derived_simulation`）の値では、書く先に関わらず満たさない（`source_allowed`。Editor の模擬の書込みは別の経路）。Good・有限・bool は 0/1・知らない出どころでない・値が含まれる）、満たさなければ `condition_not_met` で拒む。読むのは 3 の slot の解決の後・値の検査の前と、手順 8 の遷移のロックを取る直前（ロックの下では Hub を読まない）の 2 回。§6 の運用フェーズは `equipment.operate`（O5、`auth.rs` の `EQUIPMENT_OPERATE`・`permission_catalog`・`HostAuth::holds`）を持つアカウントだけを通し、手順 8 の再照合でも読み直す（外されたら `auth_changed`）。付与は `user_admin.rs` の `update_user` の `permissions`、一覧は `UserEntry`（`users_list`）。画面は `apps/banto-scada/src/native/auth/UserAdminDialog.svelte` の「運転操作」の列（`client.ts` の `EQUIPMENT_OPERATE`、回帰入口は `session.test.ts` と `e2e/native-auth.spec.ts`）。書き用キーの登録・`hub_mismatch`・`write_stopped`・`key_invalid`・`too_soon`・`repeat_count` は O2c、Tauri の command は O2b-2b。回帰入口は `operation_write/tests.rs`（純関数）と `operation_write/flow_tests.rs`（実 `AuthHost` と loopback の模擬 Hub で §5 の各応答・送信の開始の前後の取消・`busy`・`record_failed`・`unrecorded`、O5 の `in_operation_only_an_account_holding_equipment_operate_writes`・`a_permission_revoked_before_the_send_starts_stops_it`、F4a の `a_write_whose_condition_is_not_met_*`・`the_condition_is_checked_after_*`・`a_condition_changed_before_the_send_starts_stops_it`、純関数は `tests.rs` の `a_condition_holds_only_*`）、権限の付与は `desktop_auth/tests.rs`。

拒否の集約（同設計 §7、O2c-1）は `crates/scada-host/src/operation_db.rs` の `OperationDb::fold_refusal`（slot の最新の行が同じ中身の `refused` で、最初の要求から `FOLD_WINDOW_MS`＝60 秒の内なら `repeat_count` を増やす 1 文の `UPDATE … RETURNING`）と、それを先に試す `OperationLog::refuse` に置く。回帰入口は `operation_db/tests.rs` の `identical_refusals_*`・`a_refusal_that_differs_*`・`only_the_newest_row_*`・`a_fold_that_cannot_be_written_*`。

端末の書込み状態と最小間隔（同設計 §7、O2c-2）は `crates/scada-host/src/operation_db/write_state.rs`（`WriteState`・`WriteStatus`、表 `terminal_write`、形式 2）と `OperationLog` の `gate`・`resume`・`key_registered`・`complete`（403 `key_tripped` で `stopped`、401 で `key_invalid`、file に書けなければ次の書込みで書き直す）に置く。`begin(request, min_interval)` は送信枠を取るときにも確かめる（`BeginError::Gate`）。検査の順は `operation_write.rs` の `write_client`（照会は `Interval::Skip` で `too_soon` を出さない）。回帰入口は `operation_db/tests.rs` の `a_tripped_key_*`・`a_refused_key_*`・`a_state_that_could_not_be_saved_*`・`sends_keep_the_minimum_interval`・`a_format_1_file_*` と `flow_tests.rs` の `a_tripped_key_stops_*`・`a_refused_key_makes_*`・`a_write_inside_the_minimum_interval_*`。

書き用キー（同設計 §7、O2c-3a）は `crates/scada-host/src/operation_key.rs` に置く。`WriteKeyStore`（製品は `lib.rs` の `local_write_key_store`、keyring のサービス `temp-scada-hub-write`）、`register`（形式と接続先を確かめ、keyring → 記録の順）・`delete`（記録 → keyring の順）・`load`（記録の `key_endpoint` と秘密がそろったときだけ `WriteKey`）。組にした接続先は `OperationLog::key`・`key_endpoint`・`key_registered(now, KeyRef)`・`key_deleted`（`terminal_write.key_endpoint`・`key_id`、形式 3。登録ごとに新しい keyring の項目）。`hub_mismatch` は `operation_write.rs` の `write_client`。回帰入口は `operation_key/tests.rs` と `flow_tests.rs` の `a_key_of_another_hub_is_never_used`、`operation_db/tests.rs` の `a_format_2_file_*`・`a_deleted_key_*`。

書き用キーの世代の照合（同設計 §7、O2c-3b-1）は `OperationLog::begin(request, min_interval, key_id)` と `complete` に置く。`begin` は 5 で確かめたキーの id（`WriteKey::id`＝`KeyRef::id`）が記録の今のキーと違えば `BeginError::KeyChanged`（理由 `key_changed`）で送らない。8 の送信の起動は `OperationLog::start_send(id, start)`（`state_lock` の下で最後の照合をしてから起動する。違えば `key_changed`）。送信枠はキーの id（`InFlight::sending_key`）を持ち、`complete` は `state_lock` の下でそのキーがまだ登録されているときだけ書込み状態を変える。回帰入口は `operation_db/tests.rs` の `a_late_trip_of_the_previous_key_*`・`a_late_trip_after_the_key_was_deleted_*`・`a_key_changed_before_the_send_slot_*`・`the_send_starts_only_with_*` と `flow_tests.rs` の `a_key_registered_again_after_the_check_*`・`a_key_changed_between_the_send_slot_and_the_send_*`。

書き用キーの Tauri の command（同設計 §7、O2c-3b-2）は `apps/banto-scada/src-tauri/src/operation.rs` の `operation_key_status`・`operation_key_register`・`operation_key_delete`・`operation_write_resume` に置く（Runtime だけ、`command_list.rs` の `RUNTIME_ONLY`、`capabilities/runtime.json`）。権限は `as_admin`（`key_lock` を待った後、`DesktopAuth::with_operation_settings` が遷移のロックの下でフェーズと Admin を確かめ、変更の確定までロックを持つ）。keyring は `OperationState::open` に渡す（製品は `scada_host::local_write_key_store`、試験は `mode_tests.rs` の `MemoryWriteKeys`）。書込み・照会のキーは `OperationState::write_key`。回帰入口は `src/operation_tests.rs` の `the_write_key_commands_*`・`a_key_change_waiting_while_the_admin_logs_out_*` と `src/mode_tests.rs`（ACL と command 一覧）。

実行記録の保持（同設計 §9・§11-7、O4a）は `crates/scada-host/src/operation_db/retention.rs` に置く。`OperationDb::prune`（日数と件数の両方を当て、`pending` でない古い端から `PRUNE_BATCH` 行まで）・`retention_status`、`OperationLog::set_retention`・`prune_at`、周期の `run_retention`（Tauri の `OperationState::open` が起こし、`close` で止める）。設定は `terminal_settings.rs` の `OperationRetention`（列 `retention_days`・`retention_count`、形式 6）、command は `operation.rs` の `operation_retention_set`・`operation_record_size`（行数は札の定期の状態に含めない）。回帰入口は `operation_db/retention/tests.rs`、`operation_db/tests.rs` の形式 5 の移行、`src-tauri/src/operation_tests.rs`、`e2e/runtime-mode.spec.ts` の O4a。

Runtime の書込みの端末設定（同設計 §7・§8、O2c-4a）は `apps/banto-scada/src/native/runtime/OperationSettingsWindow.svelte` と純関数の `operation-settings.ts` に置く。`createOperationSettingsHost` が 4 つの command を包み、`writeBadge` が上端の札（`RuntimeShell.svelte` が 5 秒おきに `operation_key_status` を読む）、`operationSettingsReasonText` が拒否の文を決める。回帰入口は `operation-settings.test.ts` と `e2e/runtime-mode.spec.ts` の `the write terminal settings`（モックの IPC）。最小間隔（O2c-4b）は `crates/scada-host/src/operation_db/terminal_settings.rs`（表 `terminal_settings`、形式 4・整数の CHECK は形式 5、`valid_min_interval`）と `OperationLog::min_interval`・`set_min_interval`、Tauri の `operation_min_interval_set`。回帰入口は `operation_db/tests.rs` の `the_minimum_interval_*`・`a_minimum_interval_out_of_range_*`・`a_format_3_file_*`・`a_format_4_file_*` と `src/operation_tests.rs` の `the_write_key_commands_*`。

段階3の操作の Tauri の command（O2b-2b）は `apps/banto-scada/src-tauri/src/operation.rs` に置く。`operation_write(request)` は Runtime だけ（`command_list.rs` の `RUNTIME_ONLY`、`capabilities/runtime.json` の `allow-operation-write`）で、`scada_host::operation_write` を呼ぶだけの薄い口。`OperationState` は Runtime mode の起動時にデータフォルダー直下の `operations.db` を開き（Editor mode は開かない）、開けなければ `record_failed`・`unrecorded: true` を返し、終了時（`main.rs` の `on_exit`）に閉じる。適用中の Project は `StartupProject::applied`、認証は `AuthState::auth_host`、購読の catalog revision は `NativeHost.read_revision`（購読の frame の `catalog_revision`。`Active` のロックを取らずに読む）。Hub の書込み契約（§11-8）は書込みのたびに読み用キーの `fetch_status` で `write_contract_v1` を確かめる（`operation_write.rs` の `write_contract_confirmed`、上流 #1223）。製品は書き用キーなし（O2c）で、Hub へは送らない。回帰入口は `src/operation_tests.rs`（Hub 未設定の `catalog_unavailable` の記録、`project_changed`、`invalid_request` を記録しない、`record_failed`、Editor mode）と `src/mode_tests.rs`（ACL と command 一覧）。

段階3の操作の行の照会（同設計 §8、O3a）は `crates/scada-host/src/operation_write/view.rs` と `operation.rs` の `operation_view(request)`（Runtime だけ、`allow-operation-view`）に置く。`{ equipmentId }` だけを受け、適用中の Project の機器種別の slot のうち `write` を持つものを順に、`OperationLog::latest` の最後の 1 件（`finished`・`sending`・`unrecorded`）と並べて返す。`blocked` は書込みと同じ関数（`admission`＝§4-2、`write_client`＝§4-5）と `OperationLog::is_sending` で、要求に依らない拒否の理由を記録せずに出す（遷移のロックと送信枠は取らない）。照会も Hub の状態を聞き（上限 3 秒）、製品では契約の無い Hub で `hub_unsupported`、ある Hub で `no_write_key`。行ごとの `blocked` は `write.when` を満たさない行の `condition_not_met`（全体が `blocked` でないときだけ、条件のタグをまとめて 1 回 `conditions_met` で読む。回帰は `the_view_marks_the_rows_whose_condition_is_not_met`）。回帰入口は `operation_write/flow_tests.rs` の `the_view_*`（各 `blocked` を同じ文脈の書込みの理由と突き合わせる）と `src/operation_tests.rs`。

段階3の操作の小窓が使う純関数（O3b）は `apps/banto-scada/src/lib/operation.ts` に置く。`operationRows` が機器種別の `write` を持つ slot を slot の順に操作の行（見出し・ボタン・入力の範囲）へ、`inputDecimals` が host の `slot_decimals` と同じ規則で入力の小数桁の上限を、`parseOperationInput` が host の文字数（`invalid_request`）・`resolve` の入力・`parse_input`・`has_fraction` と同じ結果を出す。`buildOperationRequest` は host の `OperationWriteRequest` の形、`confirmationContent` は確認の小窓（§8）の中身、`outcomeText`・`reasonText`・`SENDING_TEXT`・`UNRECORDED_TEXT` は §5・§8 の日本語。command `operation_view` の応答の型 `OperationView` もここに置く。行の `when`（#311 F4a）は条件の slot・値・理由の文（条件の slot の表示名と `stateDisplay`／`boolDisplay` の文字）で、`writeConditionMet` が host の `condition_holds` と同じ規則で満たすかを決める。入力の共通ケースは `examples/operation-input-cases.json` で、`operation.test.ts` と host の `operation_write/tests.rs`（`inputs_match_the_shared_cases`、`resolve` を通す）が同じファイルを読む。`operation.test.ts` は host の `reason` の定数と `INTERRUPTED` を Rust のソースから読み、文の無いコードで落ちる。画面は O3c-1（次の段落）。

段階3の Runtime の小窓の操作の行（同設計 §6・§8、O3c-1）は `apps/banto-scada/src/lib/designer/EquipmentOperationRows.svelte` と純関数の `apps/banto-scada/src/lib/operation-faceplate.ts` に置く。`createOperationHost` が command `operation_view`・`operation_write` を包み、`RuntimeShell.svelte` が起動時の Project（`manifest.projectId`・`projectDigest`）と組で作って `RuntimeOperator` → `OperatorView` → `PreviewPopups` → `PreviewWindow` へ渡す（Editor は次の段落の模擬の host）。押した配置は `Renderer` の `onopenequipment` の 3 つ目の引数（`screenId`・`objectId`）で、`PreviewPopups` が機器の小窓ごとに最後の 1 つを持つ。`faceplateNotice` が押せなさ（読込中・IPC の失敗・`blocked`・Project の不一致・配置なし・送信中）と初期設定中の文を、`rowStatus` が行の結果（記録の最後の 1 件か、記録に無いこの小窓の答え）を決める。`rowConditionText`（#311 F4a）は、小窓が読む条件の slot の値か照会の行の `blocked` のどちらかが満たさないとき、その行の入力・▲▼・ボタンを押せなくする理由の文を出す（`data-operation-condition`）。回帰入口は `operation-faceplate.test.ts` と `e2e/runtime-mode.spec.ts` の `the faceplate's operation rows`（モックの IPC）、条件の切替は `e2e/instrument-faceplate-sample.spec.ts`（両テーマ、模擬）。機器の小窓の盤面（#311 F4b、[計器の小窓](../design/runtime/instrument-faceplate.md) §1）は、段ごとの中身と順を純関数 `src/lib/faceplate-panel.ts` の `faceplatePanel`（札・警報の灯・縦の棒・数値の行・横の棒・モード・モードの灯・制御の形式。`scale` を持つ slot が無い種別は機器操作の盤面、盤面に出ない書ける slot は `others`）が決め、`designer/EquipmentFaceplatePanel.svelte` が描く。段 5 の行は `EquipmentOperationRows.svelte` の `controlsOf` の `part`（`FaceplateControlPart`: `full`・`open`・`status`・`chooser`・`stack`）で、閉じても送信中・結果・結果不明の注意を残す。見た目は伝統的な計器の小窓に寄せる（色は Banto のテーマの変数のまま）: 計器の盤面の state のモードは今のモードの文字のボタン 1 つ（`data-mode-chooser`・`aria-expanded`、Enter・Space で開き Esc で閉じる）から選ぶ（`FaceplateMode.chooser`、選択肢は `data-mode-choices` でボタンの上に浮かぶ選択の小窓。外を押すと閉じる）、機器操作の盤面のボタンは幅いっぱいに縦積み（`stack`）、数値は平らな行、灯は小さい文字、操作の注意は盤面の一番下。縦の棒は上端に `scale.max`・下端に `scale.min` と単位・横に目盛（`FACEPLATE_TICKS`）、横の棒は上に目盛と端の値（`data-faceplate-scale-min`・`data-faceplate-scale-max`）。盤面は模擬を表さない（模擬かどうかは Hub の責任。値の文字にも「SIM · 」は付かない（`plainText` は廃止）。2026-12-05 オーナーの決定）。灯・札は Good の値だけで点け、ほかは破線の枠と「!」（`data-lamp-state="unavailable"`）。操作の host があるときは `EquipmentOperationRows.svelte` が盤面を包み、行ごとの操作（ボタン・入力・▲▼・条件・結果）を snippet で段 5（行を押すと開く）・段 7・「その他の操作」へ渡す。host が無いときは `PreviewWindow` が読むだけの盤面を出す。小窓は盤面だけで、読取の一覧は出さない（2026-12-05 オーナーの決定。盤面に出ない slot は F5 の「詳細」の「全体」で見る）。機器の小窓の既定の幅は `preview-popups.ts` の `EQUIPMENT_POPUP_WIDTH`（320px）。高さは `PreviewWindow` が見出しと盤面の高さに合わせ（`ResizeObserver`、上限は `equipmentPopupMaxHeight`）、行を開くと追従し、利用者が寸法を変えたら以後は合わせない。見出しは機器番号と名称だけ。棒は純関数 `src/lib/faceplate-bars.ts` の `faceplateBars`（採用した行のうち `scale` を持ち `marker`・`hbar` でない number slot を宣言順に 4 本まで、塗りと印は `level.ts` の `levelFromSlot`、値の桁は `scale.decimals`、見出しは `label`）・`faceplateHBars`（`hbar`）と棒の横の印（`marker`、`on` の棒の目盛）で、描画は `designer/EquipmentScaleBars.svelte`。回帰入口は `faceplate-panel.test.ts`・`faceplate-bars.test.ts`・`e2e/faceplate-panel.spec.ts`（両テーマ）・`e2e/faceplate-bars.spec.ts`。計器の小窓 F1b-2（#311、[仕様](../design/runtime/instrument-faceplate.md)「モードの強調」「増減」）: ボタンを持つ bool・state slot の行は、今の Good の値と一致するボタンを選択中（塗り・`aria-pressed`）にし（`operation.ts` の `isModeRow`・`selectedButtonIndex`）、`write.input.step` を持つ入力に ▲▼ を出す。増減の計算は `stepOperationInput`（`10^−scale.decimals` を 1 とする整数、端で止める、固定の小数表記）で、入力欄を変えるだけ（書くのは「設定」から）。共通ケースは `examples/operation-input-cases.json` の `steps`（入力の検査は `inputs`）で、host の `stepped_inputs_pass_the_host_input_check` が増減で作った値を `resolve` に通す。e2e は `e2e/operation-mode-step.spec.ts`（両テーマ、模擬）。

Editor の表示プレビュー・運転表示の模擬の書込み（同設計 §8、O3c-2）は `apps/banto-scada/src/lib/operation-simulation.ts` に置く。`createSimulatedOperationHost` は IPC を呼ばない `OperationHost`（`simulated: true`）で、`simulateWrite` が host の `resolve` の順に検査して（`write.when` は host と同じく slot の解決の後・値の前に、条件の slot のタグの模擬値で確かめる。照会の行の `blocked` も同じ） slot のタグの模擬値と機器・slot の最後の 1 件を `Simulation`（編集 session の不変の状態、Project には入れない）へ書く。`App.svelte` が `Simulation` を持ち、`readSource` が無いときだけ `simulatedReadContext` で読取の表示（`readings`・`equipmentContext.readSlot`）に模擬値を Good として重ね、同じ host を `PreviewPopups` と `OperatorView` へ渡す。`readSource` があるとき（実 Hub の購読）は照会が TS だけの理由 `simulated_on_hub` を返して操作の行を押せなくする。小窓の「模擬」の札は `EquipmentOperationRows.svelte` が `host.simulated` で出す。回帰入口は `operation-simulation.test.ts` と `e2e/operation-simulate.spec.ts`。

段階3の操作履歴の窓（同設計 §9 の照会、O4b）は、照会を `crates/scada-host/src/operation_write/history.rs` の `operation_history`（期間・機器・区分 `HistoryOutcome`・カーソル `beforeSeq`、上限 `HISTORY_PAGE`＝500 行）と `OperationDb::history`／`OperationLog::history`（適用中の Project の行を `seq DESC` で読み、`pending` の行は `latest` と同じ `resolve` で `sending`／`unrecorded` にする）に、Tauri の command を `operation.rs` の `operation_history`（Runtime だけ、`allow-operation-history`）に置く。窓は `apps/banto-scada/src/native/runtime/OperationHistoryWindow.svelte`（`RuntimeShell.svelte` の上端の「操作履歴」から開く）、純関数は `src/lib/operation-history.ts`（`operationHistoryQuery` が絞り込みの欄から条件を、`operationHistoryLine` が行の表示文を作る。区分・理由・値の文は `operation-faceplate.ts` の `rowStatus` を共用し、機器の名前と操作の見出しは今の Project から引く）。回帰入口は `operation_db/tests.rs` の `history_lists_*`、`operation_write/history.rs` の試験、`src-tauri/src/operation_tests.rs` の `the_history_*`、`operation-history.test.ts`、`e2e/runtime-mode.spec.ts` の O4b。

警報の定義（段階3-B）はProject直下の任意の`alarms`（`alarms.ts`の`AlarmSettings`、schemaの`properties.alarms`と`$defs/alarmDefinition`）。形はschema、限界の順序・deadbandと限界の差・idと名前の重複はRustの`crates/scada-model/src/alarms.rs`とTSの`alarms.ts`の`validateAlarms`（`parseProject`から呼ぶ）。タグの型はタグ一覧があるときだけ`validateAlarmTagType`（編集のフォームから）。`scada-model`は`scada-alarm`へ依存せず、delayの上限は`MAX_DELAY_MS`と同じ値をschemaに置く。編集は`add-`・`update-`・`duplicate-`・`remove-alarm-definition`と`set-alarm-blink`（`editor/alarm-handler.ts`。定義が空で点滅もなければ`alarms`ごと外す）、設定UIは`App.svelte`の作業タブ「警報の定義」（`designer/AlarmSettings.svelte`、詳細フォームは`forms/alarm-definition-form.ts`）。`alarms.test.ts`・`examples/alarm-definition-cases.json`（TS/Rust共通、型のケースはTSだけ）・`e2e/alarm-settings.spec.ts`が回帰入口。

警報の小札（3-D1）は画面の直下の配置`alarmBadge`（`project.ts`の`AlarmBadgeShape`、schemaの`$defs/alarmBadgeInstance`）。指す定義・限界の検査はTSの`alarm-badge.ts`の`validateAlarmBadges`（`parseProject`から）とRustの`crates/scada-model/src/alarms.rs`の`validate_badges`、選択肢・既定・condition idも`alarm-badge.ts`。使用中の定義・限界を外す変更は`editor/alarm-handler.ts`が小札を示して止める。状態の導出は純関数`alarm-view.ts`の`alarmConditionView`（`ConditionState::display()`と同じ規則）、画面全体への配布は`alarm-view-state.svelte.ts`のモジュールの$state（`App.svelte`が`alarmSnapshot`と編集中のProjectを書く）、描画は`AlarmBadgePainting.svelte`（`ObjectPainting`から）。snapshotの型（conditions・`applied.displays`）は`alarm-mirror.ts`。e2e用のモックの警報feedは`mock-alarm-feed.ts`（製品からはimportしない。`e2e/alarm-badge.spec.ts`がテスト用に`main.ts`の`mount`を書き換えて`App`の`alarmFeed`へ渡す）。追加は`editor/placement-handler.ts`、編集は`forms/object-form.ts`・`numeric-properties.ts`・`editor/single-object-handler.ts`の`alarmBadge`、パレットの無効化は`PartPalette.svelte`の`hasAlarmDefinitions`。`alarm-view.test.ts`・`alarm-badge.test.ts`・`examples/alarm-badge-cases.json`（Rust `shared_alarm_badge_contract`と共通）・`e2e/alarm-badge.spec.ts`が回帰入口。[仕様](../design/graphics/alarm-badge.md)を参照する。

数値の警報の色（#304 V1a）は画面直下のタグを結合した Text の任意の`alarmColor: { alarmId }`（`project.ts`の Text の shape、schema の Text の枝。`binding`が必須、`boolDisplay`と排他）。指す定義があることだけを TS の`alarm-references.ts`の`validateAlarmColors`（`parseProject`から）と Rust の`crates/scada-model/src/alarms.rs`の`validate_badges`と同じループで確かめる。警報の定義を指す配置（小札・数値の文字）を集める`alarmReferences`・`referencedAlarmIds`、指す先の検査`validateAlarmColorTarget`、貼り付けの`assertAlarmColorPasteTarget`も`alarm-references.ts`。編集は`editor/single-object-handler.ts`の`alarmColor`（`binding: null`で一緒に消す、`boolDisplay`との両方向の拒否）、使用中の表示は`editor/alarm-handler.ts`（数値の文字が壊れる削除は小札と 1 つの一覧、種類・限界の変更は小札の文言）、clipboard は`clipboard.ts`（添える定義は小札 ∪ 数値の文字）と`editor/paste-handler.ts`。`alarm-references.test.ts`・`examples/alarm-value-color-cases.json`（Rust `shared_alarm_value_color_contract`と共通）が回帰入口。状態の合成（#304 V1b）は純関数`alarm-value-color.ts`の`alarmValueColor`（編集中の定義と snapshot の condition の和集合から、色の値ではなく`tone`・`severity`・下線・点滅・説明文を返す。各 condition の状態は`alarm-view.ts`の`alarmConditionView`）で、`alarm-value-color.test.ts`が回帰入口。描画（#304 V2a）は、意味から色への写像と組・縁取りの選択が`alarm-value-paint.ts`（`ALARM_VALUE_COLORS`・`alarmColorOn`・`alarmTextPaint`・下線の位置`alarmUnderlineBox`）、WCAG のコントラスト比が`canvas-colors.ts`の`relativeLuminance`・`contrastRatio`。状態は`alarm-view-state.svelte.ts`の`alarmValueColorOf`から読み、画面の背景は`Renderer.svelte`（編集・プレビュー・運転表示・ミニマップ）・`ScreenPainting.svelte`（小窓）・`ScreenView.svelte`（埋込画面は埋め込まれた画面の背景）から`ObjectPainting`の`background`→`Primitive`（`alarmPaint`）→`TextPrimitive`の`alarm`へ渡す。`TextPrimitive`が文字色・黒の縁取り（`paint-order: stroke`）・下線（`data-alarm-underline-mark`、点滅は下線だけ）・説明の後ろの状態の文字・`data-alarm-tone`・`data-alarm-underline`・`data-alarm-outline`を描く。`alarm-value-paint.test.ts`（写像・比・境目の両側・サンプルの読込）と`e2e/alarm-value-color.spec.ts`（両テーマ、モックの読取と警報 feed）が回帰入口で、サンプルは`examples/alarm-value-color.project.json`（Rust `alarm_value_color_sample_is_valid`）。Inspector の「警報の色」フォーム（#304 V2b）は`designer/AlarmValueColor.svelte`で、出す条件・選択肢の並び・編集コマンドは純関数`designer/forms/alarm-color.ts`（`showsAlarmColorForm`・`alarmColorGroups`・`alarmColorCommand`）。`App.svelte`の`alarm-color`の振り分けが`alarmColorCommand`を呼び、`alarmColor`を持つ Text では`BoolDisplay.svelte`が使えない旨の案内に切り替わる。`designer/forms/alarm-color.test.ts`と`e2e/alarm-value-color-form.spec.ts`が回帰入口。[仕様](../design/graphics/alarm-value-color.md)を参照する。

最新の警報の帯（3-D2）は画面の直下の配置`alarmBanner`（`project.ts`の`AlarmBannerShape`、schemaの`$defs/alarmBannerInstance`。持つのは`style`だけで参照の検査は無い）。表示の導出（停止中・監視できていない・別Project・1件の選び方・件数・評価不能の件数と主な理由）は純関数`alarm-banner.ts`の`alarmBannerView`、配布は小札と同じ`alarm-view-state.svelte.ts`の`alarmBannerViewOf`、描画は`AlarmBannerPainting.svelte`（`ObjectPainting`から。主の文字の省略は`svg-text-measure.ts`と`fitTextWidth`）。追加は`editor/placement-handler.ts`、編集は`forms/object-form.ts`・`numeric-properties.ts`・`editor/single-object-handler.ts`の`alarmBanner`。`alarm-banner.test.ts`・`examples/alarm-banner-cases.json`（Rust `shared_alarm_banner_contract`と共通）・`e2e/alarm-banner.spec.ts`（小札と同じモックの警報feed）が回帰入口。[仕様](../design/graphics/alarm-banner.md)を参照する。

アラーム一覧の窓（3-E1）は Project に保存しない窓。行（Normalでない・評価不能のcondition、Engine単位の評価不能の行、理由の行）・並び（未確認→severity→新しい順）・ACKで送る回・結果の文字・履歴の行と照会の条件は純関数`alarm-list.ts`（状態は`alarm-view.ts`の`conditionDisplay`、新しい順の`newerFirst`・`alarmOrderOf`・`severityOf`・理由のラベル・時刻は`alarm-banner.ts`から使う）。窓は`alarm-list/AlarmListWindow.svelte`（Bantoの`Modal`）、開閉と閉じたときのフォーカスの戻り先は`designer/controllers/runtime-windows.svelte.ts`の`openAlarmList`・`alarmListOpen`・`takeAlarmListOpener`（R7e1。preview を離れたら閉じる`$effect`と Project 採用時の閉じは App から呼ぶ）で、トレンド履歴の窓と同じ`overlays`のsnippetとして運転表示の間は`OperatorView`の`overlay`に描く（バーの「アラーム一覧」は`onopenalarms`）。IPCは`project-file-service.ts`の`AlarmFeed.ack`・`history`、デスクトップ版は`native/project-file.ts`の`alarm_ack`・`alarm_history`（`src-tauri/src/alarm.rs`）。e2eのモックは`mock-alarm-feed.ts`の`ack`・`history`。`alarm-list.test.ts`・`native/project-file.test.ts`・`e2e/alarm-list.spec.ts`が回帰入口。[仕様](../design/graphics/alarm-list.md)を参照する。

ブザー（3-E2）の鳴らす判断は`crates/scada-host/src/alarm_buzzer.rs`の純粋な状態`Buzzer`（未確認の回の集合・停止・一度鳴らし）と、排他・再生・知らせをまとめる`BuzzerDriver`。`alarm_service.rs`の pump が`AlarmChange`を当て、連番の飛び・Lagged では`alarm_runtime.rs`の`RuntimeSnapshots`（弱い参照の snapshot）で揃え直す。Engine を止める`stop_locked`などは`halt`で鳴らさない状態に戻す。状態は`AlarmSnapshot.buzzer`、変化は`lagged`（`alarm_changed_lagged`）で知らせる。再生は`apps/banto-scada/src-tauri/src/buzzer.rs`（Windows の`PlaySoundW`、コードで作る WAV、ほかはログ）、IPC は`alarm.rs`の`alarm_buzzer_silence`。画面は`AlarmFeed.silenceBuzzer`、`navButton`の行き先`silenceBuzzer`（`Renderer`・`ObjectPainting`・`CanvasWorkspace`の`buzzerAvailable`、`OperatorView`の`onsilencebuzzer`）と一覧の窓のボタン（`alarm-list.ts`の`alarmBuzzerText`）。回帰入口は`alarm_buzzer`・`alarm_service`の`buzzer_*`試験、src-tauri の`buzzer::tests`、`e2e/alarm-list.spec.ts`。

## scada-server core（S9b-1）・host 1（S9b-2）・HTTP（S9b-3）・LAN と TLS（S9b-4a・S9b-4b1・S9b-4b2・S9b-4b3）

scada-server の core（[設計](../design/runtime/scada-server-core.md) §3 の 1・2・9〜11、§5）は `crates/scada-server` に置く（Tauri・webview・HTTP に依存しない。アプリへの組み込みは S9b-2）。置き場は `profile.rs` の `ServerProfile`（`service.json` に `serviceId` を UUID v7 で作って持つ。読めないファイルは `profile_corrupt` で上書きしない）と `default_profile_dir`（`%LOCALAPPDATA%\temp-scada\server`）、置き場ごとの排他は `exclusive.rs`（Windows は置き場の正規化したパスから名前を作る `Global\` の名前付き mutex で、別の Windows セッションの core も排他する。開けない（他の利用者の mutex）ときも `already_running`、ほかはロックファイル。2 つ目は `already_running`）。`core.rs` の `ServerCore::start` が排他→置き場→`instanceId` の順に起動し、`status`（`api.rs` の `StatusResponse`、フェーズは今は `commissioning` の固定）・`subscribe`（`snapshot` の後に `seq` 付きの変化。遅れた購読は `seq` が飛ぶ。停止したら未読の分は捨てて終わる）・`stop` を持つ。状態は今は試験用の汎用の掲示 `post_notice` だけ。端末側の当て方は `cursor.rs` の `SubscriptionCursor`（`seq` の飛び・`instanceId` の変化で `Resnapshot`）、端末の口は `client.rs` の `ServerClient`（`status`・`subscribe`）とプロセスの中の `InProcessClient`（応答を JSON に通す）。誤りは `error.rs` の `ErrorCode`・`ServerError`（`ErrorBody` が `{ "error": { "code", "message" } }`）。回帰入口は `tests/contract.rs`（`Fixture` ごとに同じ検査を回す。プロセスの中と HTTP の 2 つ）と各モジュールの単体試験。

HTTP の口（S9b-3a、同設計 §3 の 2・6・8・10、§5）: `http.rs` の `router`（axum の `Router` を返すだけで bind しない。`GET /api/v1/identity`（`serviceId` だけ、鍵なし）・`GET /api/v1/status`（loopback は鍵なし、LAN の `lan_router` は端末の鍵）・`POST /api/v1/terminals/register`（登録の符号）・`GET /api/v1/events`（WebSocket、`Authorization: Bearer <端末の鍵>`。失効の通知は鍵を確かめる前から受け、鍵と購読は upgrade の前に確かめる。失効すると最初の送信の前でも、送信の待ちの最中でも close の 4401 を送って終える（送れなければ切るだけで、端末は購読し直して `unknown_terminal` で失効を確定する）。読まない端末への 1 回の送信は `SEND_TIMEOUT`（5 秒）で切る）、誤りの HTTP 状態は `status_code`）。端末の登録と鍵は `terminals.rs` の `Registry`（置き場の `terminals.json` に鍵の SHA-256 だけを持つ。失効した端末は記録のために残し、鍵は `unknown_terminal`。登録の符号は 12 文字・1 回限り・10 分・新しく出すと前のは無効・5 回誤ると無効。読めないファイルは `profile_corrupt` で上書きしない。core の停止は台帳のロックの下で `close` し、進行中の保存を待ってから置き場の排他を離す）。符号を出す・一覧・失効は server の端末の操作として `ServerCore` の `issue_enrollment_code`・`terminals`・`revoke_terminal` だけにあり、HTTP には出さない（認証の再開まで、server の操作者とほかのローカルの処理を見分けられないため）。HTTP の client は `http_client.rs` の `HttpClient`（`SharedTarget` から作る。S9b-3 は loopback の IP アドレスへの平文の `http` だけを受け（`localhost` などの名前は他へ解決され得るので受けない。リダイレクトに従わない）、LAN と `https` は S9b-4 の TLS まで `invalid_setting`。符号・鍵を送る前に `identity` の `serviceId` を照合して違えば `wrong_service`（status は鍵があれば鍵を付けて読む）、届かなければ `unreachable`）。HTTP の購読は、停止の前に送り出した分が届くことがある（プロセスの中は未読を捨てる）。回帰入口は `tests/contract.rs`（`http_` の 7 件）・`tests/http.rs`（鍵・失効・再起動・別の serviceId・符号の拒否・loopback だけ）・`terminals.rs` の単体試験。host の側（S9b-3b1）: `listen.rs` の `Listener`（`127.0.0.1` の `DEFAULT_LOOPBACK_PORT`（8731）で Router を待ち受け、`ServerCore::set_listen` で `status.listen` に出す）、`link.rs`（共有の端末の登録 `StoredRegistration` を serviceId ごとに置く `TerminalKeyStore`、製品は `WindowsTerminalKeys`（資格情報のサービス名 `temp-scada-server-terminal`）、試験は `MemoryKeyStore`。`SharedLink` が購読を開いたまま保ち、切れたら購読し直し、close 4401 か購読の `unknown_terminal` で `LinkState::Revoked` になって止まる。`HttpClient` の 1 回の要求（status・登録・購読の確立）は `REQUEST_TIMEOUT`（10 秒）で `unreachable`）。`launch.rs` の `EmbeddedHost::start_services`（起動の判定の後に、埋め込みなら待ち受け、共有なら購読）・`register`・`issue_enrollment_code`・`terminals`・`revoke_terminal`、状態の `terminalId`・`listenError`。アプリは `src-tauri/src/server.rs` の `ServerHost::launch`（`launch_with` で試験は資格情報の代わりにメモリと空きポート）と command `server_register`・`server_enrollment_code_issue`・`server_terminal_revoke`（Editor だけ）・`server_terminals`（両方）。回帰入口は `tests/host.rs`（待ち受け・ポートの衝突・登録・再起動・失効で止まる・届かない・別の serviceId・LAN の URL）と `server_tests.rs` の IPC。画面（S9b-3b2）: `server.rs` の `start_events` が `EmbeddedHost::link_state`（共有の接続）と `terminal_changes`（`Registry` の登録・失効・購読の開閉で進む watch、`ServerCore::terminal_changes`）を見て `server_status_changed`（中身なし）を送り、`src/native/server/ServerEntry.svelte` が受けて `server_status` を読み直す（窓を開かなくても上端が追う）。`ServerStatusWindow.svelte` は server の端末で登録した端末の一覧（知らせのたびに読み直す）・符号の発行・失効の確かめ、共有の端末（Editor、`needsRegistration`）で登録の欄。文と入力の検査は `server-status.ts`（`operationErrorText` は登録の `unreachable` を「済んだかもしれない」と書く）。回帰入口は `server_tests.rs` の登録の試験（イベント）、`terminals.rs` の `every_change_of_the_list_is_signalled`、`server-status.test.ts`、e2e の `native-server-terminals.spec.ts`・`runtime-mode.spec.ts`（一覧だけで操作なし）。

LAN の待ち受け（S9b-4a、同設計 §3 の 5、§5.1）: 設定は `lan.rs` の `LanListen`（置き場の `lan-listen.json`、既定は無効・`0.0.0.0`・`DEFAULT_LAN_PORT` = 8740）、証明書は `tls.rs` の `ServerIdentity`（`lan-certificate.json` に証明書と鍵の DER を 16 進で 1 ファイル）と `CertificateFingerprint`（DER の SHA-256、`AB:CD:…` の表記）。core の口は `ServerCore::lan_listen`・`set_lan_listen`（有効にすると証明書を作る。フェーズが開発・初期設定でなければ `auth_unavailable`）・`lan_certificate_fingerprint`・`regenerate_lan_certificate`（証明書の差し替えと `certificate_changes` の通知を LAN の lock の中で行い、LAN の接続を切る）。`Shared::lan_tls_config` は TLS の設定と、その世代を既に見た監視を同じ lock の下で 1 組として返す（#496）。鍵のファイルは `profile.rs` の `write_private_atomically`（Unix は一時ファイルを 0600 で作る）で書く。待ち受けは `listen.rs` の `LanListener`（`http::lan_router` を包む。握手は接続ごとの task で、握手中と引き渡し待ちは `HANDSHAKE_LIMIT`（32）の `Semaphore` で上限を設け、上限では受け付けを止めて待たせる。待ち受けの drop で握手中の task も終わる。`CutStream` が待ち受けの drop と証明書の作り直しで読み書きを止める。axum の `Listener` を `TlsIncoming` で実装）。client は `http_client.rs` の `HttpClient::new` が URL・`serviceId`・`SharedTarget.certificate_fingerprint` の組を検査し、`tls.rs` の `pinned_client_config`（`PinnedCertificate` の verifier、provider は aws-lc-rs を明示）を reqwest（`tls_backend_preconfigured`）と購読の `tokio-rustls` に渡す。握手で拒んだ誤りは `is_certificate_refusal` で `certificate_mismatch` にする。試験: `tests/lan.rs`（既定は無効・永続・読めないファイル・指紋の違う server と平文の server が要求を受けないこと・作り直しと待ち受けの drop で購読が切れること）、`tests/contract.rs` の `tls_*`（契約を TLS の client で）、`tests/http.rs` の URL の規則と identity の形。単体試験: `core.rs`（取得と作り直しが重なっても旧い設定の監視が変わる）・`listen.rs`（握手の上限と停止）・`tls.rs`（Unix で鍵のファイルが 0600）。

host への組み込み（S9b-4b1、同設計 §5.1 と S9b-4b1 で決めたこと）: 端末の設定 `ConnectionSetting::Shared` の任意の `certificate_fingerprint`（`validate` が `https://` に必須・`http://` に禁止）を `plan_launch` の `LaunchPlan::Connect` から `SharedTarget` へ渡す。`launch.rs` の `EmbeddedHost::start_services` は設定が有効なら `LanListener` も bind し、`set_lan_listen`（保存→待ち受け直し／落とす。結果の `LanApplied` の `listenError` が「保存したが待ち受けていない」）・`regenerate_lan_certificate`・`lan_url`、状態の `lan`（`LanStatus`、埋め込みだけ）を持つ。`stop` は core の後に loopback と LAN の待ち受けを落とす。`link.rs` の `SharedLink::server_status` は登録の後は鍵付きで読む（LAN の status）。`certificate_mismatch` は `LinkState::Retrying` のまま backoff で接続し直し、理由はそのまま出る。アプリは `server.rs` の command `server_lan_set`・`server_lan_certificate_regenerate`（Editor だけ、変更の後に `server_status_changed`）。回帰入口は `tests/host.rs` の LAN の 4 件（指紋を持つ端末の登録と購読・指紋の違う端末が符号も鍵も送らない・有効と無効で待ち受けが開閉・作り直しで `certificate_mismatch`）、`launch.rs` の `the_fingerprint_goes_with_https_only`、`server_tests.rs` の `the_server_terminal_changes_its_lan_listener_at_once`、`mode_tests.rs` の一覧。

画面（S9b-4b2）: `src/native/server/ServerLanSection.svelte` が server の端末の LAN の欄（`ServerStatusWindow.svelte` が `status.lan` のある埋め込みの端末でだけ出す）。状態・待ち受けの URL・証明書の指紋（選んで写せる）・`listenError` を出し、Editor（`settings` あり）では有効・アドレス・ポートを保存（`server_lan_set`、すぐ効く）し、確かめの欄を経て証明書を作り直す（`server_lan_certificate_regenerate`）。運用のフェーズでは欄を止めて理由を出す。Runtime は表示だけ。全インターフェース（`0.0.0.0`・`::`）の待ち受けの URL は「待ち受け」として出し、接続先の例は特定のアドレスのときだけ出す（`lanConnectUrl`・`lanGuideText`、#497 オーナー）。純関数は `server-status.ts`: `lanFromDraft`（アドレスとポートの形）、`lanOutcome`・`lanOutcomeText`（保存したが待ち受けていないのを保存の誤り `lanErrorText` と分ける）、共有の設定の指紋 `wantsFingerprint`（`http://` では出さず送らない）・`normalizeFingerprint`（`:`・空白・大小文字を問わず `AB:CD:…` に）、`certificate_mismatch` の文（`serverReasonText`・`operationErrorText`、上端は `serverBadge` の「server: 証明書が違う」と `ServerEntry.svelte` の title）。回帰入口は `server-status.test.ts`、e2e の `native-server-terminals.spec.ts` の S9b-4b2 の 2 件・`native-server-entry.spec.ts`（指紋の入力と保存）・`runtime-mode.spec.ts`（表示だけ）。#498 のレビューで足したこと: 有効なのに指紋が無い（証明書のファイルを読めない、`profile_corrupt`）ときも確かめつきの「証明書を作り直す」を出し（運用のフェーズを除く）、ポートの使用中などとは文を分けた。共有の端末の指紋の欄は「0.0.0.0・:: は入れず server の計算機の実際の IP を使う」と明記し、URL のホストがそれなら保存の前に止める。`certificate_mismatch` の案内に「指紋を保存したら、アプリを起動し直すと新しい設定でつながります」を足した。

閉じるときの確認とトレイ（S9b-4b3）: `src-tauri/src/close.rs` の `CloseGuard::request_window` が、LAN で提供中（`server.rs` の `ServerHost::lan_serving`。埋め込みの LAN の待ち受けが bind されているときだけ真で、起動・`server_lan_set`・作り直し・`stop` の後に lock の中で更新する原子の値。閉じる要求は lock を待たない）なら、収録の判定より先に `scada:close` の kind `lan_serving` を聞く。返答は `shown` の後に `tray`（`to_tray`: トレイのアイコンを作ってから窓を `hide`。作れなければ隠さない）・`exit`（`Outcome::Continue` → `exit_past_lan` が `request` で今までの `candidate`／`waiting` へ。収録が片付いていればすぐ `app.exit`）・`cancel`。問いに合わない返答は `invalid_reply`。`shown` が期限（3 秒）内に来ないときは LAN の問いだけトレイに残す（`unanswered` が `Outcome::Tray`）。トレイ（id `TRAY_ID`、メニュー「開く」「終了」、アイコンの左クリックで開く）は初めて隠すときに作り、窓が隠れている間だけ見せる。`show_window`（開く・二重起動の `app_mode::on_second_instance`）が窓を出してトレイを見せなくする。トレイの「終了」は窓を出してから `exit_past_lan`。画面は `src/native/close.ts`（`ANSWERS` で問いごとの返答を絞る）と `CloseConfirm.svelte` の「他の端末へ server を提供中」の窓。回帰入口は `close.rs` の単体（LAN の問いが先・終了で既存の確認へ・期限切れでトレイ・返答の取り違え）、`control_tests.rs` の `the_close_confirmation_is_answered_over_ipc`（IPC の返答・トレイの作成と `show_window` で消える）、`server_tests.rs` の `lan_serving` の確かめ、`close.test.ts`、e2e の `native-close.spec.ts` の S9b-4b3 の 1 件。 #499 のレビューで足したこと: トレイは `tray_icon` で一度だけ作り（処理の登録もそのとき 1 回、`CloseGuard::trays_built`）、以後は `set_visible` で出し入れする。`show_window` はメインスレッドで `reveal` を 1 つの手続きとして行い、`shown_after`（`show` の成功と直後の `is_visible`）のときだけトレイを見せなくする。トレイの「終了」は `reveal` が真のときだけ `exit_past_lan`。`to_tray` は `hide_behind_tray`（用意できなければ隠さない・隠せなければアイコンを戻す）で、`app_close_reply` は `tray_unavailable`／`tray_hide_failed` を返し、画面は `close.ts` の `TRAY_FAILURES` の文言を「トレイに移せませんでした」の窓に出す（`dismiss` で閉じる）。期限切れの経路はメインスレッドで `follow_logged`。試験: `close.rs` の `hiding_to_the_tray_needs_the_icon_and_takes_it_back_on_failure`・`the_tray_icon_goes_only_when_the_window_is_seen_shown`、IPC の試験で隠す・開くを繰り返しても `trays_built` が 1、`close.test.ts` と e2e の「a window that could not go to the tray stays and says why」。

host 1（S9b-2a、同設計 §3 の 3・4・12）の判定は `crates/scada-server/src/launch.rs` に置く（Tauri に依存しない）。端末の接続の設定は端末のデータの置き場（`%LOCALAPPDATA%	emp-scada`）の `server-connection.json`（`ConnectionSetting`: `local` か `shared`（`url`・`serviceId`）、`formatVersion` 1。URL は `url` で解析し、`http`・`https` とホストと任意のポートだけ。初回の起動は `local` を保存して埋め込む（保存できなければ `storage_failed` で何も起動しない）。保存すると印 `server-connection.configured` を先に作り、印があって設定が無い端末は `setting_missing` で何も起動しない（失った共有の設定をローカルにしない、#483 オーナー）。読めなければ `setting_corrupt` で上書きしない）。`plan_launch` が上流 T16-2 の判定（ローカルは `ServiceProbe` が `NotInstalled`・`Stopped` なら埋め込み、`Healthy` ならサービスへ（S12b まで未対応）、`Undetermined` と設定が欠けた・読めないときは何も起動しない。共有は探らず埋め込まない）、`EmbeddedHost` が起動時に 1 回だけ判定して core を持ち、`status` が端末から見た状態 `TerminalServerStatus`（`embedded`・`connected`・`disconnected`・`failed` と理由）を返す。製品の `ServiceProbe` は `NoServiceHost`（常に `NotInstalled`）。アプリ側は `apps/banto-scada/src-tauri/src/server.rs` の `ServerHost`（`main.rs` の setup で Editor・Runtime の両方で起動し、終了の処理の最後に `stop`）と command `server_status`（両方の窓）・`server_connection_get`／`server_connection_set`（Editor だけ。保存は次の起動から効き、実行中は切り替えない）。共有の接続（HTTP の client）は S9b-3 なので、共有の端末は今は常に「未接続」（`not_connected`）。回帰入口は `launch.rs` の単体試験と `src-tauri/src/server_tests.rs`（IPC）。 画面（S9b-2b）は `apps/banto-scada/src/native/server/`: `server-status.ts`（command の形と `createServerHost`・`createServerSettingsHost`、上端の表示 `serverBadge`、理由の文 `serverReasonText`、設定の下書き `settingFromDraft`（空欄と serviceId の形だけを先に示す。URL は host の検査が正）、誤りの文 `settingErrorText`）、`ServerEntry.svelte`（上端の表示のボタン。状態は起動時・窓を開いたとき・「状態を読み直す」で読み、周期では読まない）、`ServerStatusWindow.svelte`（状態の窓。`settings` を渡すと接続の設定の欄を出す。保存した設定を読み終えるまで欄と保存を止め、読めなかったときはモードを選び直すまで保存しない。保存中に閉じて開き直したときの読込みは、保存の完了を待ってから読む（失敗していたらその文を出す）。共有の説明は書込みが止まると約束しない（S9b-5 までは書込みは今の経路のまま）、#484 オーナー）。Runtime は `RuntimeShell.svelte` の上端に設定なしで、Editor は `NativeShell.svelte` のヘッダー（Hub の右）に設定ありで置く。回帰入口は `server-status.test.ts`、`e2e/runtime-mode.spec.ts` の S9b-2b の 2 件（模擬の既定は `SERVER_EMBEDDED`）、`e2e/native-server-entry.spec.ts`。

札掛けの server の側（#315 T1a、[設計](../design/runtime/equipment-tagout.md) §5・§6・§10 の T1 で決めたこと）: `tagout.rs` の `Tagout`（置き場の `tagout.db`（SQLite、`equipment_tags`・`tag_events`・`meta`）と `tagout.revision`。変化はどれも 1 つのトランザクションで記録の後にだけ変える（`record_failed`）、拒んだ掛け外しは `refused` の行。札の変化は新しい改訂の番号を `tagout.revision` に先に保存してから DB に記録し、次の番号は両方の大きい方から進める（#488 オーナー）。`tagout.revision` があるのに DB が無い・DB の改訂が古い・ファイルが無いか遅れていると `NeedsReconcile`、読めない DB は上書きせず `Unavailable`。どちらも `check_write` は `tag_unknown`）。core の口は `ServerCore::place_tag`・`remove_tag`・`tags`・`check_write`（同じ Project の機器の id か、どの Project でも書込先の外部名で当てる）・`confirm_tagout_reconciled`・`tag_history`。呼び手は `Caller`（埋め込みは「server の端末」、登録した端末は台帳の名前。失効した端末は `unknown_terminal`）、利用者は「未ログイン」、開発・初期設定のフェーズだけ掛け外せる（`auth_unavailable`）。購読の状態 `ServerState` に `tags`・`tagout`、変化 `StateChange::TagPlaced`・`TagRemoved`・`Tagout`（札の排他の下で記録の後に送る）。回帰入口は `tagout.rs` の単体試験（当て方・形の誤り・フェーズ・再起動・DB の消失と照合・古いバックアップ・読めない DB）と `tests/tagout.rs`（購読の順・端末の名前・失効・再起動）。

札の HTTP の口（#315 T1b1）: `http.rs` の `GET /api/v1/tagout`（一覧）・`POST /api/v1/tagout/place`・`/remove`・`/check`（`CheckWrite`）・`GET /api/v1/tagout/history?limit=`（既定 100、上限 `MAX_TAG_HISTORY_ROWS` = 1000）。どれも端末の鍵を要求の頭の extractor（`Authenticated`）で本文より先に確かめ（鍵の無い要求は本文を待たずに `unknown_terminal`、#489 Codex）、呼び手は `Caller::Terminal`（台帳の名前で記録）。照合済みの記録は HTTP に出さず server の端末の操作のまま。`ServerClient` に `tags`・`place_tag`・`remove_tag`・`check_write`・`tag_history` を足し、`InProcessClient` は `Caller::Embedded`、`HttpClient` は `keyed`（鍵が無ければ送らず `unknown_terminal`、`serviceId` を照合してから鍵を送る、10 秒の上限。掛け外しの時間切れ・切断は `unreachable` で、記録されたかは一覧で読み直す）。回帰入口は `tests/contract.rs` の `tags_are_placed_checked_and_removed`（両方の client）と `tests/tagout.rs` の鍵・本文を待たない拒否・形の誤り・別の server の試験。

札の端末の command（#315 T1b2）: `src-tauri/src/tagout.rs` の `tagout_list`・`tagout_history`（両方）、`tagout_place`・`tagout_remove`（Runtime だけ）、`server_tagout_reconcile`（Editor だけ）。掛けるときは `place_request` が `scada_host::operation_write::tag_targets`（`resolve.rs`。適用中の Project の機器番号と、`write` を持つ slot の割付の外部名）で解決する。host の `ServerHost::client` が `EmbeddedHost::server_client`（`terminal_client.rs` の `TerminalClient`: 埋め込みは `InProcessClient`、共有は `SharedLink::keyed_client` の鍵つき `HttpClient`）を lock の外へ取り出して問い合わせる。誤りのコードに host が出す `unknown_equipment`・`project_changed` を足した。回帰入口は `src-tauri/src/tagout_tests.rs`（Runtime の掛け外し・共有の端末の一覧・照合済みの記録）、`operation_write/tests.rs` の `tag_targets_are_the_bound_writable_slots_of_the_equipment`、`mode_tests.rs` の command の一覧。

札の変化の知らせと TS の札の層（#315 T3a）: `crates/scada-server` の `ServerCore::tag_changes`（`Shared::change` が札の変化（`StateChange::is_tagout`）の後に増やす watch）、`SharedLink::tag_changes`（`read_until_end` が snapshot と札の変化で増やす）、`EmbeddedHost::tag_changes`。Tauri の `server.rs` の `start_events` がこれを `tagout_changed`（`TAGOUT_CHANGED_EVENT`）で両方の窓へ送る。TS は `apps/banto-scada/src/lib/tagout.ts`: `createTagoutHost`（command と `tagout_changed`・`server_status_changed` の購読）、`createSimulatedTagoutHost`（Editor の模擬の札、§8）、`createTagoutMirror`（最新の一覧の写し。後に始めた読み直しの答えだけを採る）、`equipmentTagView`・`tagBlockText`（小窓の札の欄と操作の行の押せなさ）、`normalizeTagReason`（server と同じ理由の規則）、`tagoutErrorText`・`isOutcomeUnknown`。回帰入口は `tests/host.rs` の `both_terminals_hear_of_tag_changes_and_not_of_notices` と `src/lib/tagout.test.ts`。

小窓の札の欄（#315 T3b）: `OperationHost.tagout`（Runtime は `RuntimeShell.svelte` が `createOperationHost` の 5 つ目の引数に `createTagoutHost` を渡す。Editor は `App.svelte` の `simulatedTagout`（`createSimulatedTagoutHost`、Project の採用とモードの切替で `reset`）を `simulatedOperations.tagout` に置き、`createSimulatedOperationHost`・`createSimulatedBatchHost` の `tagged` で模擬の書込みを `tagged_out`（`TAGGED_OUT`）で拒む）。`EquipmentOperationRows.svelte` が小窓ごとに `createTagoutMirror` を持ち、`equipmentTagView`・`tagBlockText` で操作の行の押せなさ（`blocked`、札の文は `data-operation-tagout`）を決め、盤面の `tag` snippet（`EquipmentFaceplatePanel.svelte` の段 1 の左）に `designer/EquipmentTagout.svelte`（札のボタン `data-tagout-place`・印 `data-tagout-tag`・`data-tagout-unknown`、掛ける・外す小窓 `data-tagout-dialog`）を出す。理由の文は `operation.ts` の `tagged_out`・`tag_unknown`。回帰入口は `e2e/tagout-simulate.spec.ts`（両テーマ）、`e2e/runtime-mode.spec.ts` の `the faceplate's tag-out`（モックの `tagout_list`・`tagout_place`・`tagout_remove`）、`operation-batch.test.ts` の `simulated tags`。

札の一覧（#315 T4a）: `RuntimeShell.svelte` が `createTagoutHost` を 1 つ作り、操作の host（小窓）と上端で共用する。上端は `createTagoutMirror` の写しから `src/lib/tagout-list.ts` の `tagEntryBadge`（「札 n」・「札: 確かめられません」・「札: 確認中」）でボタン `data-runtime-tagout-entry` を出し、押すと `native/runtime/TagListWindow.svelte`（`data-tag-list`）を開く。行の並びと区分（Project に無い機器・別の Project の札を先頭）は `tagListRows`、確かめられない理由は `tagoutUnknownReason`。掛ける・外す小窓は `designer/TagChangeDialog.svelte`（`open(request, opener)`）に切り出し、小窓の札の欄 `EquipmentTagout.svelte` と一覧の窓が共用する。回帰入口は `src/lib/tagout-list.test.ts`、`e2e/runtime-mode.spec.ts` の `the top bar's tag list`（モックの `tagoutState`）。

工程図の札の印と画面の上の入力の押せなさ（#315 T4b）: 判定は `src/lib/tagout-marks.ts`（`TagoutDisplay` = 写しと Project の id、印の `diagramTagMark`、押下の `pressTagView`・`pressTagBlock`（`equipmentTagView`・`tagBlockText` と同じ文）、理由の順 `withTagBlock`、一括の計画から札の行を外す `batchPlanWithTags`）。写しは Runtime が `RuntimeShell.svelte` の上端の `tagSnapshot`（T4a）を `RuntimeOperator.svelte` → `operator/OperatorView.svelte` へ、Editor は `App.svelte` が模擬の札の `createTagoutMirror` を 1 つ持ち、表示プレビューの `CanvasWorkspace.svelte`（`mode === "preview"` のときだけ）・`PreviewPopups.svelte`・運転表示の `OperatorView` へ `tagout` で渡す。`Renderer.svelte` は編集中は使わず、印は `TagMarks.svelte`（全部の配置の後、`data-diagram-tag`）、埋め込みは `ScreenView.svelte`、画面の小窓は `ScreenPainting.svelte`（`PreviewWindow.svelte` が渡す）。押下は `PressWriteTargets.svelte` の `blocked`（`aria-disabled`・`data-press-write-tagout`、押すと `designer/PressWriteEntry.svelte` の `tag` で理由）、一括は `TableBatchTargets.svelte` の `blocked`（`data-table-select-tagout`）と `designer/TableBatchDialog.svelte`（`batchRowText` の `detail`、BatchPlanRow の `blocked: "tagged_out"`）。回帰入口は `src/lib/tagout-marks.test.ts`、`e2e/tagout-simulate.spec.ts` の `marks the diagram`、`e2e/runtime-mode.spec.ts` の `T4b`。

操作履歴の窓の札の行（#315 T4c）: `OperationHistoryWindow.svelte` が `RuntimeShell.svelte` の `createTagoutHost`（`history` が `tagout_history` を `limit` で呼ぶ）を `tagHost` で受け、区分「札」（`data-operation-history-tags`）を選んだ照会のたびに上限 1000 件を読む。純関数は `src/lib/tag-history.ts`: `historyRequest`（絞り込みの欄から操作の照会と札の絞り込み）、`filterTagEvents`（適用中の Project・期間・機器）、`tagHistoryLine`（区分「札: …」・拒んだ理由の文・端末）、`mergeHistory`（時刻の新しい順、操作の行の続きがある間はそれより古い札の行を出さない）、`tagHistoryTruncated`・`tagHistoryIssueText`。行は `data-operation-history-tag-row`、読めない理由は `data-operation-history-tag-issue`。回帰入口は `src/lib/tag-history.test.ts`、`e2e/runtime-mode.spec.ts` の `T4c`（モックの `tagHistory`・`tagHistoryError`）。
