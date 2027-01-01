# SCADA の独立開発と industrial への統合

industrial #1209 の[日別転記と日締め](implementation-status.md#確定履歴の日別転記industrial-1209)は Host の明示実行と、対象を設定したデスクトップでの自動実行に対応する。公開済みの旧世代は読取リースと24時間の保持条件で整理する。日中の計画・対応表変更は実際の適用境界ごとに分けて日単位で照合する。Host は industrial PR #1616 のマージコミット `cbd5ea3f` に固定した。[一時 SQLite での並行追記試験](../performance/host-committed-day-load.md)に基づき、正本の再照合中も実 Recorder の1秒周期の記録を継続できるようにした。

## LEAPS の工程図埋め込みと搬送区画（#606・#608）

[設計案と受入条件](../design/runtime/leaps-operator-embed.md) に沿い、先に外部アプリから工程図を開く契約、その上で区画選択を返す部品を扱う。

## ブラウザ運転端末への値配信（#610、設計案）

現在、登録済みブラウザは `browser.js` から約 5 秒ごとに `status` を、工程図を開いている間は `monitor` を要求する。`http/browser/operator.rs` は端末・セッション・利用者を照合し、工程図には現在の Hub と一致する表示フレームと警報表示を返す。既存の `/api/v1/values` はデスクトップ端末の鍵で購読する API で、ブラウザにはその鍵を渡していない。

1. **購読の開始**。既存の同一オリジンの POST に読み取り専用の購読操作を追加し、応答を SSE として `fetch` で読む。端末 Cookie、セッション、運転モード、個人の照合には既存の処理を使う。ログアウト・端末失効・個人の変更・期限切れでは配信を終了し、画面の値と操作権限を消す。書込みと ACK は既存の操作経路で照合する。
2. **初期値と差分**。購読開始時には現行の全量を送り、以後は変更・削除された表示値と警報状態を送る。端末が切り替わっても同じ値を生成する部分は server 内で一度だけ計算する。採取周期は設定可能とし、初期値の案は 200 ms。遅い端末向けに更新を無制限に蓄積しない。欠番、Project の版や Hub の世代の変更、再接続では改めて全量を取得する。警報履歴は間引いた現在値から推定しない。
3. **経路の切替と順序**。ブラウザは表示中のセッションと経路の世代番号を各要求に対応付ける。SSE の初回接続に失敗した場合もポーリングを継続する。接続後に SSE の生存通知が途絶えたら世代を進めて旧購読を取り消し、直ちに全量を取得して 5 秒周期のポーリングに戻る。SSE を再試行する間はポーリングを続ける。両経路に共通する server 側の採取番号を使い、同じ Project 版・Hub 世代で適用済み以上の初回全量を受け取った時点で、経路の世代を進めて SSE に切り替える。どちらの経路でも全量の適用前に同じ対象の採取番号を比較し、適用済みより古ければ破棄して新しい全量を待つ。切替前に開始した要求の応答は両方向とも破棄する。採取番号の比較範囲には server 起動ごとの instanceId を含める。server 再起動で instanceId が変わったら経路世代を進め、旧応答を破棄し、端末とセッションを再照合した後の初回全量を新しい基準にする。Project、Hub、ログインの変更では旧表示を破棄し、新しい対象を照合した全量から再開する。
4. **全断と復旧**。SSE の生存期限が切れ、ポーリングの全量取得も期限内に成功しなければ通信断を表示し、現在値の表示を消して書込みと ACK を無効にする。復旧後は端末とセッションを再照合し、最新の全量と現在の権限を受信してから表示と操作を戻す。
5. **受入**。模擬タグ変更から DOM 更新までが既定設定で 1 秒以内であることを計測する。SSE だけを遮断し、次の変更がポーリングで届くことを確認する。両方向の切替で旧経路の遅延応答と、新経路から返る古い採取番号の全量をそれぞれ与え、新しい値と警報を上書きしないことを確かめる。初回から SSE を拒否した場合にもポーリングが継続することを確認する。全断では通信断の表示と書込み・ACK の無効化、復旧後は再照合に成功した端末だけが最新表示に戻ることを確認する。通信断中に失効した端末でも再試行する。また Hub を動かしたまま SCADA server だけを再起動し、採取番号が小さくなっても再照合後に値と警報が復旧することを確かめる。複数端末で同じタグを購読して、配信周期あたりの表示フレーム生成回数と、未変更時・一部変更時の転送量も記録する。

LEAPS との Project 連携では、[#609](https://github.com/tyaro/temp-scada/issues/609) の[互換方針・保存時の版の照会・変換 CLI](../design/editor/project-compatibility.md)を用意した。正式リリースの互換開始版は Project 0.38.0（2026-12-23 オーナー決定）で、0.37.0 以前は対象外。

[#607 の多言語対応設計案](../design/runtime/project-localization.md)では Banto v14 の固定文言の仕組みと Project の保存文言を扱う。日英のアプリ辞書、Project の原文と任意の訳、旧日本語 Project の読込、端末・個人の表示言語と警報適用版の照合を工程に分けて検討する。

Hub SDK は banto-industrial の `v0.3.0-alpha.13`（`4495208c`）を参照する（2026-12-30。それまでは PR #1543 の統合コミット `8021908a`）。SCADA の Editor は明示的な接続操作でのみキーを発行・再発行し、発行前に公開済みの書込可能なタグにも使えることを表示する。Editor と Runtime の起動時は保存済みキーを照合する。新規発行の互換性が変わるため、配布前に対応する Hub と SCADA を組み合わせ、隔離した旧データからの更新と新規設定を確認する。[上流の段 4 の申し送り](https://github.com/tyaro/banto-industrial/blob/8021908af0ad7b73a0f013c9854aff4f8330987f/docs/hub/hub-access-simplification-design.md#12-段-4-の申し送り)

2026-12-13 I8ap で上流の端末別許可から変更。共通認証に参加した Runtime はサーバー機と有効な登録クライアント全台で、未ログインでも端末名を残して 1 回で ACK できる。[I8aq](i8-service-acceptance.md) で新版の VM と MSI-A13 の双方向の個別消音、復帰後の未ログイン ACK、端末名の履歴照合に合格。[ブラウザ運転端末](../design/runtime/access-policy.md) は本体 Editor のログイン方式の保存と HTTPS の [登録画面と端末セッション](../design/runtime/scada-server-terminal-connection.md#6-ブラウザの端末の違い) を実装。既定は個人ログインで、承認済みブラウザのログインなし全運転操作も選べる。ブラウザで共通認証による個人ログイン、権限表示、Hub の接続状態と警報サーバーの現在警報の閲覧まで実装。本体 Runtime の工程図と Faceplate を ReadOnly でも閲覧できる。機器操作と警報 ACK は別々に認可する。操作可能な場合は Faceplate からの単体操作・設定値変更と機器操作履歴の照会、ACK 可能な場合は監視一覧からの個別 ACK に対応。ACK 履歴は ReadOnly でも参照できる。運用向け TLS 配備と実環境でのブラウザ受入は未完了。編集は対象外。

ブラウザ配備の TLS は server 側まで実装した。広告名 `scada-xxxxxxxx.local` だけに使える専用の認証局を作り、その名前で開いたブラウザにだけ、認証局が署名した証明書を出す。IP アドレスでつなぐ既存の共有端末が照合する指紋は変わらない。Editor の状態の窓に、URL・QR、認証局の証明書の書き出し、作り直しも実装した。次は、別の PC の実ブラウザで名前解決・信頼・操作・ACK 履歴・端末失効を確かめる。認証局の名前の制約が対象のブラウザで効くことと、鍵の置き場の ACL は配備前の受入条件。手順は[ブラウザ運転端末の受入](browser-terminal-acceptance.md)（Windows 11 26H2 の Edge 159 で部 A と部 C の全段が合格。2026-12-17 に受入条件を見直し、server が MSI-A13・端末が KT-J4125 の構成は合格。端末を置くときの確認も 2026-12-17 に合格）。現在の Chromium 試験は一時サーバーの公開鍵を指定しているため、この確認の代わりにはならない。[端末のつなぎ方 §6](../design/runtime/scada-server-terminal-connection.md#運用向け-tlsserver-側2026-12-15)

[I8g の結合試験](i8-acceptance.md) は `scripts/i8-acceptance/run.ps1` で模擬 PLC から共有端末の ACK と履歴までを検証する。2026-12-12 にループバックで合格。I8h は別 PC の試験端末から Wi-Fi 経由で登録・運用ログイン・個人 ACK・履歴の照合まで合格した。I8i・I8j では通信断中の ACK を一覧で無効にし、端末再購読、警報サーバー再起動、Hub 通信復旧を隔離環境で確認した。I8k では実 WebView2 の共有端末と試験サーバーを同一 PC に立て、個人 ACK・履歴・自動再接続を確認した。I8l では一時 DB で定義の適用・競合・引き継ぎを検証した。I8n では同一 Project の警報帯・小札、共有端末と内蔵クライアントの配信一致を確認し、一覧を開き直したときに閉じていた間の履歴を取得するよう修正した。Runtime の暫定 Engine 用の定義通知も監視元に合わせた。I8o は同一 PC の内蔵・共有の両 WebView2 で発報、ブザー停止の独立性、復帰、個人 ACK と履歴を確認した。I8p では MSI-A13 の内蔵画面と KT-J4125 の共有画面を Wi-Fi 経由で接続し、同じ試験が正常終了した。同一 PC で、I8q はトレイ格納中の配信、復元、終了後の共有端末の監視不能表示を確認した。I8r は 2 つの Editor で同じ版から別々に保存し、適用が競合しても先に適用した定義が残ることを確認した。I8s で Windows の終了順序を修正し、確認後に出ていた WebView2 のエラー 1412 は 3 回の再試験で再現しなかった。I8t では同じ Project のまま Hub または警報サーバーの接続が替わったとき、旧履歴の応答を破棄して先頭から照会し直す。I8u は警報サーバー 2 台の切替、旧 ACK・適用の拒否、キーの失効・再発行と手動 ACK に合格した。I8v は共有 Runtime と Editor でログと画面の認証情報を検査し、通信断中の資格破棄を確認した。I8w は内蔵・共有 Runtime で通信断中の切替保留と復旧後の再確認に合格した。I8x では MSI-A13 で通知領域からの復元と試験ブザーの実音を立会いで確認した。I8y は参加設定の指紋・資格の対応とアプリ資格の漏えい検出を隔離試験に追加した。I8z は MSI-A13 で Windows 一時資格の登録・読出し・削除と ACK に合格。I8aa は同じ対話ユーザーの別プロセスで再起動後の運用ログインと資格削除後の拒否を確認した。[I8ab](i8-acceptance.md#i8ab-分離したコンソールでの疎通) は分離した Hub・警報サーバーの応答と SCADA の未発行キー拒否を確認した。[I8ac](i8-hub-preflight.md) で Hub の既定領域の読み取り確認と新規導入前の検査を追加した。I8ad では試験用 VM を起動し、ゲスト向けの配備前検査を追加した。[I8ae](i8-service-acceptance.md#i8ae-ゲストの配備前確認) ではゲストの旧 SCADA プロファイルを退避し、配備前検査に合格した。[I8af](i8-service-acceptance.md#i8af-release-版の作成と-vm-への転送) は通常版 SCADA、管理 UI を含む Hub、昇格ヘルパーと警報サーバーを VM に転送し、アクセス権と全 9 件の SHA-256 を確認した。I8ag は VM の Hub を手動起動のサービスとして登録し、停止状態とアクセス権を確認した。[I8ah](i8-service-acceptance.md#i8ah-ゲストの-hub-初期設定と警報サービス登録) は VM で初期管理者、既定 TLS、発行元を作成し、Hub の起動・ロックダウンと公開情報の一致を確認した。警報サービスは登録時点で停止中。[I8ai](i8-service-acceptance.md#i8ai-試験-vm-の共通認証と個人-ack) は試験 VM 専用の共通認証参加・個人 ACK の手順とプログラムを追加した。[I8aj](i8-service-acceptance.md#i8aj-試験-vm-の結果) で VM の警報サービスを起動し、共通認証参加、保存したキーの再読込、定義適用、発報、個人 ACK、履歴照合、端末失効後の拒否まで合格した。[I8ak](i8-service-acceptance.md#i8ak-通常版-runtime-の埋め込み画面) は通常版で定義の引き継ぎ、組み込みの発報表示・消音・復帰と未登録 ACK の拒否を確認した。I8al で共通認証中の組み込み画面に ACK できる端末を案内するよう修正した。[I8am](i8-service-acceptance.md#i8am-通常版の登録済み共有端末) では I8al 修正前の通常版 2 台で、復帰後に接続した共有端末から個人 ACK、両画面への反映、サーバー履歴の個人 ID・登録端末名の照合まで合格した。I8ao で両端末の同時発報表示・復帰と個人 ID なしの閲覧者 ACK を確認し、一時許可を復元した。I8an で Editor の個人 ACK を管理者と同じ条件に変更し、権限のない運用利用者には ACK の確認者入力を出さないようにした。

## 共通認証 I8（2026-12-12 着手）

上流のローカル版 banto-industrial e1db6098（共通認証 §4.2・§5・§13、警報 §6 #1527）に合わせる。P6b の個人セッションは定義適用に残す。ACK の申告は scada-server が端末登録と利用者を照合して決める。ローカル編集はログイン不要。実環境への鍵配備は別作業。

- I8f は登録済み共有端末の運用ログイン、記録購読の再照合、書込み中継の送信前認可に対応。別 PC の運用画面による受入は未実施。
- I8e は内蔵サーバーの運用時に機器操作と記録管理のデスクトップセッションを Hub へ接続。初回の運用移行手順は従来どおり。
- I8d は公開設定の準備とオフライン照合まで。資格情報を含む配備、管理者のログイン確認と実機受入は別工程。
- I8c で Banto v13 の参加処理、権限一覧の起動時通知、登録端末からの確認者選択を接続。[参加の条件と未確認範囲](../design/runtime/access-policy.md)を参照。上流の未公開 crate は複製せず、Banto の署名付き鍵一覧と既存の TLS 固定を使う。
- I8b はサーバー側で選ぶ。共通認証を組み込んだサーバーでは P6b の個人トークンで ACK できない。接続中の登録端末にだけ SCADA のセッションを交付する。端末登録 ID で明示許可した閲覧者には個人 ID を付けない。401 は警報接続のキー失効。従来の読み取り専用キーで運用中の環境は切替まで P6b。実機での有効化は未実施。
- I8a で操作権限を `scada.equipment.operate` に変更。旧キーの付与は引き継がない。イベントで本人確認済み・SCADA 申告・個人 ID なしを区別する。未識別の過去行から本人を推定しない。

状態: **現在の計画・統合方針**。2026-11-21（日本時間）更新。[文書索引](../README.md)、[実装状況](implementation-status.md)、[操作ガイド](../guides/user-guide.md)、[実装履歴](../history/implementation-history.md)を使い分ける。機能仕様の基準は[統合設計](../design/scada-integrated-design.md)。

## 次の実装順

2026-11-21 の見直し: Issue #306（線の端を面の図形へつなぐ E1〜E4、PR #369〜#373）、#304（警報の色）、#279（正式Runtime mode）、#280（書込みAction）を閉じた。開いている Issue は 12 件。新しく banto-industrial からトレンドの共通部品 `@banto-industrial/trend`（trend-v0.1.0）が提供された（[#359](https://github.com/tyaro/temp-scada/issues/359)）。区間は `{ tMs, min, max }` だけで、データの取得は利用側の `TrendFetch` が持つ。現行の自前 TrendView は区間の min/max を既に持つので寄せやすく、下の段落で後続とした「常時inline chart」の土台にもなる。採るときは D1 と同じく実証（依存の同居・両テーマ・HistoryWorkspace での表示）→ 既存の置き換え → 画面内の常時トレンドの順に分ける。

候補の推奨順（着手はユーザーが選ぶ）: 1 #359 の実証、2 目標に直結する描画の #310（点滅）・#313（インターロック図の記号）、3 #331 D2（dock の載せ替えの本体）、4 操作の後続 #311・#312・#315、5 #305 の別件 #343〜#345、6 C6 の連続運用、7 警報の残課題。以下の段落は各時点の記録である。

2026-11-17 時点で、フロー図目標の段階3の警報（[設計](../design/runtime/alarm-stage3-design.md)§10 の 3-A〜3-E、PR #216〜#229）を完了した。Tauri 実機・実 Hub では 3-C1 の保存操作と 3-C3a の DB 書込み失敗を確認済みで、警報の適用・切替などは未確認、ブザーの音はオーナー確認待ち。同日、警報の後続の[端末設定](../design/runtime/alarm-terminal-settings.md)（保持の上限・読み直しの値・ブザーの音と、その画面、PR #231〜#235）も完了した（Tauri 実機は未確認）。次の候補は、C6 の連続運用とリリース判断（下記）と、上流の書込み契約の成立後の段階3の操作（[差分文書](../design/editor/flow-diagram-gap-2026-11-12.md)§3 の 9）で、順序はユーザーが選ぶ。

2026-11-11時点で実Hub・S7接続のC0〜C5は完了した（[C5受入記録](real-hub-c5-acceptance.md)）。次はC6の連続運用とリリース判断である。C6で実装済みなのはobservation attemptの回収（PR #160）だけで、対象タグ数・周期・運転時間の確定、保存量と台帳上限の評価、実媒体・時計異常・容量不足・復旧・保持の検証、配布・更新・停止手順は残っている。C6の試験・実装・手順書の区切りは[C6計画](real-hub-c6-plan.md)にまとめ、2026-11-17にオーナーが承認した。

C4 native registry adapter（PR #105〜#118、2026-11-06〜07）は、一workflowの各段階を実`RecordingOperationsOwner`へ一回ずつ配送するところまで統合済み。保存済み実handleのObservationと、preflight〜apply〜Observationの同一handle chainでの完走と、受理後notDispatchedの観測（設計§7受入1）、元cancel call（受入3）、複数read retryを追加した。経緯は[実装履歴](../history/implementation-history.md)、現在の契約は[採用設計](../design/runtime/historian-recording-native-registry-adapter.md)と[実装状況](implementation-status.md)を参照する。

| 区分                           | 状態                                                                                                                                                                                                                                                                 |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 基盤（seed・予算kernel・root） | 統合済み。ownerの排他的seed、Admission保存予算kernel、固定scopeのnative root、実`Instant` lease台帳、初回workflowの保持bytes予約                                                                                                                                     |
| 段階配送                       | 統合済み。preflight→AdmissionInspection→pause/join→apply→reconcile、Candidate／Pausedからのdiscard。各段階でlease発行・元Admissionの原子登録・native一回配送・元返信と実handle完了の分離を持ち、元`unknown`は後着証拠で書き換えない                                  |
| adapter内の残り                | 完了（PR #119〜#130）。Observation・cancel・複数read retry・snapshot／subscription・管理側shutdown・認可失効・CallInspectionを実装し、設計§7の受入1〜6を閉じた                                                                                                       |
| 認証・host gate                | 実装済み（PR #131〜#142）。2026-11-07のユーザー判断で認証延期を解除し、[設計](../design/runtime/historian-recording-host-gate.md)に沿って製品hostのsession issuer、epoch生成と永続衝突防止、Tauri endpoint、認証と利用者管理の画面を実装した。運用時の受入はC6で扱う |
| 製品transport・通常App         | 完了（PR #143〜#159、[製品hostの記録ownerと画面接続](../design/runtime/historian-recording-product-owner.md)）。native rootを製品transportで通常Appへ接続し、初回設定（mapping登録・initialIdle開始・fresh SDK解決・明示resume）とWindows実機受入まで実施した        |

2026-11-07のユーザー指示でObservationと同handle chainでの完走、受理後notDispatchedの観測（設計§7の受入1）を先に閉じた。続いてユーザー指示によりcancel（重複・`notSupported`・late結果、設計§7の受入3）を閉じた。続いて複数read retry（設計§7の受入5のread部分）を接続した。続いてsnapshot／subscription（受入6の切断・close後の配送部分）を接続した。続いて管理側shutdown（Draining中の新規受付停止、未配送登録の`cancelled`確定、discardだけによる静止化）を接続した。続いてsession単位の認可失効（失効grantの全入口`Unauthorized`、再発行sessionによる既受理操作の監視継続）を接続した。次は受入1〜6をmock Hub＋一時SQLiteで一貫して通す区切りを進める。2026-11-07に範囲を既存試験との対応で確定し（設計§7）、Rust生成wire DTOの既存TS validator検査を先に追加した。続いてCallInspection、受入4・5の補強を追加し、close後も不変記録の読取照会を続ける範囲を確定して受入1〜6を閉じた。その後、認証・host gateと製品transportも上の表のとおり完了した。

2026-11-05のユーザー指示で[実Hub・S7接続計画](real-hub-connection-plan.md)を採用し、C0〜C3を実施した。SOAK終了待ちは解除済み。その後C4の記録client・native bridgeとC5の実SQLite／History接続も完了し（2026-11-11）、残りはC6の連続運用である。初回読取の成功を運用時の認証・記録・長時間運転の完了とは扱わない。

[Windows実機接続記録](real-hub-c0.md)で既存Hub 0.3.0-alpha.1、REST v1、試運転中のreadキー経路を確認した。Tauri 2の埋込hostでR系の数値・boolとQ系の数値を表示し、実値`0`／`false`、品質・由来、切断・再接続、Project再読込、アプリ再起動まで受け入れた。Q系は一時的な再接続待機後に接続と行時刻更新を確認した。R系安全番地の限定書込みと元値復旧も確認済み。DB由来pushタグの元行`updated_at`は古く、鮮度は未証明。C2のモック製品経路検証も完了した。

記録clientの残りはC4、実SQLite記録・History接続はC5、連続運用はC6へ分ける。prep2d2aはPR #88でworkへ統合済み（`a23ae4c`、push／PR CI各全7ジョブ成功、同head `88d8304` のレビュー指摘なし）。[prep2d2b Observation専用配送台帳](../design/runtime/historian-recording-wire-observation-ledger.md)はPR #101、[local-v2正常返信配送](../design/runtime/historian-recording-wire-local-v2.md)はPR #102、[coordinator-v2詳細設計](../design/runtime/historian-recording-coordinator-v2.md)はPR #103、test-only root実装はPR #104で統合済み。[GUI非依存native registry adapter](../design/runtime/historian-recording-native-registry-adapter.md)の実owner・実時計・認可境界を採用設計として定め、純粋モデルのkernel抽出から一workflowの実native受入へ進み、その後に製品transportを接続する。既存coordinatorへ透過接続せず、初回読取接続の前提にも戻さない。

2026-11-05の進捗: P1／P2／P3a／P4／P5／H1／H2a／H2b1〜4／H2c1〜10／H3a〜d／H4a／H4b1〜2／H4c1〜3はPR #10〜#41で全体CI成功・マージ済み。保存Trendからの明示検索、context v2のnamespaceと全系列照合、alias／色、単一workspaceの寿命とactive Promise一枠を提供する。Astra主設計の[H5 記録計画管理](../design/runtime/historian-recording-plan.md)は設計PR #42がマージ済み。H5aはPR #43でマージ済み（PR／push CI全7job成功）。[H5b1](../design/runtime/historian-recording-plan-ledger.md)としてDB6の永続applied台帳、mapping登録／CAS、再送receipt、予約identity検証とmanaged session gateを実装した。保存成功は記録開始を意味しない。[H5b2](../design/runtime/historian-recording-activation.md)のnative activation／timed session原子bindingと再起動照会も実装した。DBは7へ更新し、旧6を含む移行は行わない。H5b2はPR #46でworkへ統合済み。[H5c1](../design/runtime/historian-managed-recorder.md)で実clock開始点の専用Recorder／Hostを実装した。H5c1とH5c2aはPR #47／#48でworkへ統合済み。H5c2bは正常pause後の一回のmapping／apply管理turnを実装した。H5c2bもPR #49でworkへ統合済み。c2c1でRunning中preflight、明示pause／join、保存した候補の一回適用を単一group supervisorへまとめた。c2c1はPR #50でworkへ統合済み。c2c2で同snapshot診断とcaller提供coherent SDK snapshotに束縛した明示resumeを実装した。c2c2もPR #51でworkへ統合済み。次の[H5d詳細設計](../design/runtime/historian-recording-project.md)を、d1 Project保存契約、d2ローカル編集、d3管理状態の読取表示、d4明示管理操作に分けて採用する。設計PR #52もworkへ統合済み。d1でProject0.37.0の保存・読込と共通検証を実装した。d1はPR #53でworkへ統合済み。d2で希望設定の編集・除去・Undo／Redoを実装した。d2もPR #54でworkへ統合済み。[d3の読取DTO・service境界](../design/runtime/historian-recording-management.md)の設計PR #55を統合した。d3aで共通JSON契約・Rust／TS検証・比較・fixtureを実装した。d3bで任意注入service／有限controller／読取画面を実装した。d3bはPR #57でworkへ統合済み。[d4の明示管理操作](../design/runtime/historian-recording-operations.md)を詳細設計し、d4aで純粋契約・共通検証、d4bで外部ownerを前提とする注入操作serviceと表示を実装した。d4c1で独立receipt読取を実装し、c2で共有native owner・三段階投影まで実装した。独立したdesired JSON契約→永続applied台帳／期待revisionと再送receipt→単一groupのstop／join／apply／activateの順に分ける。計画の永続commit成功と記録のRunningを同一視せず、commit後の起動失敗を旧計画への暗黙rollbackで隠さない。Projectの保存と配布・適用は別操作とする。P3bの[製品transport・接続設定](../design/runtime/transport-boundary.md)と実接続は、上記C0〜C3で条件を確定して進める。認証の再開範囲はC0で確認する。常時inline chart、複数group／queue、自動保持scheduler・信頼時計adapter、暦日timezone、receipt GC・実媒体I/O、正式Runtimeは後続である。

従来の[S7 SOAK中のSCADA読取開発計画](soak-independent-runtime-plan.md)では、固定SDKとモックHubを用いて上流・S7環境を変更せずに開発した。現在の依存はC0で上流の現行契約との差分を確認し、必要な更新は互換性と回帰を検証した版へ固定する。正式運用・上流の共有部品切出しは後続とする。

責務はHub＝現在値／書込み、SCADAサーバ＝警報評価／ACK／常時Action（警報は2026-11-24の上流決定 banto-industrial#725 で別の警報サーバーへ移り、SCADAは表示と確認。下記の上流との差分を参照）、Historian＝時系列記録／保持／検索／History APIと整理した。Historianは初期の同一プロセス同梱を許す論理境界とし、ChronoGazerの保存・検索・Trend資産は要件に適合する部分を共有する。2026-11-01のユーザー追加指示により、不足機能は新設を許容し、後でChronoGazerへ還元する方針とする。採用契約と未決・SOAK後の還元作業はP5の2文書へ記録した。

[SCADA単体開発計画](upstream-independent-plan.md)のI0〜I4・I6は完了し、全体CIの成功を確認済み。I5は現行版を再計測し、I5fの画像Map候補は見送り、I5gで履歴資産集計を限定改善し、全体CI成功を確認した。大図面の読込・操作遅延は残課題であり、性能改善全体の完了とはしない。

| 区分                                | 現在の状態・次の判断                                                                                      | 根拠                                                                       |
| ----------------------------------- | --------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| ローカル作図                        | 比率固定・兄弟内挿入・折返し・単色paintα一括編集を提供                                                    | [I0〜I4](upstream-independent-plan.md#工程と保存区切り)                    |
| タグ参照名の置換                    | 全画面差分・入力保護・明示適用を提供。I6b CI成功                                                          | [I6設計・実画面](../design/equipment/text-reference-replacement-design.md) |
| 大図面の性能                        | I5d／e／f候補は未採用。I5g限定改善・全体CI成功。I5h読込診断で文字寸法・font準備の費用を確認、改善は未実施 | [計測・採否](../performance/mixed-editor-quality.md)                       |
| 接続・配管の初回機能                | I7a〜c・I8a／bは全体CI成功。I8cのInspector接続・解除UIも完了・CI成功                                      | [接続・配管追従の段階設計](../design/editor/connection-follow-design.md)   |
| 共通パネル・入力基盤                | 上流IssueはClosed。追加還元候補を整理し、v6.10.0へ依存更新済み。公開APIの接続・受入は別途計画             | [還元候補・採用境界](../reviews/banto-contribution-candidates.md)          |
| 実Hub／catalog・正式Faceplate・認証 | 実Hub／catalogはC0〜C3、認証契約はC0で確認。正式Faceplate・運用は後続                                     | [保留と再開条件](upstream-independent-plan.md#今は保留するもの)            |

次機能の候補調査は採用・着手完了を意味しない。新しい機能は詳細仕様→基盤→UI→受入の区切りで進める。

## H5dの実装順

[Astra主設計](../design/runtime/historian-recording-project.md)に沿い、まずd1でProject0.37.0のoptional単一`recordingPlan`とH5a共通検証を導入する。TS／Rust／schema／examples／新規作成／既存legacy変換の出力版と契約試験を同じPRで更新する。0.36.0の自動移行は必須にせず、旧版を明示拒否する。d1でこの保存契約を実装し、H5a共通fixtureをProject内部にも適用した。通常Appでの保存・再読込と、不正読込時の旧Project保持を受け入れる。d2で編集UIを追加した。d3でreadonly管理serviceと状態表示、d4bで別の任意注入操作serviceと三段階UIを導入済み。native接続はd4cで段階化する。

d2は原子的な編集・Undo／Redoと入力保護を提供する。原子的commandは元設定の全文を照合し、同計画IDの内容変更に新しいdesired版を要求する。未設定・無効計画・削除を区別し、Project保存をHistorian停止や適用の命令にしない。d3は外部ownerが供給する管理serviceを任意注入して状態だけを読み、d4で登録済みmappingによる明示検査・停止／join・管理turnを接続する。fresh SDK解決・再開とinitialIdle bootstrapは後続capabilityに分ける。各段階の詳細受入を完了してから次へ進み、記録管理の製品transport・実接続はC4で扱う。初回読取はC0〜C3で先に進め、認証の利用可否はC0で確認する。

desired版はProject版・applied版と独立して扱う。Undoや旧ファイルの読込でDBのimmutable制約を回避せず、競合時に黙って採番・再送しない。管理ownerはUIより長く生存し、画面を閉じる・Projectを切り替える操作で記録を停止しない。

## H5d3の契約と実装順

[Astra詳細契約](../design/runtime/historian-recording-management.md)は、Project対象とdeployment/storeのcaller宣言、要求・応答、同snapshotのDB状態と別時点のHost観測、厳密なJSON予算と安全なerror分類を定める。ネイティブの管理型をそのままブラウザ公開した既存APIとは扱わない。

d3aの共通DTO／schema／Rust・TS validator／比較／fixtureを実装した。受理447・H5aネスト139・比較18・全文request9の共有期待値を両言語とbrowserで確認する。d3bでApp常設の有限controllerと通常Appの読取表示へ接続した。通常起動はservice未接続で、テストだけが同realmのserviceを注入する。[d4詳細設計](../design/runtime/historian-recording-operations.md)で操作capability・receipt・不確定commit表示を分離し、d4aの共通純粋契約とd4bの操作境界を実装した。native接続はd4cで進める。sourceのAbort非協力や閉じる／再open／Project・service交換でも、物理読取一枠をPromise終了まで保持する。表示だけでwriter・recorder・保持jobやlatchを変更しない。管理操作はd4、記録用の正式transportと実接続はC4で扱う。

## H5d4の明示操作と実装順

[Astra詳細契約](../design/runtime/historian-recording-operations.md)に従い、最初は登録済みmappingを使う単一desired applyに絞る。preflight、元RecordingRunの明示pause／join、同じ候補のapplyを別の操作にし、Replay／拒否では記録を停止しない。initialIdle bootstrap・新mapping登録・fresh SDK解決／resumeは別capabilityとして後続へ分ける。

d4aで版付きの操作・結果照会DTO／validator・全文一致と共有fixtureを実装した。受理925・一致102・H5aネスト695・d3 target447を共通検証する。d4bで外部ownerと有限monitorを持つ注入service・通常App操作UIと手動結果照会をtest-only providerで受け入れた。[c1の独立receipt読取](../design/runtime/historian-recording-receipt-reader.md)を実装した。[c2の共有native owner](../design/runtime/historian-recording-native-owner.md)をAstra設計に沿ってRust libraryへ実装した。共有owner・受理前registry・三段階操作と結果投影を一貫して受け入れた。c2はPR #63でworkへ統合済み（`7a6eca5`、PR／push CIとも全7job成功）。[c3の同owner内reconciliation詳細設計](../design/runtime/historian-recording-owner-reconciliation.md)に沿い、c1 readと元applyの物理完了根拠を統合した。c3設計はPR #64で統合済み（`cd6257a`）。native read handle・同reader loan／join・結果統合をRustへ実装した。c3はPR #65でworkへ統合済み（`658bb5b`、PR／push CIとも全7job成功）。次は[c4の非同期bridge境界](../design/runtime/historian-recording-bridge-boundary.md)に従い、c4aの共通admission契約／pure検証、c4bの非同期monitor／UI、製品hostの選定とP3b条件を満たしたc4c以降のnative接続へ分ける。設計PR #66はworkへ統合済み（`eef9316`）。c4aで五つの独立JSON root、Rust／TS owned検証、最大返信容量と共有fixtureを実装した。c4aはPR #67でworkへ統合済み（`1370d4c`、PR／push CIとも全7job成功）。[c4bの詳細設計](../design/runtime/historian-recording-async-monitor.md)で常設monitor／UIの非同期admission・所有・復帰手順を定めた。設計PR #68はworkへマージ済み（`e23bea9`、PR／push CIとも全7job成功）。外部root-owned coordinatorとtest-only portを使うUIを実装し、同期／非同期のmode固定、受付不明からの明示照会、物理call枠と結果の分離、旧対象の監視継続を受け入れる。次はc4c前の実lease／frame／cancel wireと製品hostの詳細設計・再開条件の確認である。Rust ownerへの実接続はまだ行っていない。各詳細境界を実装前にAstraと設計・レビューし、既存supervisorへ接続する。d3のread serviceをmutation操作へ拡張解釈しない。画面やProjectを離れても受理済み操作は元ownerに帰属し、結果不明を未実行やrollbackに変換しない。

d4aのpure DTO検証、d4bの操作service・monitor／UIとclientのreceipt／latch保持は実装済み。d4c1のHistoryReaderは元apply全文に照合した実receiptを同snapshotで読む。c2でnative owner・registry・三段階操作と物理join後の結果確定まで提供する。c3で同ownerの結果照会も統合した。JSへの接続は後続へ残す。この記録操作の工程ではProject0.37.0・DB7・H1・固定SDK／Banto／依存を維持する。記録の実配送はC4、検証用DBへの実記録はC5で受け入れ、初回読取はC0〜C3で先に進める。

## H5d4c4c接続前のwire・host設計

c4b実装は[PR #69](https://github.com/tyaro/temp-scada/pull/69)でworkへ統合済み（`2643726`、PR／push CIとも全7job成功、最終headの再レビューに追加指摘なし）。[Astraのwire・host詳細設計](../design/runtime/historian-recording-wire-host.md)で、native期限lease、元callの完了観測、取消ack、完全frameと再接続handshake、有限registryの所有・容量を具体化する。c4c-prep1で新wire v1の純粋契約を実装した。実native接続は後続とする。

採用済み構成はSCADA server coreを独立ライブラリとし、最初のhostをアプリへ埋め込むhost 1である。Tauri等のshell、実配送、接続設定とBantoの最新認証契約はP3b再開時に確定する。headless／Windowsサービスは後続hostとし、共有サービス接続失敗から別coreを自動起動しない。

c4c-prep1の純粋wire JSON契約14root・Rust／TS validator・共通fixture・最大返信容量の検証を実装した。設計PR #70はworkへ統合済み（`e0ab72b`、PR／push CI全7job成功、同headレビュー指摘なし）。既存c4aの五rootとc4bのlocal port、Project0.37.0／DB7／H1／SDK／Banto・依存版は維持する。記録用の実registry adapter・native配送はC4でhost／P3bの条件を満たして接続し、C5では検証用DBを使う。初回読取hostはC0〜C3で進め、認証の再開範囲はC0で確認する。

## H5d4c4c-prep2の状態モデル

[Astraの詳細設計](../design/runtime/historian-recording-registry-model.md)に沿い、prep2aの仮想lease・受付台帳・元call終端照会をRustの単一ownerモデルへ実装した。55シナリオで同一要求・期限・受付不明・late proof・容量とread独立枠を検証し、TS／browserは既存JSON契約への適合だけを検証する。prep1のPR #71はworkへ統合済み（`bbc5359`、PR／push CI全7job成功、同headレビュー指摘なし）。

[prep2b1の詳細設計](../design/runtime/historian-recording-registry-observation-model.md)に沿い、model-bound handle、不変completionとread-only結果観測を実装した。prep2aのPR #72はworkへ統合済み（`d1ba233`、PR／push CI全7job成功、同headレビュー指摘なし）。[prep2b2の取消設計](../design/runtime/historian-recording-registry-cancel-model.md)に沿い、模擬通知の高々一回性・不変ack・元call照会も実装した。prep2b1のPR #73はworkへ統合済み（`fb7bf08`、PR／push CI全7job成功、同headレビュー指摘なし）。[prep2b3のsnapshot・購読モデル](../design/runtime/historian-recording-registry-subscription-model.md)に沿い、完全snapshot／原子的attach・不変返信／最新一件slot／detach・再接続も実装した。prep2b2のPR #74はworkへ統合済み（`3c2c87b`、PR／push CI全7job成功、同headレビュー指摘なし）。prep2b3のPR #76もworkへ統合済み（`0ffde65`、PR／push CI全7job成功、同headレビュー指摘なし）。[workflow予約・段階進行のAstra設計](../design/runtime/historian-recording-registry-workflow-model.md)を採用した。実装はprep2b4aの単一候補の予約・段階進行、b4bの正常終端後の次workflowへ分ける。4admission／2caller operationと将来lease・bytes・投影・revisionを一括予約し、applyの確定未受理後も初回discardを守る。現行固定容量の単純4倍はmutation6MiBに収まらないため、既知要求に基づく保持上界へ置き換える。独立reconciliation ID台帳もb4aで両modeへ追加し、read admissionと原子登録する。設計PR #77はworkへ統合済み（`84b325b`、PR／push CI全7job成功、同headレビュー指摘なし）。prep2b4aとして、要求由来の保持上界、初回4stage escrow、private workflow ticket、明示段階進行とread ID原子登録を実装した。prep2b4aのPR #78はworkへ統合済み（`238d82c`、PR／push CI全7job成功、同headレビュー指摘なし）。[b4bのAstra設計](../design/runtime/historian-recording-registry-workflow-renewal.md)で、正常終端した現在ticket・同run資格宣言と全静止gateに基づく明示更新を定めた。旧record・ID・bytes／projection／revisionを保持し、古いticketから分岐しない。設計PR #79はworkへ統合済み（`0f00a77`、PR／push CI全7job成功、同headレビュー指摘なし）。b4bの純粋モデルへ有限履歴台帳と明示更新、sticky CleanJoined、current apply限定の新readを実装した。prep2b4bのPR #80はworkへ統合済み（`64efdee`、PR／push CI全7job成功、同headレビュー指摘なし）。[prep2b5のAstra設計](../design/runtime/historian-recording-registry-global-budget.md)で、複数scopeの全体16MiB・購読32枠を登録時に先取りするdomainを定めた。既存RegistryModelの遷移を再利用し、resource／ownerRefを別principalやepochで複製せず、closeで容量・未知証拠を消さない。設計PR #81はworkへ統合済み（`d55cbf3`、PR／push CI全7job成功、head `6837461` のレビュー指摘なし）。prep2b5aでdomainの全量予約・opaque ticket・借用facade・共通仮想時計とsealを純粋Rustへ実装した。既存289シナリオを単独／domain両経路で実行し、scope間の境界14件と型の持ち出し禁止2件を追加した。prep2b5aのPR #82はworkへ統合済み（`cc2bed9`、PR／push CI全7job成功、同headレビュー指摘なし）。[prep2cのAstra設計](../design/runtime/historian-recording-wire-receiver.md)で、固定scope・世代ticket・ACK前slot・revision履歴を持つ純粋TS receiverを定めた。設計PR #83はworkへ統合済み（`7400ab2`、PR／push CI全7job成功、同headレビュー指摘なし）。採用設計に沿い、通常Appへ接続しないreceiverと共有59シナリオを実装した。元ACKの保存と原子的snapshot昇格、世代を跨ぐ有限履歴、再入guardを検証する。prep2cのPR #84はworkへ統合済み（`cec4ab0`、PR／push CI全7job成功、head `8454f0b` のレビュー指摘なし）。[prep2dのAstra設計](../design/runtime/historian-recording-wire-client-boundary.md)で、表示専用projectionと元Attach／Control terminal読取をprep2d1、他の元call配送とlocal操作契約の改版を後続へ分ける。設計PR #85はworkへ統合済み（`16cf2e3`、PR／push CI全7job成功、head `5f92c76` のレビュー指摘なし）。prep2d1の3取得method・内部表示helperと19追加シナリオを実装した。prep2d1のPR #86はworkへ統合済み（`c572081`、PR／push CI全7job成功、head `18c9d00` のレビュー指摘なし）。[prep2d2aのAstra設計](../design/runtime/historian-recording-wire-delivery-ledger.md)で、Lease／Admission／AdmissionInspection／Cancelの不変元callとCallInspectionの回収を一工程に閉じる。Attach／Controlはd1へ残し、Observationの進行はd2bへ分離する。設計PR #87はworkへ統合済み（`a3dd209`、PR／push CI全7job成功、head `19f3169` のレビュー指摘なし）。prep2d2aの純粋台帳・四元call・明示CallInspection・61共通シナリオを実装した。初回probeのcreditとQ/R/I予約、二段階保存と旧結果不変を維持する。prep2d2bのObservation専用経路は実Hub・S7接続計画のC4で詳細設計する。直近はC0〜C3の読取接続を優先する。通常Appへの適用は別工程とする。未知低revisionのresync、protocol／capacityの停止と既知証拠を保持し、現local portへの投影契約改訂・製品client接続は別工程とする。prep2aのAccepted／未確定recordから新mutationを解禁する前に、予約と正常completionの根拠を閉じる。実adapter・hostへの接続はP3b条件を満たす別工程とし、モデルの成功を認証・実Hub／S7・本番運用の受入へ置き換えない。

## H5c2の実装順

[Astra主設計](../design/runtime/historian-recording-supervisor.md)に沿い、c2aの停止前read-only preflight、c2bの正常pause後の一回の管理turn、c2cのpreflight／stop／join／fresh SDK解決／明示resumeの順に分割する。c2aはworkのH5b2にだけ依存し、[PR #47](https://github.com/tyaro/temp-scada/pull/47)のmanaged Recorder／Host開始とは独立に実装・受入できる。PR #47と#48はworkへ統合済み（6c26ea6）。同workの全体CIも成功した。

c2aは既存HistoryReaderから保存済みmappingに対するapplyとmapping登録の候補を検査する。Candidateは予約や停止許可ではなく、既知receiptのReplayでは停止しない。mapping登録とapplyは別commitで、登録後にapplyへ失敗してもmapping成功を黙って戻さない。通常App／Project編集・配布はH5dへ分け、記録の製品接続・transportはC4〜C5で扱う。認証の利用可否はC0で確認する。

c2bは同じHostが正常join後のwriterを保持し、元RecordingRunと管理操作tokenを照合する。一回のnative書込と結果joinを分け、mapping／apply各最新成功receiptを元run/token付きで保持する。native errorは回復要求をstickyにし、記録再開・次の管理turn・保持操作を停止する。新規Hostの初回設定は既存SqliteStore API、異常時の回復はjoin後の明示照会／必要な再openで扱う。c2c1のsupervisorが元run・session・owned候補を検査ticketへ結び付け、明示pause/joinした同じ要求だけを一回適用する。Replay/errorでは止めず、新しい運転の開始前に未消費候補の明示破棄を要求する。c2c2は現在applied/mapping・直近activation・保持状態を同snapshotで読み、latchを解除せず診断する。callerが提供したcoherent SDK snapshotから全系列のpinsを検証し、opaque ticketで新session/epochの明示resumeへつなぐ。異常ownerの自動修復・接続設定/認証・実取得時刻の証明は追加しない。

## Core v1と後続工程

S0／S1のDesign Domain・正式Project layout・型／参照整合性・revision／contentHashを固め、S2の編集を接続する。S3は共有SDKによる実Hub接続・Quality・再接続、S4は正式directory／ZIPとimport previewを整える。Equipment／Symbol・Tag Browser・基本Actionとmode分離を段階追加する。

**S9b（scada-server core＋host 1）はCore v1のserver基盤**。v1.1のAlarm・常時Event／Action・History／Trend・recorder・Windowsサービス化をその上に追加する。v1.1のAlarmは、#725の決定で「警報サーバーへのつなぎ」（表示・ACKの要求・端末のブザー・定義を配る操作）になる。

S9b の続き（2026-12-08 ユーザーの決定、未実装）: [scada-server と端末のつなぎ方](../design/runtime/scada-server-terminal-connection.md) §7 の順に、読取りの中継 → 見つける仕組み → 承認の画面 → ブラウザの端末を小さな PR で進める。

上流スナップショットとの差分（2026-12-02 記録）: 上流 scada-design §11.6・§21 S10 は Alarm Engine の host を SCADA server core としているが、2026-11-24 のオーナー決定（#725）で運転の警報は別の警報サーバーが持つ。2026-12-02 に承認された細部（発生元の値・定義の持ち主・ACK の認可・端末の音・記録計の印）は[影響の洗い出し](../reviews/alarm-server-decision-impact-2026-11-25.md)§4a。2026-12-09 のオーナー決定で、長期の履歴の「ChronoGazer の役目」はヒストリアンの部品（`crates/banto-historian`、ChronoGazer と後で SCADA Host が組み込む）の役目と読み替えた（同 §1a）。スナップショットは編集しない。Design DomainはCore v1、Design APIのREST／OpenAPI公開は後続。現行のローカル読取プレビューを正式Runtimeの完成とはしない。

### Core v1の残り（2026-11-19、上流草案との比較）

上流草案（[scada-design](../upstream/industrial/scada-design.md)、2026-10-01版）と現状を比べると、作図・Historian・Alarmは先行した一方、Core v1の中心が残っている。依存の順に並べる。Issueは着手するものだけ、PR 1本の大きさで立てる。

| 順  | 残り                                                                      | 上流草案 | 前提                | Issue                                                                     |
| --- | ------------------------------------------------------------------------- | -------- | ------------------- | ------------------------------------------------------------------------- |
| 1   | 正式Runtime modeとcapability分離                                          | §18      | なし                | [#279](https://github.com/tyaro/temp-scada/issues/279)（2026-11-20 完了） |
| 2   | 書込みActionとexecution record                                            | §10・§16 | 1                   | [#280](https://github.com/tyaro/temp-scada/issues/280)（2026-11-20 完了） |
| 3   | 保存世代の契約（working／保存世代の分離、external-modified）と正式package | §4.3・§5 | なし                | 後で                                                                      |
| 4   | 式と宣言的mappingによる動的表示                                           | §9.5     | なし                | 後で                                                                      |
| 5   | 正式Faceplate                                                             | §7.4     | 2（操作を含むため） | 後で                                                                      |
| 6   | Design Domain（共通mutation／validation）                                 | §19.2    | 3                   | 後で                                                                      |

## 作成支援・プラント運用の追加検討（2026-10-20・日本時間）

[追加検討資料](../design/proposals/scada-authoring-plant-operations-proposal.md)と[機器作成の詳細提案](../design/proposals/equipment-authoring-detail-proposal.md)は、採用候補・未決事項・後続機能の根拠。文書の存在だけで実装済み・着手指示と扱わない。提供段階は統合設計、現在の機能は実装状況に従う。

## 参照元

- repository: https://github.com/tyaro/banto-industrial
- 設計スナップショットの固定commit: `c4a61bc08ddf6d03fa56974bf1fcad08d12cbb5a`
- SDKの固定commit（P1）: `33410f6d25d36559c5ce81375e243eb6f3e85038`（`v0.3.0-alpha.1`）
- [SCADA設計](../upstream/industrial/scada-design.md)、[上流索引](../upstream/industrial/README.md)、[Hub SDK](../upstream/industrial/banto-tagclient-design.md)、[実装時の注意](../upstream/industrial/implementation-checklist.md)

上流との差分（2026-11-12、A7）: スナップショットの[Hub運用ガイド](../upstream/industrial/banto-hub-operations.md) §17 のタグ CSV の列表は `stringEncoding`・`comment` が無く古い。上流 `origin/HEAD`（`de80f76c`）の `apps/banto-hub/src/lib/banto/tagCsv.ts` の `TAG_CSV_COLUMNS` は 19 列（`connection,group,name,address,dataType,stringLength,stringEncoding,unit,decimals,rawLo,rawHi,engLo,engHi,enabled,writable,tagKind,expression,retain,comment`）で、取込みはヘッダの厳密一致（`comment` の無い 18 列も受理）。SCADA の Hub 登録用 CSV（`hub-tag-csv.ts`）は 19 列に合わせた。上流の列が変わったら同モジュールと試験を更新する。2027-01-01: 上流 main（alpha.13 の次、未公開）は `writable` を除いた 18 列だけを受ける。書き出すときに Hub の版を選べるようにした。受入の台本（`scripts/browser-acceptance`・`hub-publication-acceptance.mjs`・`i8-acceptance`）の `defaultWritable` とタグの `writable` は、Hub の版を上げるときに直す。

上流との差分（2026-11-20、#284）: スナップショットは運転操作の書込み契約（banto-industrial #1177・#1201・#1202、2026-11-18〜19）より前の版で、書込みの記述が古い。現在の依存の rev `6a08efbb` の上流の文書（[SDK設計](https://github.com/tyaro/banto-industrial/blob/6a08efbb76b50e6094f88f6dc91c46b8c4a8ecc3/docs/crates/banto-tagclient-design.md)・[Hub設計](https://github.com/tyaro/banto-industrial/blob/6a08efbb76b50e6094f88f6dc91c46b8c4a8ecc3/docs/hub/tag-server-design.md)・[運用ガイド](https://github.com/tyaro/banto-industrial/blob/6a08efbb76b50e6094f88f6dc91c46b8c4a8ecc3/docs/hub/banto-hub-operations.md)）と比べた差分は次のとおり。写しは取り直さず、ここに記録する。

- [Hub SDK](../upstream/industrial/banto-tagclient-design.md) §4: 写しの `write_tag(external_name, value) -> Result<()>` は古い。上流は `write_tag(external_name, value: RequestedValue, options: WriteOptions) -> Result<WriteReceipt>`（§4.4）。`RequestedValue::Text(String)` が増えて `Copy` が外れた。`WriteOptions` は `correlation_id`（1〜64文字の `[A-Za-z0-9._:-]`）と `on_behalf_of`（1〜128文字、制御文字不可）を送信前に検証し、合わなければ `InvalidWriteOptions` で何も送らない。`WriteReceipt` は `audit_id()` と `correlation_id()` を持つ。
- 同 §4.4 のエラーの分類: 403 `key_tripped` は `KeyTripped`（ほかの 403 は `WriteForbidden`）、503 `writes_disabled`・`collection_not_running` は `WriteUnavailable`、502 `write_failed` は `WriteRejected`、502 `write_uncertain`・知らない 502、500 `internal`・知らない 500、503 のうち `writes_disabled`・`collection_not_running` 以外（コードが無い・読めないものを含む）、504 ほかの 5xx、送信後のタイムアウト・応答の途中の切断は `WriteUncertain`。自動の再試行はしない。
- [Hub 設計](../upstream/industrial/tag-server-design.md): 写しに §6.6「SCADA の運転操作の書込み契約」（2026-11-18 オーナー決定）が無い。監査は log-before-write で、監査が `uncertain` の書込みは 502 `write_uncertain` で返す。
- [Hub運用ガイド](../upstream/industrial/banto-hub-operations.md): 写しに「SCADA の端末に読み用と書き用の 2 本のキーを発行する」の節と、`/api/v1/status` の `capabilities` の `write_contract_v1` による書込み契約の判定の記述が無い。

SCADA 側の追従は済んでいる（段階3の操作 O2b・O2c と #316。書込みは `operation_write.rs` が `WriteOptions` に実行記録の id と操作者を渡し `audit_id` を記録に残す、`WriteUncertain` は「結果不明」で再送しない、`KeyTripped` は端末の書込みを `stopped` にして購読は続ける、書き用キーは keyring の別項目、`write_contract_v1` が無ければ `hub_unsupported`）。上流の書込みの記述を引くときは写しでなく上の rev の上流を読む。

上流との差分（2026-12-09、#480）: スナップショットの[Hub運用ガイド](../upstream/industrial/banto-hub-operations.md)は認証まわりが古い。写しは編集せず、ここに記録する。上流 main（`docs/hub/banto-hub-operations.md` §1・§3・§19）では、(1) 同じ PC のローカル管理モードは旧「試運転モード」の改名（2026-12-03、上流 #1389）で、`POST /api/auth/grant/localAdmin`・`GET /api/local-admin/status` を使い、旧 URL `/api/commissioning/status`・`/api/auth/grant/commissioning` の別名は無い。(2) `BANTO_ALLOW_SETUP`・`POST /api/auth/setup` は 2026-11-25 に撤去され、最初の管理者は `create-admin` で作る。temp-scada のコードは旧 URL を呼んでいない（`apps`・`crates` の `.rs`・`.ts`・`.svelte` を `commissioning` で検索すると、scada-server 自身のフェーズ名 `commissioning` だけで、上流の URL・環境変数は無い）。`docs/project/real-hub-c0.md` など日付付きの記録は書き換えない。警報サーバーとの認証の比較は[アクセス方針](../design/runtime/access-policy.md)。

`docs/upstream/industrial`は出典付きの参照スナップショットであり編集しない。上流の「実装済み」はIndustrial側の状態。monorepoへ戻す配置方針を維持し、独立開発を一時的な例外とする。

## 外部の参考実装の取り扱い

`https://github.com/tyaro/ems-apps`は操作感・情報構成の参考に限り、画面・コード・画像等を取り込まない。SCADAはこの設計に沿って独立実装する。

## 共有部品の扱い

Banto v7.10.0を使い、汎用機能の共通化は上流へ還元する。SCADAはPLCへ直接接続せず、Hubを外部サービスとして利用する。ドライバ・式評価を複製しない。`banto-tagclient`は固定commit依存で利用済み。`banto-expr`は式機能を導入するときに動作確認済みcommitへ固定する。

v6.10.0ではフォーム入力の内部ID・既定背景とグリッドのセルエラー表示が変わる。現行SCADAは`@banto/forms`と`@banto/grid-svelte`を直接利用していないため、これらの移行作業は発生しない。`@banto/theme/css`の下線型入力は既存フォームにopt-inで適用し、旧CSSとの競合、明暗、操作回帰を画面で確認する。上流の[移行注意](https://github.com/tyaro/banto/blob/v6.10.0/CHANGELOG.md#6100---2026-11-05)を採用時に照合する。

[SCADA Issue #75の採用判断](../reviews/banto-contribution-candidates.md#banto-495の共通uiをscadaへ採用する判断issue-75)では、既存フォームの入力欄・select・検索欄へthemeの新UIを適用する。適用／取消・IME・Undoの処理は維持し、switch・共通フォーム・編集gridは必要な画面が決まった時点で別に評価する。Hub読取のC2失敗経路も継続する。

Banto v6.9.0への依存更新では公開APIの必須移行はなく、既存の `optimizeDeps.exclude` を維持する。Menu #427／#430の上流修正を受け、依存更新後の別工程で局所adapterを撤去した。可用高・内部scroll・フォーカス・Esc・resize・狭幅の受入は[Menu仕様](../design/editor/designer-menu-viewport.md)に従う。PR #9レビュー修正ではMenuGroupだけをcontextKeyで再生成し、Menu／triggerとfocus復帰先を保持する。修正後のブラウザ受入はChromium 156とChrome 155で関連13spec・76件が成功した。200px幅の左端−4pxは撤去後の既知制約として上流報告候補に残す。認証・Host・新しい共通APIの採用は含めない。

PR #9の残課題（2026-10-23・日本時間）は、Chromium 148のcontext menu即closeと過去の4並列画像比較差分の原因調査（ともに原因未特定）、floatingのorigin消失時に常設メニューへ戻すfallback経路のE2E追加、200px幅の左はみ出し（x=−4／幅204px）のBantoへの報告（Issue未起票）。[検証結果と残課題](../history/implementation-history.md#menu-review-phase-b)を参照する。

SCADAはBanto v7.10.0で先行し、参照スナップショットのIndustrialはv6.7.0のまま。統合時にこの版差を照合する。寸法トークンは今回は採用せず、採用前に既存の`--banto-*`参照（レビュー時点で約58ファイル）との重複・移行範囲を整理する。

認証はIndustrial側の修正中につき延期。ローカル編集はログイン不要。運用時のユーザー管理必須と、再起動後の読取監視の要望は[運用・ログイン方針](../design/runtime/access-policy.md)を維持する。リリース前の旧Project互換性を必須とせず、変更後のTS／Rust／schema／サンプル／検証を揃える。

## Designer の dock 載せ替え（D0、2026-11-20・日本時間）

Banto v7.9.0 の `@banto/dock-svelte`（`ThreePaneDock`、パネルの中身を作り直さずに移す `persistent`、変更前の確認 `beforePanelChange`）で、Designer の自前の左右パネル・浮動パネルを置き換えられるかを評価し、「条件付きで可能」とした。以前に置き換えを止めた理由（パネルを動かすとフォームが作り直され、適用前の入力が消える）への上流の答えは揃った。ただし [Banto dock との比較](../reviews/banto-dock-comparison.md)の受入（実フォーム1枚で、動かしても入力が保たれることを示す）はまだ行っていない。

ユーザーの判断（2026-11-20）:

| 項目       | 判断                                                                                                                                                                                   |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 着手の時期 | 今は記録だけ。`App.svelte` のリファクタ（[リファクタリング実行計画](../engineering/maintenance-refactoring-plan.md)）の後に着手する                                                    |
| 見た目     | 上流の見た目でよい。足りない点は必要に応じて Banto に Issue を立てて対応を求める（SCADA 側で上書きしない）                                                                             |
| 配置の保存 | 明示保存をやめ、自動保存に変える（新しい設定キー1つへ `layoutSnapshot()` を保存し、旧キー `scada.designer.inspector-placement`・`sidebar-placement`・`panel-widths` は読まずに捨てる） |
| 左3タブ    | D2（枠の載せ替え）で別々のパネルに分ける                                                                                                                                               |

段階（着手時に PR を小さく分ける）:

- D1: `@banto/dock-svelte` を依存に足し、実フォーム1枚を `persistent` でドッキング・浮動・タブ・隠す・狭い表示に通して、DOM が同じまま・dirty の保持・IME を確かめる。入力済みの正しい値だけでなく、確定前の数値の文字列と日本語の変換中の文字も残るかを見る（#329 のオーナー注記）。製品画面は変えない。満たせなければ止めて自前を維持する。
- D2: `<main>` の内側を `ThreePaneDock` に替え、左3タブを別パネルにする。キャンバスの寸法の測定を中央の中へ移し、パネルのセレクタに頼る e2e を直す。`main.ts` の `mount(App, …)` の形は変えない。
- D3: 配置の自動保存、「標準に戻す」・「表示」メニュー。`panel-widths.ts` を外す。
- D4: 浮動・再ドッキングを解禁し、自前の `floating-panel*`・`FloatingPanelHeader`・`inspector-layout.ts` と placement の設定キーを消す。作図ジェスチャとの排他、部品パレットからの DnD、倍率の中心の受入。✕で隠す（フォームを保つ）のと、明示的な `closePanel`（フォームを捨てる）は別の挙動なので、後者を使うなら確認と取消を受入に含める（#329 のオーナー注記）。
- D5（任意）: 参照パネルを下の追加パネルへ。設計は[タグ参照パネルを dock の左のタブにする](../design/editor/reference-panel-dock-design.md)（2026-12-03。ユーザーの判断で下ではなく左のタブにした）。
  - D5a の結果（2026-12-03・日本時間）: タグ参照を左のタブの組の 4 つ目（追加パネル `references`）にした。表示の状態は左のパネルの 1 つ（`designer-dock`、既定は隠す）で、状態行のボタン・表示メニュー「タグ参照を隠す／表示」・Project の入口が切り替える。プレビューの間は隠し、戻ると元に出す。作業画面の間は隠さない（dock から隠すと、出し直すときに上流が既定の位置へ戻すため。#423 レビュー）。作業画面の間もアプリがプロパティを隠すので、キャンバスへ戻るときは保存した編集の配置を入れ直し（表のタブは今のまま）、作業画面の間は組み替え（移動・浮かせる・ピン・畳む・幅のドラッグ）の口を止める（戻ると消える操作を許さない。「パネルの幅を標準に戻す」はキャンバスへ戻ってから当てる）。D5 より前の保存配置はタグ参照を左の組へ足して読む（`withReferencesPane`。壊れた値は既定へ戻す）。自前の高さの調整（`PanelResizeHandle`・`panel-height.ts`・設定キー・「タグ参照パネルの高さを標準に戻す」）と中の「タグ参照一覧を隠す」ボタンを消した。左の既定の幅は 4 つのタブの題名が省略されないよう 260px → 360px（Chromium で 350px がちょうど）。左の幅では一覧の表を「外部名・接続状態」と使用箇所の 2 行に組み直す。e2e は `e2e/dock-references.spec.ts`。

Runtime 窓は対象外（並べ替えるパネルが無い）。警報・トレンドを常設パネルにする v1.1 の段階で、`arrange={false}` と管理者が整えた配置として再検討する。

### D1 の結果（2026-11-21・日本時間）

`@banto/dock-svelte`（v7.9.0）を依存に足し、開発用のページ `apps/banto-scada/probes/dock.html` で `ThreePaneDock` の右パネルへ実フォーム「図形の文字」（`ShapeLabel`、`drafts.track` つき）を `persistent` で入れた。製品画面は変えていない。試験は `e2e/dock-probe.spec.ts` で、通常の 3 件と、下の不合格（#763）を今の挙動のまま再現する 1 件に分けた（3 回の繰り返しで 12 件すべて合格）。**D1 は不合格 1 件を残しており、合格ではない。**

| 観点                | 結果                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 同じ DOM            | 浮かせる・戻す・左とタブにまとめる・裏のタブ・既定に戻す・隠す／表示・狭い表示（端の帯から引き出す）・タイトルバーのドラッグで浮かせる、のどれでも同じ form 要素のまま。右パネルについて聞かれた変更はすべて `remount: false`                                                                                                                                                                                                                                                                                               |
| 未適用の入力・dirty | 改行つきの日本語の文言、数値の欄の `12.` が残り、dirty は 1 のまま。組み替えの後も「文字を適用」で submit が 1 回発火する（実証のページは submit を数えるだけで、Project へは適用しない）                                                                                                                                                                                                                                                                                                                                   |
| フォーカス          | 組み替えの後、元の欄へ戻る（タイトルバーをポインタで掴んだときは外れたまま）                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| IME                 | 変換中（CDP の `Input.imeSetComposition` による合成）に浮かせる依頼を出すと、変換の確定まで保留され、確定後に適用される。変換中の文字は消えず、変換中・確定後とも submit は発火しない。実機でも同じ（下記）                                                                                                                                                                                                                                                                                                                 |
| **数値の欄の blur** | **不合格**。フォーカスが数値の欄にあるまま、そのパネル自身を浮かせる・戻す・タブにまとめる・既定に戻すと、Svelte が古い受け皿を消すときに欄が一度文書から外れて `blur` が出る（dock はその後にフォーカスを戻す）。SCADA の数値の欄は blur で確定するので、確定前の文字列が submit される。外周へ移す・ほかのパネルを動かす場合は出なかった。試験では、浮動化・同じ DOM・入力・フォーカスを通常どおり確かめたうえで、submit が 1 回発火することをそのまま確かめている（上流が直って 0 回になると落ちるので、そのときに直す） |

判断の材料:

- 原因は上流の `persistent` の移し方（`appendChild` で、古い受け皿が先に消える）。Chromium 133 以降の `Element.moveBefore` は、フォーカスを保ったまま blur を出さずに移せる（この端末の Playwright の Chromium 156・WebView2 157 で確認）。上流で受け皿が消える前に `moveBefore` で預かりへ移せば直る見込み。2026-11-21 に [Banto #763](https://github.com/tyaro/banto/issues/763) へ起票した。
- SCADA 側で避けるなら、組み替えの間だけ数値の欄の blur の確定を止める必要がある（`blur` で確定する欄はフォームごとにあり、D2 の前に共通の口が要る）。
- 実機（2026-11-21）: Tauri の開発ビルド（WebView2 157）を `--remote-debugging-port` で起動し、実証ページへ移して確かめた。Windows の日本語入力（computer use でローマ字を 1 キーずつ送る。IME のオンは `WM_IME_CONTROL` で外から切り替えた）で「てんけん」を変換中に浮かせる依頼を出すと、変換中は配置も文字も変わらず、変換して確定（「点検」）した後に適用された。同じ form のまま、dirty 1・submit の発火 0 回・フォーカスは文言の欄。ただし確定の後の適用で、文言の欄に `blur` → `focus` が 1 回出た（#763 と同じ現象。文言の欄は blur で確定しないので影響なし）。数値の欄に `12.` を入れてフォーカスを置いたまま戻すと、WebView2 でも `blur` が出て submit が 1 回発火した（#763 を実機で再現）。
- スクロール位置の保持は試していない。使った日本語入力は 1 種類だけ（後のオーナーの確認で ATOK）。

D2 に進むかは、上の不合格を上流で直すか SCADA 側で避けるかを決めてから判断する。

### D1 の再判定（Banto v7.10.0・2026-11-21・日本時間）

Banto v7.10.0 で #763 が直った（`persistent` の pane を組み替える直前に、フォーカスのある中身を `Element.moveBefore` で host の中の待避場所へ移し、新しい受け皿へも `moveBefore` で移す）。依存を v7.10.0 へ上げ、`e2e/dock-probe.spec.ts` の 4 件目を「数値の欄にフォーカスがあるまま、浮かせる・戻す・左とタブにまとめる・既定に戻すを通しても submit の発火が 0 回で、フォーカスは数値の欄に残る」に改めた。Playwright の Chromium で 4 件すべて合格した。**D1 は `moveBefore` のある環境（Playwright の Chromium と実機の WebView2 157）で合格とする。**

- 実機の WebView2 でも確かめ直した（2026-11-21）。前回と同じ手順で、Tauri の開発ビルド（WebView2 157、`Element.moveBefore` あり）を `--remote-debugging-port` で起動して実証ページへ移し、v7.10.0 の dock が読み込まれていること（`.persistent-transit` がある）を確かめてから試した。
  - 数値の欄に `12.` を入れてフォーカスを置いたまま、浮かせる・戻す・左とタブにまとめる・既定に戻すを順に行った。どれも `applied` で、同じ form・dirty 1・submit の発火 0 回・フォーカスは数値の欄のまま、`blur` も `focus` も出なかった。その後に Tab で離れると、今までどおり `blur` で submit が 1 回発火した。
  - 実際の日本語入力（computer use でローマ字を 1 キーずつ送る。IME のオンは `WM_IME_CONTROL` で外から切り替えた）を ATOK と Microsoft IME の 2 種類で試した（オーナーが入力方式を切り替えた）。どちらも、「ポンプ」の後に「てんけん」を変換中に浮かせる依頼を出すと、変換中は配置も文字も変わらず（submit 0 回）、変換して確定（「点検」）した後に `applied` になった。同じ form・dirty 1・submit 0 回・フォーカスは文言の欄、値は「ポンプ点検」。v7.9.0 で確定の後に出ていた文言の欄の `blur` → `focus` は出なかった。
  - Microsoft IME では予測の候補の窓が出た状態で依頼を出したが、結果は ATOK と同じだった。v7.9.0 のときの実機確認で使ったのも ATOK だった（オーナーの確認）。
- `moveBefore` の無い環境（古い WebView2）では、今までどおり blur が出てからフォーカスが戻る。上流はその blur を見分ける `isDockRearranging(node)` を公開した（組み替えの直前からフォーカスを戻し終えるまで `true`）。D2 で製品のフォームを載せるときは、blur で確定する欄の確定の前にこれを見る共通の口を作る（どちらの環境でも害は無い）。実証のページは製品のフォームをそのまま使うので、ここでは入れていない。古い WebView2 を支える場合、守る対象は `ShapeLabel` と通常の Inspector の両方で、組み替えでは確定せず、Tab で離れたときは今までどおり 1 回確定することも確かめる。
- スクロール位置は残らない（2026-11-21、Playwright の Chromium、窓の高さ 360〜420 でフォームがはみ出す状態）。
  - 浮かせる・戻す・左とタブにまとめる・既定に戻すのどれでも、組み替えの後のスクロール位置は 0 に戻った。スクロールしているのは dock が持つ pane の本体（`.body`）で、組み替えのたびに作り直される。
  - 中身の側（`.inspector`）を `overflow: auto` にしても、同じ要素のまま 0 に戻った。数値の欄にフォーカスを置いて `moveBefore` で移る場合も同じだった。
  - タブにまとめた状態で裏に回して表へ戻すと、組み替えでなくても 0 に戻った（同じ要素のまま）。
  - 実機の WebView2 では測っていない（DOM の作り直しと非表示によるものなので、同じになる見込み）。
  - D1 の観点（DOM・確定前の値・dirty・IME）には入れていないので、合格の判定は変えない。2026-11-21 に [Banto #768](https://github.com/tyaro/banto/issues/768) へ起票した。D2 で Inspector が長くなる前に、上流の対応を待つか SCADA 側で控えて戻すかを決める。
- D2 の条件（D1 合格）はこれで満たす。D2 の着手はユーザーが選ぶ。

### D2 の結果（2026-11-21・日本時間）

Designer の `<main>` の内側を `ThreePaneDock` に替えた（入口は [code-map の「Designer の枠」](../engineering/code-map.md#designer-の枠331-d22026-11-21)）。`main.ts` の `mount(App, …)` の形と `__TAURI_INTERNALS__` の分岐は変えていない。

- 配置: 中央 = 画面プレビュー（キャンバス・作業画面・参照パネル・StatusRow。参照パネルの下パネル化は D5 なので中央に残す）。右 = Inspector。左3タブ（Project・レイヤー・部品）は dock の別々のパネル（`left`・`layers`・`parts`）にし、最初は左の区画に dock のタブとしてまとめて Project を表にする。どの pane も `persistent`（✕は hide で中身を保つ）。キャンバスの寸法の測定（`use:measureWorkspace`・`measuredStackHeight`）は中央の中へ移した。自前の tablist（`DesignerSidebar.svelte`）は消した。
- 表示・非表示: 「左パネルを隠す／表示」「プロパティを隠す／表示」「補助パネルをすべて…」・ショートカット・部品パレットへの移動は、`controllers/designer-dock.svelte.ts` を通して dock の `setVisible` へ渡す 1 つの状態にした。dock の ✕ で隠したときは、編集中ならアプリの状態（左3つの表示・`showInspector`）へ写す。「左パネル」は左3つのまとめ（どれか 1 つでも出ていれば表示中）。まとめて隠して戻すと、前に表だったタブを表に戻す。依頼は pane ごとに新しいものが勝つ: 承認待ちの「左パネルを隠す」の間に「表示」を出すと、見た目が同じでも最新の希望を dock へ伝えて古い依頼を `stale` にし、古い一括の依頼は各 await の後に残りの pane を隠さずに打ち切る（#378 レビュー、`designer-dock.svelte.test.ts`）。各パネルの表示とは別に「左で何を表に出すか」の最新の意図を番号つきで持ち、古い一括の表示が終わっても、後から明示した「部品」などの表のタブ（狭い表示では引き出し）を奪わない（#378 再レビュー）。狭い表示の引き出しは別に、どれを開いておくかの最新の明示の意図（左のパネルを出す・Inspector を開く）を番号つきで持ち、古い一括の表示が残りの pane を出して上流が引き出しを左へ切り替えても、終わったときに後から開いた Inspector の引き出しを開き直す（#378 再レビュー）。「標準レイアウトに戻す」は既定の配置に置き換え、表のタブ・入力を保つ。
- モード・幅: プレビューでは Project だけを出し、全画面プレビューでは左も隠す（今の挙動のまま）。Inspector は編集モードだけ。狭い幅は dock の狭い表示（`narrowBreakpoint` 1099px。今までの 1100px 未満と同じ）で、左右は端の帯から引き出す（今までの縦に積む表示から変わった）。dock の狭い表示は左右の pane だけを帯に置くので、出しているレイヤー・部品は SCADA 側で左端の帯へ並べ直す（引き出しは閉じたまま）。狭い表示への切り替えで木から外れたレイヤー・部品は利用者の非表示として数えないが、帯の pane の ✕ は非表示の希望として残し、広い表示へ戻って dock が控えの配置を戻しても隠し直す（左3つとも閉じれば「左パネル」も非表示）。画面名・図形の名前の変更（F2）・タグ参照からのジャンプ・未保存のフォームへの戻り・「プロパティを表示」は、Inspector が帯にあるだけなら引き出しを開いてから欄へフォーカスする（#378 レビュー・再レビュー）。未保存のフォームへの戻りは、dock の依頼が保留されても引き出しを開き終わるまで検証（`reportValidity`）・フォーカスを待つ。どの幅でも画面の高さに収め（`#app` を 100dvh）、中央がスクロールする。
- 幅: 分割の幅は dock の divider が持つ。保存した幅（`panel-widths.ts`）は最初の配置の `leftWidth`/`rightWidth` にだけ使い、divider で変えた幅は保存しない。左右の `PanelResizeHandle` は外した（参照パネルの高さのハンドルは残す）。dock の分割は比率なので、窓の幅が変わったときは左右の区画の px を保つように比率を直す（`keepDesignerPaneWidths`。今までの固定幅と同じ見え方）。「パネルの幅を標準に戻す」は配置を変えずに根の分割の比率だけを既定の px へ戻す。divider の操作の間はキャンバスの表示の中心を保つ（`preparePanelResize`）。
- **浮動は D2〜D4 のあいだ止める**（2026-11-21 ユーザー決定）: dock は全 pane で `undock: false`（浮かせない・別ウィンドウにしない）。自前の浮動の入口（表示メニューの「…を浮動にする」・配置の保存と復元、Inspector と左の見出しの配置メニュー）は出さない。コード（`floating-*`・`FloatingPanelHeader`・`inspector-layout.ts`・placement の設定キー）は残し、**D4 で dock の浮動を解禁するときに消す**。ドッキング中の移動・タブ・divider・隠す／表示はできる。ピン（自動で隠す）も D4 まで出さない（`autoHide: false`）。
- blur の保護: `lib/designer/dock-focus.ts` の `isRearrangingBlur`（dock の `isDockRearranging` を見る）を `ShapeLabel` の文字サイズと Inspector の数値の欄の blur の確定の前に置いた。`moveBefore` の無い WebView2 の組み替えと、どの環境でも狭い表示へ切り替えて Inspector が帯へ移るときの blur では確定しない。Tab で離れたときは今までどおり 1 回確定する（`e2e/dock-frame.spec.ts` で `moveBefore` を消した場合と有る場合の両方を確かめる）。
- 見た目は上流のまま（2026-11-20 の判断）。左の 3 つのタブはそれぞれに「パネルの操作」と ✕ を持つので、既定の幅 240px ではタブの帯が詰まって横にスクロールする。必要なら Banto に Issue を立てる（未起票）。
- 狭い表示の制約: 広い表示で Inspector の中のタグの選択の窓を開いたまま 1100px 未満へ狭めると、Inspector が帯へ移るので窓も隠れる（閉じてから帯の Inspector で開き直せる）。左のタブの組の本体はタブを切り替えても同じ要素で、レイヤーのドラッグの自動スクロールはスクロールする祖先をその都度探す（`layer-drag.ts`）。dock の分割の大きさは端数の px になるので、キャンバスの中心・倍率の e2e は半 px〜1px の差を許すようにした。
- 配置の保存はしない（D3）。既存の placement の設定キーにも触れていない。
- スクロール位置が組み替えで先頭に戻る件（[Banto #768](https://github.com/tyaro/banto/issues/768)）は上流で修正済み・未リリース（v7.10.0 には無い）。**次の Banto で入る**ので、D2 では対処していない。
- e2e: パネルのセレクタに頼る spec を直した（`panel-visibility`・`layout-reset`・`panel-widths` を dock の pane・divider・帯に合わせ、`panel-widths` は divider の操作・幅の標準化・最初の幅に書き直した）。浮動を試す `inspector-floating`・`sidebar-floating` は D4 まで `test.skip`（理由を spec に書いた）。新しく `e2e/dock-frame.spec.ts`。

残り（受け渡し）:

- D3: 配置の自動保存（`layoutSnapshot()` を新しい設定キー 1 つへ）、「標準に戻す」・「表示」メニュー（`viewMenuItems`）、`panel-widths.ts` と旧キー `panel-widths` の撤去。D2 の「標準レイアウトに戻す」は `restoreLayout` で既定の配置へ置き換えるだけで、`resetLayout`（`ThreePaneDock` の既定はレイヤー・部品を外周に置く）は使っていない。
- D4: 浮動・再ドッキングの解禁（`undock`・`autoHide` を戻す）、自前の `floating-panel*`・`FloatingPanelHeader`・`inspector-layout.ts`・placement の設定キーの撤去、飛ばした浮動の spec の置き換え。

### D3a の結果（2026-12-02・日本時間）

D3 を 2 つに分けた。D3a は配置の自動保存と幅の扱い、D3b は「表示」メニュー（`viewMenuItems`）。

- 自動保存: dock の `onLayoutCommit`（banto#791）が知らせる `layoutSnapshot()` を、新しい設定キー `scada.designer.dock-layout` へ保存する（アプリの他の UI の好みと同じ `createSavedSetting` の枠。起動時に先読みして `initialLayout` に使う）。上流の `createDockLayoutStore` は使っていない: その既定は dock 自身の既定（`threePaneDockLayout`、左3つのタブの組が無い）へ戻すので、Designer の既定（`designerDockLayout`）と合わない。保存値が使えない（dock の照らし合わせで `default`）ときは、`usableDesignerLayout` で見分けて Designer の既定で始める。
- 保存するのは編集モードの利用者の組み替えだけ。プレビュー・全画面プレビューでアプリが pane を隠した確定と、アプリ自身の表示・非表示の依頼の途中の確定は保存しない（dock は隠した pane の場所を覚えないので、保存すると編集の配置が失われる）。編集へ入るたび（起動もプレビューから始まる）に、保存した編集の配置を `restoreLayout` で入れ直し（表のタブも保存値に従う）、各 pane の表示はアプリの状態へ合わせる（#417 レビュー）。
- 幅: 左右は上流の `sideWidthUnit="px"`（banto#892）で px を保つ。窓の幅に合わせて比率を直す `keepDesignerPaneWidths` と、補助パネルを戻したときの換算は撤去した。`panel-widths.ts` と旧キー `panel-widths` も撤去した（読まない。リリース前なので移行しない）。左の既定の幅は 240px → 260px（Banto v9.1.1 で表のタブが ⋯・✕ に幅を取られて「レ…」まで縮んだ件。260px では 3 つのどれが表でも題名が省略されない。`dock-d2-leftovers-2026-11-26.md` §1）。設計（`frontend-ux-design.md`・`designer-ui-revision.md`）の 240px も直した。
- 「パネルの幅を標準に戻す」は、今の配置の幅だけを既定の px にした配置を `restoreLayout` で入れる（復元は `onLayoutCommit` に知らされないので、入ったらアプリが保存する）。「標準レイアウトに戻す」は保存値を `null`（既定）へ戻す。狭い表示の間に選んだときは、比率を測る幅が無いので、左右の px は広い表示へ戻ってから当てる。
- D2 の「標準レイアウトに戻す」の divider 取消の応急処置（`arrange` を一瞬 false）は撤去した。`restoreLayout`（`replaceLayout`）が、聞く前に進行中の操作を取り消す（banto#796）。
- e2e: `panel-widths` を、自動保存と再読込での復元・壊れた保存値と旧キーで既定に戻る・窓の幅を変えても左右の px を保つ、に書き直した。`layout-reset` は旧キーの代わりに新しいキーを見る。

残り: D3b（「表示」メニューに pane ごとの表示の項目。`viewMenuItems` を使うか、`designer-dock` の依頼の順序を保つ形で足すか）、D4。

### D3b の結果（2026-12-03・日本時間）

- 「表示」メニューの「左パネルを隠す／表示」の後に、左の 3 つ（プロジェクト・レイヤー・部品）を 1 つずつ出す・隠す項目を足した（編集モードだけ。プロパティは既存の「プロパティを隠す／表示」）。dock の ✕ で隠した pane もここから戻せる。
- 上流の `viewMenuItems` は使っていない: 項目の選択が dock の `choose` を直接呼び、「標準に戻す」が dock 自身の既定（`resetLayout`）へ戻すので、`designer-dock` の依頼の順序（pane ごとに新しい依頼が勝つ・表のタブの意図）と Designer の既定の配置（`restoreLayout`）を通らない。代わりに `designer-dock` に `setLeftPane`（出すときは `showLeftPane`、隠すときはその pane だけを `pushLeft`）と `isLeftPaneShown` を足した。古い一括の表示を待つ間に出した個別の非表示が勝つ（`designer-dock.svelte.test.ts`）。
- 出すとそのパネルが表のタブになり、フォーカスが移る。隠すとフォーカスは常設メニューへ。個別の切り替えは「補助パネルをすべて隠す」の一時的な一括非表示を終える（ほかの個別の切り替えと同じ）。「補助パネルをすべて隠す」は左の 3 つの個別の表示も控え、「補助パネルを元の表示に戻す」は個別に隠していたものを隠したままにする（#418 レビュー。「左パネルを表示」は 3 つとも戻す）。3 つとも隠すと「左パネル」も非表示になり、「左パネルを表示」で 3 つとも戻る。
- `showLeftPane` は狭い表示では引き出しも開くようにした（端の帯にあるだけでは中身が見えない。部品パレットへの移動も同じ）。後から別の引き出しを明示に開いていれば奪わない。狭い表示で帯にある pane は「表示中」なので、項目は「…を隠す」になる（帯のタブで引き出す）。
- e2e: `panel-visibility.spec.ts` に、個別の切り替え・✕ で隠した pane の復帰・3 つとも隠したときの「左パネル」と、狭い表示で隠した pane を出すと引き出しが開くことを足した。

残り: D4。

### D4a の結果（2026-12-03・日本時間）

D4 を 2 つに分けた。D4a は D2 から入口を閉じていた自前の浮動の撤去、D4b は dock の浮動・ピンの解禁と浮動の e2e の書き直し。

- 撤去: `floating-panel-layout.ts`・`inspector-layout.ts`（と単体試験）、`controllers/floating-panel.svelte.ts`・`floating-inspector.svelte.ts`・`floating-sidebar.svelte.ts`、`FloatingPanelHeader.svelte`。Inspector の `layout`・`onclose` の口と浮動の CSS、表示メニューの浮動の項目の型、App の `measureWorkspace`（浮動の上端を測るだけだった）・`menuBlocked` の浮動の操作中の判定も外した。
- 設定キー `scada.designer.inspector-placement`・`scada.designer.sidebar-placement` は読まない（リリース前なので移行しない）。
- 見た目と操作は変わらない（入口は D2 から出していない）。

残り: D4b。

### D4b の結果（2026-12-03・日本時間）

- dock の能力を `undock: true`・`autoHide: true` にした（左右・レイヤー・部品。中央は dock が固定する）。パネルの操作（⋯）から浮かせる・元の場所に戻す・端や隣へドッキング、ピンを外して端の帯へ自動で隠すことができる。別ウィンドウ（`onPopOut`）は渡さないので出ない（Tauri の複数ウィンドウは扱わない）。
- 浮かせた配置は上流の `layoutSnapshot()` に入るので、D3a の自動保存のまま再読込・プレビューの往復でも浮いたまま戻る。表示メニューの隠す／表示でも浮いたまま。ピンを外して帯にある pane は「表示中」として扱う（項目は「…を隠す」。狭い表示の帯と同じ）。帯に入れたまま隠して表示すると、dock は木へ戻す（隠した pane の場所を覚えない上流の仕様）。
- 制約（上流の仕様）: 保存した配置を入れ直すと（編集へ入るたび・再読込・狭い表示への切り替え）、浮かせた pane の「浮かせる前の場所」を忘れる（`forgetHomes`）。その後は「元の場所に戻す」が出ないので、「右端にドッキング」などで戻す。編集へ入るたびに入れ直すのは D3a の決定（プレビューで隠した pane の場所を dock が覚えないため）。必要なら上流へ求める。
- 修正: 広い表示でピンを外して帯に入れた左のパネルを、狭い表示への切り替えで利用者の非表示と数えていた（`designer-dock` の帯の判定が狭い表示の帯とピンの帯を区別していなかった）。帯の判定を狭い表示の帯だけにし、広い表示へ戻ってピンの帯に戻ったものも「控えの配置から戻った」と数える。
- e2e: 新しく `e2e/dock-floating.spec.ts`（Inspector を浮かせる・元の場所に戻す・プレビューの往復・隠す／表示で入力を保つ・再読込でも浮いたまま・端へのドッキング、左の組のピンを外して狭い表示と広い表示を往復しても帯に 3 つ並ぶ）。`dock-frame.spec.ts` の「浮動は止める」の確認は別ウィンドウが無いことだけにした。

- 旧方式の撮影スクリプト `scripts/capture-inspector-floating.mjs`・`capture-sidebar-floating.mjs` は削除し、`inspector-floating-design.md`・`sidebar-floating-design.md` は旧方式の記録と明記した（#419 レビューの引き継ぎ）。

残り: D5（参照パネルの下パネル化）。

### dock-probe の撤去（2026-12-03・日本時間）

D1 の開発用ページ（`apps/banto-scada/probes/dock.html`・`src/probes/dock/`）と `e2e/dock-probe.spec.ts` を消した。確かめていたことは製品画面の e2e が受け持つ。

| dock-probe の確認                                      | 製品画面での確認                                                                                                                                                                   |
| ------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 組み替えても同じフォームと未適用の入力が残る           | `dock-floating.spec.ts`（Inspector を浮かせて隠す／表示しても画面名の未適用の入力が残る）                                                                                          |
| タイトルバーのドラッグで浮かせても入力が残る           | `dock-frame.spec.ts`（タイトルバーのドラッグで左の外周へ移しても数値の欄が残る）                                                                                                   |
| IME の変換中の組み替えで変換中の文字が消えない         | `dock-floating.spec.ts` に移した。変換中は dock がタイトルバーのドラッグを始めず、確定後のドラッグで入力とフォーカスが残る                                                         |
| 組み替えの blur で submit しない（#763、`moveBefore`） | `dock-frame.spec.ts`（Inspector の X と、図形の文字の文字サイズ〔dock-probe と同じ `ShapeLabel` の欄〕。`moveBefore` の有無の両方。組み替えの blur では確定せず、Tab で 1 回確定） |

dock-probe は dock の API（`float`）で変換中に浮かせると保留される上流の挙動も見ていた。製品画面には API を呼ぶ入口が無いので、この保留は上流の試験に任せる。

## #359 トレンド共通部品の実証（2026-11-21・日本時間）

banto-industrial の `@banto-industrial/trend`（`trend-v0.1.0`、Issue [#359](https://github.com/tyaro/temp-scada/issues/359)）を依存に足し、開発用のページ `apps/banto-scada/probes/trend.html` で `TrendChart` を描いた。データは模擬の source が H1 の minmax の応答を作り（表示範囲は H1 の 1 回の問い合わせの上限 1 時間に収め、区間の数は整数にする。1 時間を超えて見せるときの問い合わせの分割は別に決める）、`parseHistoryContract` で契約どおりか確かめてから `lib/history/trend-adapter.ts` で部品の区間へ写し、部品の `createRangeLoader` で読み直す。製品画面（`TrendView.svelte`・HistoryWorkspace）は変えていない。試験は `trend-adapter.test.ts`（H1 の共通 fixture を含む 24 件）と `e2e/trend-probe.spec.ts`（Playwright の Chromium で 5 件合格。初期の 1 時間からの縮小と、端数の出る拡大の繰り返しを含む）。

| 観点             | 結果                                                                                                                                                                            |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 依存             | 合格。`@banto/charts` v7.8.0 は部品の下に別に入り、v7.10.0 の Banto のパッケージと重ならない。ソース配布なので `optimizeDeps.exclude` に足した。型検査は 0 error                |
| H1 からの変換    | 合格。minmax の区間は `fromMs` → `tMs`、幅は応答の最大の幅（H1 は範囲を整数で割るので 1ms ずれる）。gap・mixedSegment は欠測で線が切れる。raw は min = max の区間、bool は 0／1 |
| 描画（両テーマ） | 合格。2 本のアナログ（左右の軸）、bit の帯（`bitStyle: "band"` のとき。既定は段の線）、管理線、凡例が出て、色はテーマのトークンで解決される                                     |
| 表示範囲の操作   | 合格。Ctrl＋ホイールで拡大すると `onRangeChange` → 読み直しで、要求の区間の数は描画域の横幅（`binCount`）                                                                       |

判断の材料:

- 変換で落ちるもの: segment の切れ目（identity の変化）、品質と理由、coverage の帯、`partial` と `complete` の区別、件数。現行の `TrendView` はこれらを描くので、置き換える前に扱いを決める。部品の `bands`（`core/bands.ts`）はペンの**縦軸の値域**を全時間幅に塗る型で、coverage の時間区間や segment の時刻の境界は渡せない。候補は、利用側で時刻の軸に重ね描く（部品の描画域の位置を得る口が要る）か、時刻の区間の帯を上流（banto-industrial）へ求めるか。
- 管理線を越えた区間の色（例 `var(--banto-warning)`）が 2 本目のペンの色（`--banto-chart-2`）とほぼ同じ橙で、両テーマとも見分けにくい。管理線の色を変えるか、上流へ伝える。
- 時刻の軸は端末の地方時で出る（実証では 08:00〜09:00 = UTC 23:00〜00:00）。現行の履歴の入力は UTC を明示するので、置き換えるときに表示の時刻の扱いを揃える。
- 実機の WebView2 と画面内の常時トレンド（ハイブリッド、リングバッファ + 履歴）は試していない。

2026-11-21 のユーザーの選択で (1) を実施した（全部を部品へ。設計は [historian-history-presentation.md の置き換えの節](../design/runtime/historian-history-presentation.md#共通部品への置き換え3592026-11-21日本時間)。上流へ [banto-industrial#1272](https://github.com/tyaro/banto-industrial/issues/1272)（ペンの色）と [#1273](https://github.com/tyaro/banto-industrial/issues/1273)（時刻の区間の帯）を起票）。次の区切りの候補: (1) HistoryWorkspace の `TrendView` を部品へ置き換える（上の落ちるものの扱いを先に決める）、(2) 画面に置くトレンドの部品（`TrendPainting`）を Runtime で常時の線にする（Hub の購読 → `liveAppend`、履歴 → `hybridData`）。順はユーザーが選ぶ。

(1) は #376 で済んだ。(2) の設計を [画面に置いたトレンドの常時表示](../design/runtime/historian-live-trend.md) に書いた（2026-11-21。設計だけで未実装）。2026-11-21 にオーナーがペンと Hub タグの自動の対応づけを許可したので、ペンの `seriesId` から host の適用済みの記録の対応（member の `externalName`）を引く方式を採り、記録計画の 2 文書の禁止を表示の対応づけに限って改めた。ライブは読取Host ではなく Recorder が記録のために観測した値（時刻は履歴と同じ `sampleTimeMs`、間隔は記録周期）を host から配送する（#377 のオーナーのレビューで時刻の正本を揃えた）。同時に動かす配置は 4、系列は 8、系列のライブのサンプルはハード上限 80,000、保持は窓を常に覆う。常時表示の問い合わせは全配置で active 1 の round robin で、HistoryWorkspace の明示の検索を優先する（App 全体で合計 2）。区切り: L1 host のライブの対応 → L2 Recorder の観測のライブの配送 → L3 画面側の需要・予算・scheduler（L1 と並べてよい）→ L4 Runtime の `TrendPainting` → L5 Editor の運転表示・Popup・埋め込み → L6 実機。

## 戻す手順

- `apps/banto-scada`／`crates/scada-*`と固有サンプル・テストを元の配置へ移す。
- 共有crateの`git + rev`をIndustrial workspaceの`path`参照に変更する。SCADAの数値往復に必要なserde_jsonの`float_roundtrip`設定を保持する。
- frontend／Rust workspace・依存・lockfileを統合する。一時repoのルート設定で上流設定全体を置換しない。
- Industrialのpath-aware CI・frontend／E2E対象へSCADAを追加し、影響したHub・共有crateの回帰も確認する。
- 独立開発の決定と出典commit以降の上流差分をレビューして設計へ反映する。

## 過去のリンクからの案内

実施記録は[実装履歴](../history/implementation-history.md)へ集約した。以下は既存の外部リンク用の入口。新しいリンクは移動先を直接参照する。

<details>
<summary>従来の見出しと移動先</summary>

| 従来の項目                                                                                                                                                            | 移動先                                                                                      |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| <a id="現在の実装状況2026-10-20日本時間"></a><a id="implementation-status"></a>現在の実装状況（2026-10-20・日本時間）                                                 | [記録／現在情報](implementation-status.md)                                                  |
| <a id="配置画像トリミングの保存描画操作2026-10-20日本時間"></a><a id="image-crop-progress"></a>配置画像トリミングの保存・描画・操作（2026-10-20・日本時間）           | [記録／現在情報](../history/implementation-history.md#image-crop-progress)                  |
| <a id="配置画像トリミングの計算基盤2026-10-20日本時間"></a><a id="image-crop-foundation-progress"></a>配置画像トリミングの計算基盤（2026-10-20・日本時間）            | [記録／現在情報](../history/implementation-history.md#image-crop-foundation-progress)       |
| <a id="配置画像の差し替え2026-10-20日本時間"></a><a id="image-replacement-progress"></a>配置画像の差し替え（2026-10-20・日本時間）                                    | [記録／現在情報](../history/implementation-history.md#image-replacement-progress)           |
| <a id="ブラウザ全画面での表示確認2026-10-20日本時間"></a><a id="preview-fullscreen-progress"></a>ブラウザ全画面での表示確認（2026-10-20・日本時間）                   | [記録／現在情報](../history/implementation-history.md#preview-fullscreen-progress)          |
| <a id="プレビュー専用の画面内popup2026-10-20日本時間"></a><a id="preview-popup-progress"></a>プレビュー専用の画面内Popup（2026-10-20・日本時間）                      | [記録／現在情報](../history/implementation-history.md#preview-popup-progress)               |
| <a id="画面内popupの計算基礎2026-10-20日本時間"></a>画面内Popupの計算基礎（2026-10-20・日本時間）                                                                     | [記録／現在情報](../history/implementation-history.md#history-007)                          |
| <a id="別画面の埋込表示2026-10-20日本時間"></a><a id="screen-view-progress"></a>別画面の埋込表示（2026-10-20・日本時間）                                              | [記録／現在情報](../history/implementation-history.md#screen-view-progress)                 |
| <a id="埋込viewに向けた共通描画の分離2026-10-20日本時間"></a>埋込Viewに向けた共通描画の分離（2026-10-20・日本時間）                                                   | [記録／現在情報](../history/implementation-history.md#history-009)                          |
| <a id="埋込viewの参照計算基礎2026-10-20日本時間"></a><a id="screen-reference-foundation-progress"></a>埋込Viewの参照計算基礎（2026-10-20・日本時間）                  | [記録／現在情報](../history/implementation-history.md#screen-reference-foundation-progress) |
| <a id="繰返しパターンの編集保存2026-10-20日本時間"></a><a id="pattern-paint-progress"></a>繰返しパターンの編集・保存（2026-10-20・日本時間）                          | [記録／現在情報](../history/implementation-history.md#pattern-paint-progress)               |
| <a id="繰返しパターンのタイル計算2026-10-20日本時間"></a><a id="pattern-foundation-progress"></a>繰返しパターンのタイル計算（2026-10-20・日本時間）                   | [記録／現在情報](../history/implementation-history.md#pattern-foundation-progress)          |
| <a id="2色線形グラデーション2026-10-20日本時間"></a><a id="linear-gradient-progress"></a>2色線形グラデーション（2026-10-20・日本時間）                                | [記録／現在情報](../history/implementation-history.md#linear-gradient-progress)             |
| <a id="線形グラデーションの計算基礎2026-10-20日本時間"></a><a id="linear-gradient-foundation-progress"></a>線形グラデーションの計算基礎（2026-10-20・日本時間）       | [記録／現在情報](../history/implementation-history.md#linear-gradient-foundation-progress)  |
| <a id="原本を含む図形clipboard2026-10-20日本時間"></a><a id="asset-clipboard-progress"></a>原本を含む図形clipboard（2026-10-20・日本時間）                            | [記録／現在情報](../history/implementation-history.md#asset-clipboard-progress)             |
| <a id="os画像の貼り付け2026-10-20日本時間"></a><a id="image-paste-progress"></a>OS画像の貼り付け（2026-10-20・日本時間）                                              | [記録／現在情報](../history/implementation-history.md#image-paste-progress)                 |
| <a id="画面上のimage配置2026-10-20日本時間"></a><a id="image-placement-progress"></a>画面上のImage配置（2026-10-20・日本時間）                                        | [記録／現在情報](../history/implementation-history.md#image-placement-progress)             |
| <a id="背景画像と画像同梱の最小package2026-10-20日本時間"></a><a id="background-image-progress"></a>背景画像と画像同梱の最小package（2026-10-20・日本時間）           | [記録／現在情報](../history/implementation-history.md#background-image-progress)            |
| <a id="不変画像storeの基礎2026-10-20日本時間"></a><a id="image-assets-foundation-progress"></a>不変画像Storeの基礎（2026-10-20・日本時間）                            | [記録／現在情報](../history/implementation-history.md#image-assets-foundation-progress)     |
| <a id="単色と枠線のα2026-10-20日本時間"></a><a id="color-alpha-progress"></a>単色と枠線のα（2026-10-20・日本時間）                                                    | [記録／現在情報](../history/implementation-history.md#color-alpha-progress)                 |
| <a id="配置全体の不透明度2026-10-20日本時間"></a><a id="opacity-progress"></a>配置全体の不透明度（2026-10-20・日本時間）                                              | [記録／現在情報](../history/implementation-history.md#opacity-progress)                     |
| <a id="実線破線点線2026-10-20日本時間"></a><a id="line-style-progress"></a>実線・破線・点線（2026-10-20・日本時間）                                                   | [記録／現在情報](../history/implementation-history.md#line-style-progress)                  |
| <a id="追加要望の用語確認を反映2026-10-20日本時間"></a>追加要望の用語確認を反映（2026-10-20・日本時間）                                                               | [記録／現在情報](../history/implementation-history.md#history-023)                          |
| <a id="画像描画表現運用画面の追加検討2026-10-19同日後続"></a><a id="graphics-runtime-extension-review"></a>画像・描画表現・運用画面の追加検討（2026-10-19・同日後続） | [記録／現在情報](../history/implementation-history.md#graphics-runtime-extension-review)    |
| <a id="フォルダー自身のドラッグによる親変更2026-10-19同日後続"></a><a id="folder-drag-progress"></a>フォルダー自身のドラッグによる親変更（2026-10-19・同日後続）      | [記録／現在情報](../history/implementation-history.md#folder-drag-progress)                 |
| <a id="textの書式と枠内表示2026-10-19同日後続"></a><a id="text-style-progress"></a>Textの書式と枠内表示（2026-10-19・同日後続）                                       | [記録／現在情報](../history/implementation-history.md#text-style-progress)                  |
| <a id="編集途中の履歴変更に対する中断2026-10-19同日後続"></a><a id="interaction-snapshot-progress"></a>編集途中の履歴変更に対する中断（2026-10-19・同日後続）         | [記録／現在情報](../history/implementation-history.md#interaction-snapshot-progress)        |
| <a id="配置の回転2026-10-19同日後続"></a><a id="object-rotation-progress"></a>配置の回転（2026-10-19・同日後続）                                                      | [記録／現在情報](../history/implementation-history.md#object-rotation-progress)             |
| <a id="配置回転の計算基盤2026-10-19同日後続"></a><a id="rotation-foundation-progress"></a>配置回転の計算基盤（2026-10-19・同日後続）                                  | [記録／現在情報](../history/implementation-history.md#rotation-foundation-progress)         |
| <a id="レイヤー配置のドラッグによる所属変更2026-10-19同日後続"></a><a id="layer-drag-progress"></a>レイヤー配置のドラッグによる所属変更（2026-10-19・同日後続）       | [記録／現在情報](../history/implementation-history.md#layer-drag-progress)                  |
| <a id="選択範囲の表示2026-10-19同日後続"></a><a id="selection-view-progress"></a>選択範囲の表示（2026-10-19・同日後続）                                               | [記録／現在情報](../history/implementation-history.md#selection-view-progress)              |
| <a id="矩形楕円の枠線一括編集2026-10-19同日後続"></a><a id="selection-outline-progress"></a>矩形・楕円の枠線一括編集（2026-10-19・同日後続）                          | [記録／現在情報](../history/implementation-history.md#selection-outline-progress)           |
| <a id="矩形楕円の塗りと枠線2026-10-19同日後続"></a><a id="shape-paint-progress"></a>矩形・楕円の塗りと枠線（2026-10-19・同日後続）                                    | [記録／現在情報](../history/implementation-history.md#shape-paint-progress)                 |
| <a id="symbolの静的な配色2026-10-19同日後続"></a><a id="symbol-color-progress"></a>Symbolの静的な配色（2026-10-19・同日後続）                                         | [記録／現在情報](../history/implementation-history.md#symbol-color-progress)                |
| <a id="線配管の一括スタイル編集2026-10-19同日後続"></a><a id="selection-line-progress"></a>線・配管の一括スタイル編集（2026-10-19・同日後続）                         | [記録／現在情報](../history/implementation-history.md#selection-line-progress)              |
| <a id="レイヤーフォルダーの階層ui2026-10-19同日後続"></a><a id="layer-folder-ui-progress"></a>レイヤーフォルダーの階層UI（2026-10-19・同日後続）                      | [記録／現在情報](../history/implementation-history.md#layer-folder-ui-progress)             |
| <a id="レイヤーフォルダーの保存契約2026-10-19同日後続"></a><a id="layer-folder-model-progress"></a>レイヤーフォルダーの保存契約（2026-10-19・同日後続）               | [記録／現在情報](../history/implementation-history.md#layer-folder-model-progress)          |
| <a id="標準固定レイアウトへの復元2026-10-19同日後続"></a><a id="layout-reset-progress"></a>標準固定レイアウトへの復元（2026-10-19・同日後続）                         | [記録／現在情報](../history/implementation-history.md#layout-reset-progress)                |
| <a id="中心の等間隔配置2026-10-19同日後続"></a><a id="distribute-progress"></a>中心の等間隔配置（2026-10-19・同日後続）                                               | [記録／現在情報](../history/implementation-history.md#distribute-progress)                  |
| <a id="複数選択の色編集2026-10-19同日後続"></a><a id="selection-color-progress"></a>複数選択の色編集（2026-10-19・同日後続）                                          | [記録／現在情報](../history/implementation-history.md#selection-color-progress)             |
| <a id="project名とf2f12026-10-19同日後続"></a><a id="standard-names-progress"></a>Project名とF2／F1（2026-10-19・同日後続）                                           | [記録／現在情報](../history/implementation-history.md#standard-names-progress)              |
| <a id="静的な図面の表示切替2026-10-19同日後続"></a><a id="visibility-progress"></a>静的な図面の表示切替（2026-10-19・同日後続）                                       | [記録／現在情報](../history/implementation-history.md#visibility-progress)                  |
| <a id="配置の編集ロック2026-10-19同日後続"></a><a id="edit-lock-progress"></a>配置の編集ロック（2026-10-19・同日後続）                                                | [記録／現在情報](../history/implementation-history.md#edit-lock-progress)                   |
| <a id="配置名とレイヤー使用先検索2026-10-19同日後続"></a><a id="placement-name-progress"></a>配置名とレイヤー・使用先検索（2026-10-19・同日後続）                     | [記録／現在情報](../history/implementation-history.md#placement-name-progress)              |
| <a id="新しいprojectと標準ファイルキー2026-10-19同日後続"></a><a id="new-project-progress"></a>新しいProjectと標準ファイルキー（2026-10-19・同日後続）                | [記録／現在情報](../history/implementation-history.md#new-project-progress)                 |
| <a id="数値textへのサンプルタグ選択2026-10-19同日後続"></a><a id="tag-picker-progress"></a>数値Textへのサンプルタグ選択（2026-10-19・同日後続）                       | [記録／現在情報](../history/implementation-history.md#tag-picker-progress)                  |
| <a id="選択配置の方向キー移動2026-10-19同日後続"></a>選択配置の方向キー移動（2026-10-19・同日後続）                                                                   | [記録／現在情報](../history/implementation-history.md#history-047)                          |
| <a id="図面の原点倍率に追従するルーラー2026-10-19同日後続"></a><a id="rulers-progress"></a>図面の原点・倍率に追従するルーラー（2026-10-19・同日後続）                 | [記録／現在情報](../history/implementation-history.md#rulers-progress)                      |
| <a id="osクリップボードとdeleteによる編集2026-10-19同日後続"></a>OSクリップボードとDeleteによる編集（2026-10-19・同日後続）                                           | [記録／現在情報](../history/implementation-history.md#history-049)                          |
| <a id="windows標準に合わせたホイール操作2026-10-19同日後続"></a>Windows標準に合わせたホイール操作（2026-10-19・同日後続）                                             | [記録／現在情報](../history/implementation-history.md#history-050)                          |
| <a id="空白ドラッグによる範囲選択2026-10-19同日後続"></a><a id="range-selection-progress"></a>空白ドラッグによる範囲選択（2026-10-19・同日後続）                      | [記録／現在情報](../history/implementation-history.md#range-selection-progress)             |
| <a id="projectファイル操作をメニューへ集約2026-10-19同日後続"></a>Projectファイル操作をメニューへ集約（2026-10-19・同日後続）                                         | [記録／現在情報](../history/implementation-history.md#history-052)                          |
| <a id="工程図のミニマップ2026-10-19同日後続"></a><a id="minimap-progress"></a>工程図のミニマップ（2026-10-19・同日後続）                                              | [記録／現在情報](../history/implementation-history.md#minimap-progress)                     |
| <a id="クリック位置への連続配置2026-10-19同日後続"></a><a id="continuous-placement-progress"></a>クリック位置への連続配置（2026-10-19・同日後続）                     | [記録／現在情報](../history/implementation-history.md#continuous-placement-progress)        |
| <a id="お気に入り部品ドック2026-10-19同日後続"></a><a id="favorites-progress"></a>お気に入り部品ドック（2026-10-19・同日後続）                                        | [記録／現在情報](../history/implementation-history.md#favorites-progress)                   |
| <a id="操作試作を基準にした-studio-外観の適用2026-10-19同日後続"></a>操作試作を基準にした Studio 外観の適用（2026-10-19・同日後続）                                   | [記録／現在情報](../history/implementation-history.md#history-056)                          |
| <a id="ツリー行をフラットなデザインへ調整2026-10-19同日後続"></a>ツリー行をフラットなデザインへ調整（2026-10-19・同日後続）                                           | [記録／現在情報](../history/implementation-history.md#history-057)                          |
| <a id="プロジェクトレイヤーのツリー表示2026-10-19同日後続"></a>プロジェクト・レイヤーのツリー表示（2026-10-19・同日後続）                                             | [記録／現在情報](../history/implementation-history.md#history-058)                          |
| <a id="プロパティ数値のenterフォーカス移動での確定2026-10-19同日後続"></a>プロパティ数値のEnter／フォーカス移動での確定（2026-10-19・同日後続）                       | [記録／現在情報](../history/implementation-history.md#history-059)                          |
| <a id="サイドチャットの操作試作レビュー2026-10-19同日後続"></a>サイドチャットの操作試作レビュー（2026-10-19・同日後続）                                               | [記録／現在情報](../history/implementation-history.md#history-060)                          |
| <a id="下部タグ参照パネルの高さ調整2026-10-19同日後続"></a>下部タグ参照パネルの高さ調整（2026-10-19・同日後続）                                                       | [記録／現在情報](../history/implementation-history.md#history-061)                          |
| <a id="固定パネルの幅調整と保存2026-10-19同日後続"></a>固定パネルの幅調整と保存（2026-10-19・同日後続）                                                               | [記録／現在情報](../history/implementation-history.md#history-062)                          |
| <a id="画面背景色の保存と描画2026-10-19同日後続"></a>画面背景色の保存と描画（2026-10-19・同日後続）                                                                   | [記録／現在情報](../history/implementation-history.md#history-063)                          |
| <a id="共有定義の使用先一覧と配置への移動2026-10-19同日後続"></a>共有定義の使用先一覧と配置への移動（2026-10-19・同日後続）                                           | [記録／現在情報](../history/implementation-history.md#history-064)                          |
| <a id="プロジェクト共有定義行の右クリック操作2026-10-19同日後続"></a>プロジェクト共有定義行の右クリック操作（2026-10-19・同日後続）                                   | [記録／現在情報](../history/implementation-history.md#history-065)                          |
| <a id="プロジェクト画面行の右クリック操作2026-10-19同日後続"></a>プロジェクト画面行の右クリック操作（2026-10-19・同日後続）                                           | [記録／現在情報](../history/implementation-history.md#history-066)                          |
| <a id="キャンバスレイヤーの右クリック操作2026-10-19同日後続"></a>キャンバス・レイヤーの右クリック操作（2026-10-19・同日後続）                                         | [記録／現在情報](../history/implementation-history.md#history-067)                          |
| <a id="ツールバー統合と薄いヘッダー2026-10-19同日後続"></a>ツールバー統合と薄いヘッダー（2026-10-19・同日後続）                                                       | [記録／現在情報](../history/implementation-history.md#history-068)                          |
| <a id="部品パレットの右クリック操作2026-10-19同日後続"></a>部品パレットの右クリック操作（2026-10-19・同日後続）                                                       | [記録／現在情報](../history/implementation-history.md#history-069)                          |
| <a id="共通編集操作のツールバー集約2026-10-19同日後続"></a>共通編集操作のツールバー集約（2026-10-19・同日後続）                                                       | [記録／現在情報](../history/implementation-history.md#history-070)                          |
| <a id="補助パネルの個別一括表示切替2026-10-19同日後続"></a>補助パネルの個別・一括表示切替（2026-10-19・同日後続）                                                     | [記録／現在情報](../history/implementation-history.md#history-071)                          |
| <a id="プロパティの分離表示切替2026-10-19同日後続"></a>プロパティの分離・表示切替（2026-10-19・同日後続）                                                             | [記録／現在情報](../history/implementation-history.md#history-072)                          |
| <a id="部品パレットの密度表示形式ドラッグ配置2026-10-19同日後続"></a>部品パレットの密度・表示形式・ドラッグ配置（2026-10-19・同日後続）                               | [記録／現在情報](../history/implementation-history.md#history-073)                          |
| <a id="左3タブと部品分類の実装2026-10-19"></a>左3タブと部品分類の実装（2026-10-19）                                                                                   | [記録／現在情報](../history/implementation-history.md#history-074)                          |
| <a id="designer-メニューバーの実装2026-10-18統合設計採用後"></a>Designer メニューバーの実装（2026-10-18・統合設計採用後）                                             | [記録／現在情報](../history/implementation-history.md#history-075)                          |
| <a id="開発画面監視部品外部連携の統合2026-10-18同日後続"></a>開発画面・監視部品・外部連携の統合（2026-10-18・同日後続）                                               | [記録／現在情報](../history/implementation-history.md#history-076)                          |
| <a id="designer-ui-の改訂提案2026-10-18同日後続"></a>Designer UI の改訂提案（2026-10-18・同日後続）                                                                   | [記録／現在情報](../history/implementation-history.md#history-077)                          |
| <a id="機能優先とリリース前の形式変更2026-10-18初期方針"></a>機能優先とリリース前の形式変更（2026-10-18・初期方針）                                                   | [記録／現在情報](../history/implementation-history.md#history-078)                          |
| <a id="最初の実装時点の機能2026-10-18履歴"></a>最初の実装時点の機能（2026-10-18・履歴）                                                                               | [記録／現在情報](../history/implementation-history.md#history-080)                          |
| <a id="最小工程図の実装2026-10-18"></a>最小工程図の実装（2026-10-18）                                                                                                 | [記録／現在情報](../history/implementation-history.md#history-081)                          |
| <a id="編集履歴配置操作2026-10-18"></a>編集履歴・配置操作（2026-10-18）                                                                                               | [記録／現在情報](../history/implementation-history.md#history-082)                          |
| <a id="複数選択と整列2026-10-18"></a>複数選択と整列（2026-10-18）                                                                                                     | [記録／現在情報](../history/implementation-history.md#history-083)                          |
| <a id="グリッド--スナップ頂点編集2026-10-18"></a>グリッド / スナップ・頂点編集（2026-10-18）                                                                          | [記録／現在情報](../history/implementation-history.md#history-084)                          |
| <a id="参考画面から整理した対象2026-10-18"></a>参考画面から整理した対象（2026-10-18）                                                                                 | [記録／現在情報](../history/implementation-history.md#history-085)                          |
| <a id="banto-への統合2026-10-18"></a>Banto への統合（2026-10-18）                                                                                                     | [記録／現在情報](../history/implementation-history.md#history-086)                          |
| <a id="複数画面の管理2026-10-18"></a>複数画面の管理（2026-10-18）                                                                                                     | [記録／現在情報](../history/implementation-history.md#history-087)                          |
| <a id="配置サイズの直接変更2026-10-18"></a>配置サイズの直接変更（2026-10-18）                                                                                         | [記録／現在情報](../history/implementation-history.md#history-088)                          |
| <a id="symbol-ライブラリ定義編集2026-10-18"></a>Symbol ライブラリ・定義編集（2026-10-18）                                                                             | [記録／現在情報](../history/implementation-history.md#history-089)                          |
| <a id="編集ワークスペース2026-10-18"></a>編集ワークスペース（2026-10-18）                                                                                             | [記録／現在情報](../history/implementation-history.md#history-090)                          |
| <a id="フロントエンド-ux-設計2026-10-18"></a>フロントエンド UX 設計（2026-10-18）                                                                                     | [記録／現在情報](../history/implementation-history.md#history-091)                          |
| <a id="部品検索とパレットの分離2026-10-18"></a>部品検索とパレットの分離（2026-10-18）                                                                                 | [記録／現在情報](../history/implementation-history.md#history-092)                          |
| <a id="キャンバスのズームパン2026-10-18"></a>キャンバスのズーム・パン（2026-10-18）                                                                                   | [記録／現在情報](../history/implementation-history.md#history-093)                          |
| <a id="保存状態と未適用入力の保護2026-10-18"></a>保存状態と未適用入力の保護（2026-10-18）                                                                             | [記録／現在情報](../history/implementation-history.md#history-094)                          |
| <a id="読み取りタグ割り当ての基礎2026-10-18"></a>読み取りタグ割り当ての基礎（2026-10-18）                                                                             | [記録／現在情報](../history/implementation-history.md#history-095)                          |
| <a id="project-内タグ参照一覧2026-10-18"></a>Project 内タグ参照一覧（2026-10-18）                                                                                     | [記録／現在情報](../history/implementation-history.md#history-096)                          |
| <a id="sdk-の読み取り投影境界2026-10-18"></a>SDK の読み取り投影境界（2026-10-18）                                                                                     | [記録／現在情報](../history/implementation-history.md#history-097)                          |
| <a id="保存される画面順の並べ替え2026-10-18"></a>保存される画面順の並べ替え（2026-10-18）                                                                             | [記録／現在情報](../history/implementation-history.md#history-098)                          |
| <a id="symbol-配置の参照先変更と独立コピー2026-10-18"></a>Symbol 配置の参照先変更と独立コピー（2026-10-18）                                                           | [記録／現在情報](../history/implementation-history.md#history-099)                          |
| <a id="次の共有symbol工程2026-10-19"></a>次の共有Symbol工程（2026-10-19）                                                                                             | [記録／現在情報](../history/implementation-history.md#history-104)                          |
| <a id="次の図形スタイル工程2026-10-19"></a>次の図形スタイル工程（2026-10-19）                                                                                         | [記録／現在情報](../history/implementation-history.md#history-105)                          |
| <a id="次の枠線スタイル工程2026-10-19"></a>次の枠線スタイル工程（2026-10-19）                                                                                         | [記録／現在情報](../history/implementation-history.md#history-106)                          |
| <a id="状態色の初期工程の完了2026-10-20"></a>状態色の初期工程の完了（2026-10-20）                                                                                     | [記録／現在情報](../history/implementation-history.md#plan-note-01)                         |
| <a id="機器の読取詳細の初期実装2026-10-20"></a>機器の読取詳細の初期実装（2026-10-20）                                                                                 | [記録／現在情報](../history/implementation-history.md#plan-note-02)                         |
| <a id="任意の機器種別の編集2026-10-20"></a>任意の機器種別の編集（2026-10-20）                                                                                         | [記録／現在情報](../history/implementation-history.md#plan-note-03)                         |
| <a id="機器の読取確認と図面の往復2026-10-20"></a>機器の読取確認と図面の往復（2026-10-20）                                                                             | [記録／現在情報](../history/implementation-history.md#plan-note-04)                         |
| <a id="元機器から別機器を登録2026-10-20"></a>元機器から別機器を登録（2026-10-20）                                                                                     | [記録／現在情報](../history/implementation-history.md#plan-note-05)                         |
| <a id="関連付け候補の保存設定確認2026-10-20"></a>関連付け候補の保存設定確認（2026-10-20）                                                                             | [記録／現在情報](../history/implementation-history.md#plan-note-06)                         |
| <a id="図面と機器台帳の設定の往復2026-10-20"></a>図面と機器台帳の設定の往復（2026-10-20）                                                                             | [記録／現在情報](../history/implementation-history.md#plan-note-07)                         |
| <a id="機器操作のcontext入口2026-10-20"></a>機器操作のcontext入口（2026-10-20）                                                                                       | [記録／現在情報](../history/implementation-history.md#plan-note-08)                         |
| <a id="配置画像の表示方式2026-10-20"></a>配置画像の表示方式（2026-10-20）                                                                                             | [記録／現在情報](../history/implementation-history.md#plan-note-09)                         |
| <a id="背景画像の数値crop2026-10-20"></a>背景画像の数値crop（2026-10-20）                                                                                             | [記録／現在情報](../history/implementation-history.md#plan-note-10)                         |
| <a id="埋込viewのclipboardの後続実装2026-10-20"></a>埋込Viewのclipboardの後続実装（2026-10-20）                                                                       | [記録／現在情報](../history/implementation-history.md#plan-note-11)                         |
| <a id="標準の選択modifierの補完2026-10-20"></a>標準の選択modifierの補完（2026-10-20）                                                                                 | [記録／現在情報](../history/implementation-history.md#plan-note-12)                         |
| <a id="2色放射グラデーションの後続実装2026-10-20"></a>2色放射グラデーションの後続実装（2026-10-20）                                                                   | [記録／現在情報](../history/implementation-history.md#plan-note-13)                         |
| <a id="レイヤーフォルダーの整理操作"></a>レイヤーフォルダーの整理操作                                                                                                 | [記録／現在情報](../history/implementation-history.md#plan-note-14)                         |
| <a id="機器metadata表示の先行工程"></a>機器metadata表示の先行工程                                                                                                     | [記録／現在情報](../history/implementation-history.md#plan-note-15)                         |
| <a id="隙間の均等化"></a>隙間の均等化                                                                                                                                 | [記録／現在情報](../history/implementation-history.md#plan-note-16)                         |
| <a id="配列複製の先行工程"></a>配列複製の先行工程                                                                                                                     | [記録／現在情報](../history/implementation-history.md#plan-note-17)                         |
| <a id="直近の保存区切り"></a>直近の保存区切り                                                                                                                         | [記録／現在情報](../history/implementation-history.md#plan-note-18)                         |
| <a id="bantoパネル基盤との比較評価2026-10-21"></a>Bantoパネル基盤との比較評価（2026-10-21）                                                                           | [記録／現在情報](../history/implementation-history.md#plan-note-19)                         |
| <a id="bantoへの追加還元2026-10-21"></a>Bantoへの追加還元（2026-10-21）                                                                                               | [記録／現在情報](../history/implementation-history.md#plan-note-20)                         |
| <a id="i1画像cropの比率固定2026-10-21"></a>I1：画像cropの比率固定（2026-10-21）                                                                                       | [記録／現在情報](../history/implementation-history.md#plan-note-21)                         |
| <a id="i2レイヤーの兄弟内挿入2026-10-21"></a>I2：レイヤーの兄弟内挿入（2026-10-21）                                                                                   | [記録／現在情報](../history/implementation-history.md#plan-note-22)                         |
| <a id="i3静的textの折返し2026-10-21"></a>I3：静的Textの折返し（2026-10-21）                                                                                           | [記録／現在情報](../history/implementation-history.md#plan-note-23)                         |
| <a id="i4単色塗り枠線α一括編集2026-10-21"></a>I4：単色塗り・枠線α一括編集（2026-10-21）                                                                               | [記録／現在情報](../history/implementation-history.md#plan-note-24)                         |
| <a id="i5初回混在図面の計測読込改善2026-10-21"></a>I5初回：混在図面の計測・読込改善（2026-10-21）                                                                     | [記録／現在情報](../history/implementation-history.md#plan-note-25)                         |
| <a id="次工程i62026-10-21"></a>次工程I6（2026-10-21）                                                                                                                 | [記録／現在情報](../history/implementation-history.md#plan-note-26)                         |

| <a id="i5b進捗履歴復元の重複検証2026-10-21"></a>I5b進捗：履歴復元の重複検証（2026-10-21） | [当時の記録](../history/implementation-history.md#i5b進捗履歴復元の重複検証2026-10-21) |
| <a id="i5c進捗project-snapshotの監視境界2026-10-21"></a>I5c進捗：Project snapshotの監視境界（2026-10-21） | [当時の記録](../history/implementation-history.md#i5c進捗project-snapshotの監視境界2026-10-21) |
| <a id="i5d進捗単一行text計測の切分けと候補評価2026-10-21"></a>I5d進捗：単一行Text計測の切分けと候補評価（2026-10-21） | [当時の記録](../history/implementation-history.md#i5d進捗単一行text計測の切分けと候補評価2026-10-21) |

</details>
