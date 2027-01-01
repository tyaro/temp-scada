# 実装履歴

状態: **履歴**。各節は記載日時点の仕様・検証結果。古い版、未実装という表記、テスト件数を現在情報として使わない。現在は[実装状況](../project/implementation-status.md)、今後は[開発計画](../project/development-plan.md)を参照する。

開発計画から日付付き記録を移した。元ファイルには従来の見出しanchorと、折りたたみ式の移動先案内を残している。

## 済んだ番号の受入（S10b E4、2027-01-01）

模擬の PLC に番号の比較と、書込みを遅らせて届ける仕組みを足し、台本を 2 つ増やした（`late`・`numbers`）。版を固定し、全部の台本を `doneId` のあり・なし、Hub の 2 つの版で走らせて合格した（[記録](../project/batch-record-acceptance.md) §6）。製品のコードは変えていない。実 PLC では未確認。

## 済んだ番号の欄と、PLC 向けの信号表（S10b E3、2027-01-01）

Editor の「自動の処理」に `doneId` の欄を足し、テンプレートにも入れた。無いバッチ記録は、断らずに一覧で警告する。信号表は、`doneId` があれば「番号が自分のものと同じになるまで次へ進まない」手順と担当者が確かめる表を、無ければ残る取り違えを書く（[設計](../design/runtime/batch-record-queue.md) §5.4）。単体試験とブラウザ（明暗）で確かめた。実 Hub・実 PLC では未確認。

## バッチの済んだ番号を `done` の前に書く（S10b E2a、2027-01-01）

ハンドシェイクに、任意のタグ `doneId` を足した。バッチ記録の処理だけで使え、控えたバッチの番号を台帳に残し、`done` の前に書く。番号の書込みが受理されなければ `done` を書かない。PLC が自分の番号と比べれば、遅れて届いた `done` で控えていないバッチを済みと誤らない（[設計](../design/runtime/batch-done-id.md)）。模擬の Hub で、番号・`done`＝1・`done`＝0 のそれぞれを後の各時点へ遅らせて試験した。残った 1 の片付け（E2b）、Editor の欄と信号表（E3）、実 Hub と実機での確かめはまだ。

## 結果の分からない 0 を台帳に残す（S10b E1、2027-01-01）

`done`／`ng` を 0 に落とす書込みは、送る前に台帳へ印を付け、結果が分かれば消すようにした。印が残っていれば、次に起動した server も、古い 0 が後から PLC に届き得ると分かる。バッチ記録は自動で書き直し、ほかの処理は管理者を待つ。Hub が「結果不明」と答えたときも同じ扱いにした。Hub から PLC への書込みも遅れて届き得るため（[設計](../design/runtime/batch-done-id.md) §4）。模擬の Hub で試験し、実機では未確認。

## ハンドシェイクの後始末を自動でやり直す（S10b、2027-01-01）

`done`／`ng` を 0 に落とす書込みの結果が分からない・届かない・読み直せないときは、管理者を待たずに間隔を空けて書き直すようにした。拒否と、受理されても 1 のままのとき、バッチ記録でない処理で Hub の答えが無かったときは、今までどおり人を待つ。長引くと上端に「後始末のやり直し中」を出す。隔離した Hub で、Hub の停止と通信の途切れの後に、人の操作なしで次の要求を受けることを確かめた。

## バッチ記録の受入（S10b B6、2027-01-01）

隔離した Hub（alpha.13 と、次の版の検証版）・PostgreSQL・模擬の PLC に `scada-server` をつないで試す台本を作り、実施した（[記録](../project/batch-record-acceptance.md)、`scripts/batch-acceptance`）。停止・強制終了・応答の喪失・版の変更・復元・10,000 件・CSV で、失ったバッチも二重の行も無かった。`done` を落とす書込みの結果が分からないと、管理者がやり直すまで止まることが分かり、残した。製品のコードは変えていない。

## Hub 登録用 CSV を Hub の版で分ける（2027-01-01）

alpha.13 の次の Hub は、書込みの可否をグループごとに決め、タグの CSV の `writable` の列を断る。割付の一覧表で取り込む Hub の版を選べるようにし、次の版では、グループごとに、割付に要る書込みの許可と、取り込む前に Hub で確かめることを出す（[設計](../design/equipment/equipment-register-design.md)）。次の版の Hub での取込みは、まだ試していない。

## バッチ記録の一覧と CSV の画面（S10b B5b、2026-12-31）

server の端末の Runtime の「自動の処理」の窓に「DB の記録」を足した。Hub の Dataset を選び、条件と並べ方を付けて 100 件ずつ見て、全部を CSV に保存できる。見るのにログインは要らず、CSV に保存できるのは管理者だけ（[設計](../design/runtime/batch-record-list.md) §5）。模擬の Hub とブラウザで試験した。実 Hub と PostgreSQL では未確認。

## バッチ記録の一覧と CSV の server 側（S10b B5a、2026-12-30）

Hub の Dataset を、DB 操作専用キーで 1 ページずつ読む口と、全ページを CSV に書き出す口を server に作った。CSV は、最後のページまで読めたときだけ、選んだ名前のファイルになる（[設計](../design/runtime/batch-record-list.md)）。模擬の Hub で試験した。画面（B5b）はまだ無く、実 Hub と PostgreSQL では未確認。

## 上流の alpha.13 と、バッチ記録の無人の送り直し（S10b、2026-12-30）

Hub SDK を banto-industrial の `v0.3.0-alpha.13`（`4495208c`）へ上げた。DB Command が無人の送り直しを認めていれば、結果不明のバッチを同じ番号・同じ値で送り直す。認めていない定義では、これまでどおり保留にする。重複は、どちらの定義でも、Hub が答えた中身の照合で記録済みと保留に分ける。台帳の形を 6 に上げ、送り直しを知らない前の版では開けないようにした（[設計](../design/runtime/batch-record-queue.md) §3.11）。模擬の Hub で試験した。実 Hub と PostgreSQL では未確認。

## バッチ記録のテンプレートと PLC 向けの信号表（S10b B4-6、2026-12-28）

Editor の「自動の処理」に、応答の欄がそろったバッチ記録を無効で作る「バッチ記録（ハンドシェイク）を追加」と、選んだ処理の信号・手順・失敗の番号を Markdown で保存する「PLC 向けの信号表を保存」を足した。詳しくは [設計](../design/runtime/batch-record-queue.md) §5.3。

## バッチの待ち行列と操作の画面（S10b B4-5b、2026-12-28）

Runtime の「自動の処理」の窓に、DB へ送る前のバッチの件数・送れない理由・保留の一覧と、管理者の操作（もう一度送る・送るのをやめる・先頭を保留にする・新しい版で送る・復元の後の再開）を足した。上端にも、送信停止・保留・未送信を出す。運用手順 §5.5・§7.3 を書き替えた。詳しくは [設計](../design/runtime/batch-record-queue.md) §4.1。

## バッチの待ち行列の様子と操作のコマンド（S10b B4-5a、2026-12-28）

DB へ送る前のバッチの件数・溜まっている理由・保留の一覧を server の状態に足し、管理者の操作（もう一度送る・送るのをやめる・保留にする・新しい版で送る・送信の再開）をデスクトップのコマンドにした。画面は B4-5b で作る。詳しくは [設計](../design/runtime/batch-record-queue.md) §3.10。

## 台帳を戻したときの送信の停止（S10b B4-4c、2026-12-28）

自動の処理の台帳を控えから戻したとき、管理者が確かめて再開するまで、バッチを DB へ送らないようにした。控えることと `done` は続ける。復元の印 `automation.restore` を置いて起動するか、台帳と Windows の資格情報ストアの番号が合わなければ止まる。再開の画面は B4-5 で作る。詳しくは [設計](../design/runtime/batch-record-queue.md) §3.9。

## 保留のバッチの操作（S10b B4-4b、2026-12-28）

保留のバッチを「もう一度送る」「送るのをやめる」、待っているバッチを「保留にする」、DB Command の版が変わる前に控えて送っていないバッチを「まとめて新しい版で送る」、の 4 つを server に足した。誰がいつ決めたかを残す。画面とコマンドは B4-5、台帳の復元で送信を止める仕組みは B4-4c で作る。詳しくは [設計](../design/runtime/batch-record-queue.md) §3.8。

## バッチ記録を控えてから完了を返す（S10b B4-4a、2026-12-28）

バッチ記録の `done` を、DB に記録した後でなく、server の台帳に控えた後に返すようにした。DB へは別の係が古い順に送り、つながらない・受付が止まっている・DB の失敗のときは間隔を空けて送り直す。結果不明と重複は保留にして、後ろを先に送る（上流 banto-industrial#1711 の対応まで）。同じ番号・同じ値の要求には控えを増やさず `done`、違う値には `errorCode` 6、控えが 10,000 件で満杯なら 7 を返す。控える前に server が止まった要求には、再起動の後に `ng` を返す。台帳の形は 3（[設計](../design/runtime/batch-record-queue.md) §3.7）。模擬の Hub で確かめ、実 Hub・PostgreSQL・電源断では未確認。

## バッチ記録の結果不明の表示と調べ方（S10b B4-3、2026-12-28）

Runtime の「自動の処理」の窓で、バッチ記録の理由を文で出し、結果不明を「DB に記録されたか分からない」「DB へ送っていない」に分けた。実行ごとに、送った値・送信元 ID・相関 ID と調べ方を開ける（[設計](../design/runtime/server-automation.md) §4.5、[運用手順書](../guides/operations-runbook.md) §5.5）。模擬の Hub で確かめ、実 Hub・PostgreSQL では未確認。

## バッチ記録の適用の前の確かめ（S10b B4-2、2026-12-27）

Editor の「バッチ記録の確かめ」で、保存した定義を DB Command と照らし、タグを要求のときと同じ組で PLC から 1 回読めるようにした。合わない列・1 回の要求にまとまらない組・列に入らない今の値を出す。PLC にも DB にも台帳にも書かない（[設計](../design/runtime/server-automation.md) §4.5）。模擬の Hub で確かめ、実 Hub・PostgreSQL・PLC では未確認。

## バッチ記録の編集画面（S10b B4-1、2026-12-27）

作業タブ「自動の処理」で、処理の種類にバッチ記録を選べるようにした。DB Command の名前・バッチの識別のタグ・記録する値（列の名前とタグ、256 行まで。表計算から貼れる）を編集する（[設計](../design/runtime/server-automation.md)「B 段の分け方」）。適用の前の試し読みと DB Command との照合は B4-2。

## DB 操作専用キーの登録とバッチ記録の適用（S10b B3-2、2026-12-27）

server を動かす端末の Editor で Hub の DB 操作専用キーを登録できるようにし、バッチ記録のある Project の適用を受け始めた。鍵は Hub に確かめてから、接続先・`hub_id` と一緒に資格情報ストアへ置く。処理が同じでも、DB Command の版を取り直すために適用し直せる。結果不明の後の要求（同じバッチ・受付の停止中・次の成功）を、server の再起動を挟んで通しで試験した。使えるのは Hub が同じ PC にあるときだけ（[設計](../design/runtime/server-automation.md) §4.5）。模擬の Hub で確かめ、実 Hub と PostgreSQL では未確認。

## バッチ記録の登録の口（S10b B3-1、2026-12-27）

Hub SDK を banto-industrial の `b6853f8c` へ上げ（DB Command の口、banto-industrial#1692。`hyper` も 1.13.1 へ）、server に登録の口を作った。適用のときに DB Command の版・記録の名前・型を schema から取って固定し、値を型に合わせて 1 回だけ送り、結果を記録済み・失敗・結果不明に分ける（[設計](../design/runtime/server-automation.md) §4.5）。送る直前の確かめは、接続を待った後に行う。製品はまだ口を設定しないので、適用は断る。実 Hub と PostgreSQL では未確認。

## バッチ記録の読取りと送る値の確定（S10b B2、2026-12-27）

server が、バッチ記録のタグを 64 件までの組に分けて Hub から読み、要求の bit・バッチの識別・Hub の設定が全部の組で変わっていないことを確かめ、送る値を `automation.db` の `batches` に書いてから登録の口へ 1 回だけ渡す。記録できたら値だけを消し、できなかった・結果不明なら残す。登録の口は差し替えられる形で、製品はまだ持たない。口が無い間は、これまでどおりバッチ記録を含む定義の適用を断る。模擬の Hub と登録の口で、途中で識別・設定・Hub が変わる、要求が落ちる、読めない組がある、控えられない、記録中に server が止まる、を確かめた。実 Hub・PostgreSQL・PLC は未確認。

## バッチ記録の定義の形と検証（S10b B1、2026-12-27）

`automations` の処理の種類に `batchRecord` を足した（Hub の DB Command の名前・バッチの識別のタグ・列とタグの並び 1〜256 件）。ハンドシェイクは必須、列の名前の重複は断り、識別のタグは整数型か文字列だけ。schema・Rust・TS は `examples/automation-cases.json` の同じ契約で確かめる。server は、この種類のある定義の適用を丸ごと断る（B3 まで）。Editor では新しく作れず、ある定義は残し、複製もできる。記録する動きはまだ無い。

## Hub SDK を alpha.12 へ（S10b B0、2026-12-27）

`banto-tagclient` と `banto-hub-bootstrap` を `8021908a` から `v0.3.0-alpha.12`（`e9429228`）へ上げた。バッチ記録で使う `read_tags_now` のため。アプリの動きは変えていない。`CatalogTag` に増えた `write_together` は、欄の無い古い Hub では `false` になる。ワークスペースとデスクトップの試験・clippy、警報サーバー alpha.12 との結合の試験 8 件、Hub と警報サーバーの実行ファイルの試験（`hosts.py`）が合格。入れてある Hub（alpha.8）や実 PLC とつないだ確認はしていない。

## industrial #1209 の共通部品更新（2026-12-20）

Host の任意依存 banto-collect・banto-tstore を industrial PR #1612 のマージコミット c7042205 に更新。Host の有効構成のビルド検査と、デスクトップ有効構成のロック済み依存解決を確認した。

公開時に DaySeal と V1 の順序付き対応表を保存し、再開時に当時の構成で共通 API から開き直して SQLite の期待値と照合する。結合試験には、同じ確定上限で内容が異なるファイルへの差し替え、保存した列構成の不一致、旧形式の拒否と再締めによる移行を追加した。Windows の Host ライブラリ試験は有効構成 534 件、既定構成 524 件が合格し、両構成の全ターゲットの Clippy と Rust の整形検査も通った。

## industrial #1209 の公開切替と再開時照合（2026-12-20）

Windows の一時 SQLite に計画と対応表を登録し、二つのセッションの日を公開して、同じ正本から再開位置を読み戻した。所有者・配置・ストア・計画・対応表・日界の不一致、先行候補による公開、確定位置の巻き戻りを拒否した。Windows のファイル共有モードで実際のポインタ置換を失敗させた場合にも旧公開を再読できた。世代を変更した別プロセスを想定し、ディスクの所有者記録を更新すると古い所有者の処理が実行されないことも検証した。

別の一時コピーでは industrial の共通 API（実装 `789b6104`）に接続し、公開直前の `verify_sealed_day` が返す `DaySeal` を公開記録に保存した。再開時にデシリアライズして `reopen_sealed_day` を実行し、確定上限と一日分の内容が独立に再構成した期待値と一致した。Host の固定依存は `f86c38ff`。固定依存での Host ライブラリ試験は機能有効時 533 件、既定構成 524 件が合格し、機能有効時の全ターゲットの Clippy も通った。

## industrial #1209 の日締め（2026-12-20）

一時 SQLite の午前・午後のセッションを一日分にまとめ、二系列の観測と明示欠測を照合する結合試験を追加した。公開記録の再読、照合後の正本変更、所有者の交代と旧世代の保持も確認した。Windows で Host のライブラリ試験は日締め有効時 532 件、既定構成 524 件が合格し、日締め有効時の全ターゲットの Clippy が通った。

## industrial #1209 の日別転記（2026-12-20）

Windows の一時 SQLite と industrial `f86c38ff` を使い、機能有効時の Host ライブラリ試験 528 件、既定構成 524 件が合格した。有効時の 4 件では、書き手が次の観測を確定した後も読取断面が固定されること、NULL 観測・欠測の転記漏れ、値・所有者世代の不一致、同日の 002・別日の 001 の混入を検出した。再実行は新しい未公開領域に出力した。Hub 接続や実運用 DB を使う試験は行っていない。

## Hub 接続の段 4 連携検証（2026-12-14）

- `banto-hub-bootstrap` と `banto-tagclient` を banto-industrial の `140b7d80` に揃えた。Editor の明示接続は `reconnect`、起動時と Runtime は `status`。Editor の接続欄に、新規発行・再発行したキーが公開済みの書込可能なタグへの書込みにも使える旨を表示した。[上流の申し送り](https://github.com/tyaro/banto-industrial/blob/140b7d80bbc14a68c94bed120ac2634683e9f8f1/docs/hub/hub-access-simplification-design.md#12-段-4-の申し送り)
- ループバックの模擬 Hub とメモリ上のキーストアで、保存済みキーの再利用、Editor・Runtime の起動時の発行ゼロ、Editor の明示操作での新規発行・再発行の `scopes: []` を確認した。Windows ネイティブ 183 件（3 件は既定で対象外）、接続画面の Edge 12 件が通過した。
- 上流リビジョンはドラフト PR #1543 の連携検証用。ステージング・実機での受入と配布は、上流の統合済みリビジョンに揃えてから行う。

### 上流統合版への追従（2026-12-14）

- PR #1543 の squash merge `8021908a` に両 SDK とルート・Tauri の lockfile を揃えた。[上流 PR](https://github.com/tyaro/banto-industrial/pull/1543)
- 統合版でループバックの模擬 Hub 試験を再実行し、保存済みキーの再利用、Editor の新規発行・再発行の `scopes: []`、Runtime の発行ゼロを確認した。ルートと Tauri の `cargo metadata --locked`、Windows ネイティブ 183 件（3 件は既定で対象外）、接続前案内の Edge 1 件が通過した。
- #480 の実環境受入は、最終版の物理ブザーと自動 ACK、運用向け TLS での操作・ACK 履歴・端末失効、実 Hub の C6 連続運用。PLC イベントリングは別段階として上流の検証構成が必要。[#480](https://github.com/tyaro/temp-scada/issues/480) · [上流 #1439](https://github.com/tyaro/banto-industrial/issues/1439)
- #534 は実機認証 DB の移行と運用キー配備、警報サーバー同梱インストーラの新規・更新・切り戻しが残る。上流への依頼は、`8021908a` を含む Hub の検証版と対応バージョン・更新順の明示、警報サーバーの Windows x64 exe・設定例・SHA-256 の提供。[#534](https://github.com/tyaro/temp-scada/issues/534)

### Hub インストーラーの隔離 Windows 受入（2026-12-14）

- Hyper-V の試験 VM `temp-scada-B` で、`5ad770ea` の検証用 Hub インストーラーによる新規導入に合格。Hub・Sink のサービス登録、Hub の起動と HTTP 応答を確認した。検証用セットアップの SHA-256 は `3feef04b4e3678ef4eecf4e1329a4c27a817c475aeebede0617989aee8d59e4c`。
- 別のクリーン状態から旧 Hub `0.3.0-alpha.6` を導入し、旧 SCADA `cfb0a538` の接続、保存済みキー、停止中の Hub データの控えを確認した。稼働中の旧 Hub に検証版を上書きするとサービスが再開し、SCADA `d4a418d6` の Editor と Runtime は起動時に既存キーで接続した。各工程で保存レコードのキー ID とファイルハッシュが更新前と一致した。
- 切り戻しでは更新後の Hub データを別名で残し、更新前データと旧セットアップを復元した。旧 Hub が起動し、旧 SCADA が同じ保存済みキーで再接続した。WebView の自動照会はタイムアウトしたため、接続表示は操作者が確認し、実行ファイルと保存レコードはスクリプトで照合した。
- 今回の受入範囲は Hub インストーラーと SCADA の接続。警報サーバー同梱インストーラの受入、実運用の認証 DB 移行とキー配備は #534 で引き続き扱う。[#534](https://github.com/tyaro/temp-scada/issues/534)

## GitHub Pages のデモ 題材 1 排水処理設備（2026-11-18）

2026-11-18 のユーザー指示で、トップページ（GitHub Pages）に SCADA の機能と表現力を見せるデモを作る。題材は 3 つ（排水処理・搬送・プレス工場の生産進捗）で、題材ごとに 1 PR に分ける。オーナー提供の実プラントの参照画面には寄せず、架空の工程にした。

- 土台: Pages 用の別の入口（`apps/banto-scada/pages/`・`src/demo/`）、時刻だけで値が決まる筋書きと、そこから作る模擬値の読取 source・警報 feed・履歴 service、トップページ、Pages 向けビルド（`pnpm build:pages`）と配信の workflow。`App` に起動時の Project と表示を受ける prop `startup` を足した。保存形式は変えていない（0.37.0）。
- 題材 1: `examples/demo-water.project.json`（全体フロー・原水ポンプ場・計測一覧と運転表示の枠。生成は `scripts/demo-projects/`）と 3 分で一巡する筋書き。
- 検証: 契約試験（`src/demo/demo.test.ts`）と e2e（`e2e/demo-pages.spec.ts`、明・暗）。仕組みと画面写真は[GitHub Pages のデモ](../guides/demo-pages.md)。

## 作業タブ・Banto共通APIへの乗り換え・警報の手直し（PR #237〜#266、2026-11-17〜18）

#258（GitHub Pages のデモ）は上の節に記録した。#260は欠番。

- 計画（#237）: [C6 連続運用とリリース判断の計画](../project/real-hub-c6-plan.md)を提案した。運転条件は5系列・1秒・24時間をユーザーが選んだ。C6自体は未着手。
- Banto（#238・#239）: Banto を v7.2.0 へ更新した。テーマが OKLCH になったため、e2e で色を読む試験は`rgb()`前提の数字拾いでは誤る（layer-folders-ui だけ canvas で sRGB に直した）。旧版の認証DBからの移行試験と、更新前に認証DBを退避する手順を足した。Tauri 実機（Hub 未接続・サンプル）で明暗テーマ・3ペイン・未保存の保持を確認した。
- 画面の揺れ（#240）: 上の段の札の重なりと、ドラッグ中のスクロールバーの出入りによるキャンバスの揺れを直した（記録ボタンの幅、上の段の折返し、表示領域の端数の切捨て）。Tauri 実機で確認した。
- 警報（#241・#242）: 定義の適用の失敗を原因の文で知らせる（`alarmApplyReasonText`）。重なった音の変更の回帰試験を足した（#234で未追加だったもの）。
- 作業タブ（#243〜#249、Issue #223）: [設計](../design/editor/main-work-tabs-design.md)（#243）に沿い、左ペインの設定をキャンバスと並ぶ作業タブへ移した。WT0（#244）で左の画面管理の重複ボタンを削除し、WT1a（#245）で作業タブの基盤（controller は`work-tabs.svelte.ts`、入口は表示メニュー「プロジェクト設定」）、WT1b（#246）でプロジェクト設定、WT2（#247）で警報の定義、WT3（#248）で機器台帳を移した。WT4（#249）で UX 精査に対応状況を追記して Issue を閉じた。L-6 の記録系 Modal・割付の一覧表、F-5 の Inspector 側、P1-14 は対象外のまま。
- 警報の小札（#250）: 小札を含む配置をコピー・貼り付けできる。同じ id の定義を持つ Project へだけ貼れる。Symbol 定義の中の小札は未対応。
- Banto 共通APIへの乗り換え（#251〜#264）: #251で上流の版と SCADA の採用状況を棚卸しし（[引継ぎ](../reviews/banto-contribution-handoff.md)）、次の順に置き換えた。
  - #435 ショートカット: キー保護を`shouldHandleShortcut`へ（#252、`shortcutAllowed`が上流と同等でない点の注記は#253）、`createShortcutDispatcher`へ（#254、保存の2操作は dispatcher の外の`handleSaveShortcut`）、メニュー・toolbar・キーを同じ`CommandSpec`から作る（#255）。#256で ContextMenu キーを離したときのこだまが選択の操作を上書きする不具合を直した。
  - #437 UI設定の保存（#257）: 11件を`createUiPreference`（上流`createSavedSetting`の包み）へ。保存失敗の通知は`save()`の Promise ごとに1回。
  - #436 要求の所有（#259・#261・#262）: 画像取込・クリップボード・タグ一覧の購読を`createRequestOwner`へ。#262で#259の試験の固定回数の待ちを`vi.waitFor`に直した。
  - #438 画像（#263・#264）: 取込の検査を`@banto/image-assets`へ、原本の保持を`createImageStore`へ（`AssetStore`の外の形は不変、URL の貸出しは`AssetStore`が持つ）。
- 警報の#222のP3（#265・#266）: ヘッダーの状態コードを日本語にし、「警報を適用」の連打を止めた。明示の適用では保存の文言を出さず、未保存の編集があれば確かめてから適用する。

オーナーのレビューで要修正とされた点は各PRで直した。未検証として残ったのは、Tauri 実機・実ブラウザでの画像の URL の寿命、OS クリップボード書込み中の画面往復、macOS・実 IME・WebView2 実機のキー操作、警報の確認ダイアログの表示など（各PR本文）。

## 警報の端末設定（PR #230〜#235、2026-11-17）

#230で段階3の完了を文書に記録した。[端末設定の設計](../design/runtime/alarm-terminal-settings.md)（#231）を同日ユーザーが承認し（保持の既定は365日・件数なら100万件、音はWAV PCM 8/16bit・1MB・5秒まで）、次の順に実装した。

- T1a（#232）: 端末設定の`alarm`欄（保持・読み直し）、読込み時の範囲外の値の既定値への戻しと警告、`alarm_settings_get`／`set`、権限（`authorize_alarm_settings`）、読み直しの値の session 開始とすぐの反映（`Control::Reconfigure`）。
- T1b（#233）: 保持の上限による`event`表の古い端の削除（残すイベントを飛ばし、期限内で止まる。1回1万件、続きは5秒後、ふだんは1時間ごと。所有の確認、書込み失敗中は試さない）と、保持の現況。
- T2（#234）: WAVの検査と取込み・既定に戻す・試し鳴らし、`BuzzerPlayer::set_sound`、鳴らせないときの既定のビープと`buzzerSound`。
- T3（#235）: 「警報の端末設定」の窓と入口（ファイルのメニュー・アラーム一覧の窓）、モックのfeed、e2e。

レビューの指摘は各PRで修正した。#233ではマージの通信が失敗したままリモートのブランチを消してPRが閉じたため、ブランチを戻して開き直してからマージした。#234では音の変更の保存とplayerの差し替えの順が逆転する競合を直した（競合を強制する回帰試験はオーナー推奨のまま未追加）。#235では開き直し前の応答による上書きと、保持の種類の切替えで隠れる誤りを直し、T1aの時間に頼る試験の揺れも直した。Tauri実機は未確認。

## フロー図 段階3 警報（PR #215〜#229、2026-11-14〜17）

#215で実装履歴へ#162〜#214を追記した。[段階3 警報の設計](../design/runtime/alarm-stage3-design.md)（#216）を2026-11-14にユーザーが承認し、§9の確認事項（保存したProjectの定義で評価、ACKは運用ではAdminのみ、severity 3段、保持の上限とブザー音は端末設定、PLC判定はPLCのbitだけ、ackMode 4種、定義の変更で未確認の回は「未確認のまま終了」、書込み失敗の待ち行列は作らない）に沿って、評価は製品hostに暫定で置いた。schemaVersionは0.37.0のまま。

- 3-A（#217）: 入出力を持たない状態機械`crates/scada-alarm`。`Engine::step`が次の状態とイベントを`Transition`で返し、hostはDBに書けたら`commit`する。全遷移の正本は`examples/alarm-cases.json`。
- 3-B（#218）: Project直下の任意の`alarms`（しきい値HH／H／L／LLとbitの定義、点滅の設定）をschema・Rust・TSで揃え、「プロジェクト設定」の「警報の設定」で編集する。`scada-model`は`scada-alarm`に依存しない。
- 3-C1（#219）: デスクトップ版の開く・保存をhostのcommand（`project_open`・`project_save`）へ移した。webviewはパスを持たず、hostが振る`fileId`で指す。Tauri実機で新規保存・上書き・名前を付けて保存を確認した。
- 3-C2a（#220）: 端末の排他lockと永続世代番号、Projectごとの警報SQLite（適用済み定義・イベント・最後の状態・session）と、強制終了後の復元計画。
- 3-C2b（#221）: 専用のHub購読から値・接続状態を評価し、タイマー満了・ACKを同じ処理列に入れる。DBに確定してからEngineを進める。
- 3-C2c（#222）: 保存済みファイルからの適用、同じProjectでの更新と別Projectへの切替、起動時の復元、Tauri IPC（`alarm_snapshot`・`alarm_changed`・`alarm_ack`・`alarm_history`）。画面は世代番号と変更連番で通知を突き合わせる。
- 3-C3a（#224）: 警報DBの書込み失敗。評価は続け、書けなかった件数だけ数え、ACK・適用を拒否し、5秒ごとに再試行して回復時に`unrecordedPeriod`を記録する。2026-11-16に実Hub 106タグでDBをロックして確認した。
- 3-C3b（#225）: RESTの読み直し（10秒ごと・期限5秒）で購読の止まりを疑ったら張り直し、読み直しの失敗30秒か張り直しの3回連続失敗で「受信の途絶」にする。
- 3-D1（#226、[仕様](../design/graphics/alarm-badge.md)）: 画面直下の小札`alarmBadge`と、snapshotから表示状態を導く純関数`alarm-view.ts`。ブラウザ版のe2eはモックの警報feedで状態を変える。
- 3-D2（#227、[仕様](../design/graphics/alarm-banner.md)）: 最新の警報の帯`alarmBanner`。未確認→severity→同じ定義の上位の限界→新しい順で1件を選ぶ。上位の限界は推移律を保つため比較関数でなく候補の絞り込みで扱う。
- 3-E1（#228、[仕様](../design/graphics/alarm-list.md)）: アラーム一覧の窓（現在・履歴タブ、ACK・すべてACK）と、navButtonの行き先`alarmList`。
- 3-E2（#229）: ブザー。鳴らす判断はscada-host、再生はWindowsの`PlaySoundW`でコードで生成したビープ。`alarm_buzzer_silence`とnavButtonの行き先`silenceBuzzer`を足し、工程図サンプルの運転表示のヘッダーに帯・一覧・ブザー停止を置いた。

レビューの指摘は各PRで修正した。#228はPRの会話欄に来たP2 2件を見落としてマージしたため、#229で直した。Tauri実機・実Hubは3-C1と3-C3aを除いて未確認で、ブザーの実際の音・音量はオーナー確認待ち。端末設定（読み直しの周期・保持の上限・音）の画面と音のファイルの変更は後続とした。

## フロー図 段階2・画面上のbit表示・I/O一覧CSV（PR #205〜#214、2026-11-13〜14）

[差分文書](../design/editor/flow-diagram-gap-2026-11-12.md)§5.4の段階2（画面の枠と画面切替）の詳細計画（#205）を2026-11-13にユーザーが案のまま承認し、次の順に実装した。schemaVersionは据え置いた。

- 2-A 画面切替ボタン（#206、[仕様](../design/graphics/nav-button.md)）: 画面の直下だけに置ける`navButton`。行き先は画面・戻る・進むで、現在の画面を色で示す。行き先になっている画面は削除できない。
- 2-B 時計（#207、[仕様](../design/graphics/clock.md)）: primitive `clock`（`format: date|time|dateTime`、任意の`seconds`）。端末のローカル時刻を共有タイマーで更新する。
- 2-C1 運転表示の枠（#208、[仕様](../design/graphics/operator-frame.md)）: Project直下の任意の`operatorFrame`（開始・ヘッダー・フッターの画面）。存在・重複・ヘッダー/フッターをnavButtonの行き先にしないことを検査し、使用中の画面の削除を拒否する。「プロジェクト設定」の「運転表示の設定」で編集する。
- 2-C2 運転表示（#209）: Designerと別に現在の画面と履歴（最大50）を持つ`OperatorView`。プレビューの「運転表示」から入り、Escか終了で戻る。枠用の画面しかないときは開かず理由を示す。工程図サンプルに枠の例を入れた。
- 運転表示からトレンド履歴の窓（#213）: 運転表示の間は`HistoryWorkspace`をその中に描き、Escは窓を先に閉じる。描き直しで読取の直列化が切れないよう、履歴のcontrollerはAppが一つ持って渡す。

段階1の残りA6（[画面上のbool表示](../design/graphics/screen-bool-display.md)）も実装し、段階1を完了した。

- A6-1（#210）: 画面直下でbitタグをboolとして読む。wireに任意の`boolValue`を加えた。
- A6-2（#211）: 画面直下のTextの`boolDisplay`（true/falseの文字・色と`unknownColor`）と、Inspectorの「bool の表示」。
- A6-3（#212）: 画面直下の矩形・楕円・Polylineの`stateColor`が同じ画面のboolDisplay Textを配色元にする。分岐の点も追従する。

ベンダーI/O一覧のCSV取込み（#214、[機器台帳の仕様](../design/equipment/equipment-register-design.md)）: 割付の一覧表から、1行1信号のCSVの機器番号・slot・タグ名の列を選んで取り込む。UTF-8で読めなければShift_JISで読み、RFC 4180に沿って閉じた引用符の後や欄の途中の引用符を拒否する。見出しを除き20000行までで、取り込まなかった行は先頭200行を示す。古い読取りの結果は世代番号で捨てる。

レビューの指摘（#208の未適用の枠の選択が消える件、#209の枠用画面だけのときの重なり、#213の読取の直列化、#214の4回分）は各PRで修正した。Tauri実機・実Hubの履歴サービス・実ベンダーCSVは未確認で、Shift_JISは単体試験だけで確かめた。

## フロー図 段階1 表示の基本（PR #186〜#204、2026-11-12〜13）

2026-11-12のユーザー指示で、オーナー提供の実プラントSCADA画面8枚の水準のフロー図をDesignerで描けることを目標にした。画像はGitHubへ上げず、[差分文書](../design/editor/flow-diagram-gap-2026-11-12.md)（#186）には文章だけで目標の要素・現状との差分14項目・段階案を書いた。

- 状態の多値表示 A1〜A5（#187〜#192）: slotの状態のモデル・評価・文字・色（`stateColors`）・状態の行の編集と、機器の割付の一覧表。
- 命名規則の自動入力 A5b（#193）: slotの`tagSuffix`。接頭辞は保存しない。
- Hub登録CSV A7（#194）: Hubにない名前だけを、HubのCSV取込み形式（19列）で書き出す。実HubへのCSV取込みは未確認。
- 数値の書式 1-B（#195、[仕様](../design/graphics/numeric-format.md)）: `format: { decimals, unit }`。Goodの数値だけに適用する。
- 液位 1-C（#196、[仕様](../design/graphics/level.md)）: `level`（向き・min・max・background）。
- 反転と部品 1-D（#197、#198、[反転の設計](../design/editor/object-flip-design.md)）: `flipX`/`flipY`は鏡映してから回転する。ブロワー・槽・塔など組込み部品9種を追加した。
- 配管 1-E（#199〜#201、[またぎの仕様](../design/graphics/line-hop.md)）: 矢印（none/start/end/both）、描画時に計算する分岐の点、画面の`lineHops: "arc"|"cut"`。
- 表 1-F（#202〜#204、[仕様](../design/graphics/table.md)）: `table`、画面のセルのタグ結合、Symbol内のセルのslot結合。

Hub側では、接続名・グループ名の`.`禁止がtyaro/banto-industrial PR [#1110](https://github.com/tyaro/banto-industrial/pull/1110)でマージされた（2026-11-12）。1-Eの切る区間が矢印に届く場合・曲がり角の近く・ドラッグ中・極端な交差数での速度、表のセルを状態色の配色元にすることは未確認・未対応である。

## UX/UI精査と推奨の対応（PR #169〜#185、2026-11-11〜12）

C6の連続運用試験の前に、UX/UI精査2回分を[精査記録](../design/editor/ux-review-2026-11-11.md)にまとめ（#169）、§5.6の推奨と、ユーザーが選んだ指摘を実装した。

- 記録停止の確認と記録状態（#170、P0-1・P1-4・L-3）: 「記録を停止」をModalで確認する。ヘッダーに照会時刻付きの記録状態のバッジを置き、自動照会はしない。表示プレビューで取得不能があれば読取状態の要約行を警告にし、品質の語を「更新停止」「不良」に揃えた。
- 表示プレビューで図面上の機器を押すと読取詳細の小窓を開く（#171、F-2）。
- 履歴トレンドのローカル時刻入力と直近ボタン（#172、P1-8）。内部・IPCはUTCのまま。
- 編集成功のトーストをステータス行だけにする（#173、P1-1）。
- 記録の画面を「記録」メニューへ集め、記録希望設定をプレビューでも閲覧できる（#174、P1-7の一部・F-7）。
- 図面の表示域（#175、#179、#180、P1-3・§5.5(a)）: ドックとミニマップを図面に重ね、タグ参照をステータス行のボタンにし、画面タブに「＋」を置いた。Symbol定義の編集バナーを1行にし、編集モードの読取状態をステータス行へまとめた。
- 編集とプレビュー・Symbol定義の往復で、選択と倍率・表示位置を戻す（#176、F-1）。
- 画面とSymbol定義の削除確認をModalにする（#177、P1-13）。
- メニューバー表示中はヘッダーの☰を出さない（#178、§5.5-9）。
- 画面設定を未選択時のInspectorへ移す（#181、§5.5(b)）。未選択時のInspectorを自動で畳む案は、ユーザー判断でとらなかった。
- 未適用の入力は離れたら確定する（#182、P1-2）。タグの指定と新規作成のフォームだけは確認のダイアログを残す。別フォームの送信で保留が残って操作が止まる不具合も直した。
- 「変更を適用」をInspector下端に固定し、説明文と位置・サイズのラベルを整えた（#183、P1-2）。
- 記録計画の操作（#184、#185、P1-7）: 期待版を記録管理状態の最後の照会から入れ、手順を番号付きにして次の操作だけを主ボタンにした。

確認はブラウザ（vite、Playwright）のモックIPCの範囲で、実Hub・Tauri実機は未確認である。

## Banto v7.0.0と作業領域の拡大（PR #162〜#168、2026-11-11）

- 履歴の追記（#162）: #119〜#161を追記し、計画文書の状態をC5完了・C6未完了へ更新した。
- Banto v7.0.0（#163、#164）: C6の前にnpm・Rustの依存をv6.10.0から更新した。破壊的変更4件はSCADAの使用箇所に該当しなかった。v7に無いテーマトークン3つを現行のトークンへ置き換えた。rusqlite `=0.39.0`の組み合わせは変わらない。
- 作業領域（#165、#166、#168）: Project名をウィンドウのタイトルバーへ移し、表示プレビューの全画面をF11で切り替え、編集／プレビュー切替と保存状態をヘッダー行へ移した（1440px幅で上部が110pxから75px）。#168は、土台のブランチ削除でGitHubに閉じられた#167を出し直したもの。

Tauri実機でのタイトルバー・F11・更新前後の画面の見比べは未確認である。

## C5-7の引継ぎとC6の最初の回収（PR #159〜#161、2026-11-10〜11）

- workflowの引継ぎ（#159）: 再読込・再login後に、同じprincipalのworkflowをhostから復元する。
- observation attemptの回収（#160、C6）: pendingで終わった2回目以降のattemptの件数と管理bytesを台帳へ返す。250msごとの再照会で、結果待ちが累計約17分になると`capacity`になっていた。上限到達時の案内は、画面（再読込）とhost（記録の停止と再開）で分けた。hostのID回収とrootの自動入替えは、2026-11-11のユーザー判断で入れない。
- K2の修正（#161）: 1 rootにworkflowは1件で、二つ目の変更を始めると画面が「受付準備中です」のまま止まった。hostがleaseの段階で拒否したら呼出しを未送信として終え、理由と「記録を停止して再開」の案内を出す。1 root 1件の制限は変えていない。

Windows実機（Tauri＋実Hub）で、再読込をまたぐ検査→停止とjoin→破棄の継続、Windows Updateの再起動で途切れたsessionの`interrupted`表示、K2の修正後の案内を確認した。記録は[受入記録](../project/real-hub-c5-acceptance.md)の§6・§7にある。上限到達時の文言は実画面で確認していない。

## C5 製品hostの記録・履歴接続とWindows実機受入（PR #143〜#158、2026-11-09〜11）

[製品hostの記録ownerと画面接続](../design/runtime/historian-recording-product-owner.md)（#143）に沿って、次の順に接続した。

- C5-1（#144）: 記録DBのopenと履歴画面への接続。
- C5-2（#145）: 記録の照会と、初回設定・開始。
- C5-3（#146〜#148）: 開始後のgate導入と、停止・終了のhandoff。終了時のCandidate破棄と、閉じる前の確認dialog。
- C5-4（#149、#151）: 再開、停止中の計画適用、記録中のowner contextの付け替え。
- C5-5（#150、#152、#153）: 記録操作portのv2への改訂と、desktopのnative portへの接続。
- C5-6（#154、#155、#157、#158）: 受入手順・受入用Project・DB probeと、受入中に見つけた事象の修正。K1は無効計画の適用後に再起動まで停止中の計画適用ができなかった事象、もう一つは記録スロットが空のときの記録操作画面の表示である。#156で操作ガイドとREADMEを接続後の内容へ更新した。

2026-11-10〜11に、実Hub 0.3.0-alpha.1を読み、検証用DBへ1秒周期・5系列（実4、SIM1）で記録して[C5-6受入](../project/real-hub-c5-acceptance.md)を行った。必須項目は合格で、C5を完了とした。実時間試験は7427.131秒で各系列+7427行、期待との差0 tick、gaps=0、約1174 byte/行だった。30日保持の見込みは約15.2 GBで、容量の検証ではない。Qualityの自然発生（3.8）は未観測、任意の6-7は未実施である。

## 記録registryの認証・host gate（PR #131〜#142、2026-11-08〜09）

2026-11-07のユーザー判断で認証延期を解除し、[認証・host gate](../design/runtime/historian-recording-host-gate.md)（#131）に沿って実装した。記録変更はSCADAのTauri host内のBantoユーザーで認証し、Adminだけに許す。監視・照会はViewer以上に許す。Hubへのread接続は`read`スコープのAPIキーのままで、記録変更の権限とは別である。

- 基盤: BantoのサービスでdesktopのsessionをRust側で再検証する`HostAuth`（#132）、製品session issuerと静止照会（#133）、rootの世代ごとのownerRef・epochの生成と保存（#134）、認証のフェーズ記録と運用への移行（#135）。
- 入口: 読取系（#136）、workflowとticket保持（#137）、認証の変更と購読frameの配送（#138）。
- desktop: 認証command（#139）、記録registryのTauri commandと購読event（#140）、利用者管理と認証設定のcommand（#141）、移行・ログイン・利用者管理・認証設定の画面（#142）。

## C4 native registry adapterの残工程と受入1〜6（PR #119〜#130、2026-11-07）

#119で統合済みの作業と残り工程を整理し、[採用設計](../design/runtime/historian-recording-native-registry-adapter.md)§7の受入1〜6を閉じた。

- Observation（#120）と受理後notDispatchedの観測（#121）で受入1。元cancel call（#122）で受入3。
- 複数read retry（#123）、OwnerSnapshotと購読（#124）、管理側shutdown（#125）、session単位の認可失効（#126）。
- Rust生成wire DTOの既存TS validator検査（#127）、元callのread-only終端照会`inspect_call`（#128、受入2）、全poolのexact／1不足と最大replyの保存（#129、受入5）、handoff後の読取照会の継続（#130、受入6）。

## C4 native registry adapterの段階配送（PR #105〜#118、2026-11-06〜07）

[採用設計](../design/runtime/historian-recording-native-registry-adapter.md)（PR #105）に沿い、GUI非依存のnative rootが実`RecordingOperationsOwner`を所有し、一workflowの各段階を実nativeへ一回ずつ配送するところまでをworkへ統合した。

- 基盤: ownerの排他的seedと失敗時返却（#106）、Admission保存予算の共通kernel抽出（#107）、実ownerに束縛した実`Instant` lease台帳（#108）、記録workflowの保持量の事前予約（#109）。
- preflight: 元要求の原子登録とlease消費（#110）、登録済みticketからの一回配送と実handle保存（#111）、read roleのAdmissionInspection（#112）。
- pause/join: 実Candidate完了へのlease束縛（#113）、元pause Admissionの一回配送とjoin完了の分離（#114）。
- apply: 正常pause完了とowner Pausedからのlease発行（#115）、元apply Admissionの一回配送（#116）。
- reconcile・discard: 保存済みapply handleからの明示reconcile（#117）、Candidate／Pausedからの初回discardと未発行stageの予約返却（#118、`8f4aa4d`）。

各段階で、元返信と実handle完了を別に保持し、元`unknown`を後着の証拠で書き換えない。一時SQLiteとmock Hubを使い、応答喪失・投影失敗・SQLite FULL・期限切れ・容量不足・二重配送を検証した。

統合時点の未完了: Observation（後続の区切りで実装）、cancel、複数read retry、snapshot／subscription、失効・shutdown、製品session issuer、製品transport・通常Appへの接続。現行の`RegistryDomain`はsimulationのまま。認証の延期指示は維持している。

## C4 client側の配送台帳とcoordinator-v2（PR #100〜#104、2026-11-06）

Observation専用配送台帳の設計（#100）と実装（#101）、local-v2の正常返信Promise配送（#102）、coordinator-v2の所有・attempt境界の設計（#103）とtest-only root実装（#104）を統合した。元返信・結果知識・個々のtransport attemptを分け、実nativeの物理終了・認可・送信資格はこのportでは証明しない。

## 実Hub初回読取とBanto 6.10.0（C0〜C3、PR #89〜#99、2026-11-05〜06）

接続計画内で記録接続の後続工程と初回読取を統一した（#89）。文書更新時のCI案内を加えた（#90）。

- C0／C1（#91）: C0の構成と鮮度条件を記録し、実Hub読取用のTauri desktop hostを接続した。購読IPCの開始・終了の順序と退役購読の開始競合を修正し、R系実PLCの読取と書込み・元値復旧を記録した。
- C2（#96）: Tauri hostとモックHubの通し試験、Tauri読取経路と認証失効表示の検証を追加した。文書のみの変更ではnative CIを省く。
- UI（#92〜#95、#98）: Banto v6.10.0へ更新し、採用範囲の決定に沿って入力欄・選択欄を移行した。Tauriの選択候補をテーマ色で表示し、Hub接続をヘッダーへ移して編集画面をコンパクトにした。表示プレビューの倍率揺れも修正した。
- C3（#97、#99）: 実HubでのGUI照合とQ/R系の`0`／`false`受入を[実機接続記録](../project/real-hub-c0.md)に残した。

運用時の認証・記録・長時間運転は完了扱いしていない。

## 実Hub・S7接続計画の取り込み（2026-11-05）

ユーザー指示により、サイドチャットの計画を[実Hub・S7接続計画](../project/real-hub-connection-plan.md)として採用した。SOAK完了の申告を反映して終了待ちを外し、C0接続条件確認→C1最小host・読取→C2製品経路検証→C3初回S7現在値表示を優先する。記録clientの残りはC4、実SQLiteとHistoryはC5、連続運用はC6へ分けた。

PR #88はworkへ統合済み（`a23ae4c`、push／PR CI各全7ジョブ成功）。d2a台帳を再実装せず、Observationのd2b以降を初回読取の前提にしない。今回の変更は計画・索引・再開条件・実装状況の整理で、実Hub接続・C0のshell選定・認証の修正完了は未確認。過去のSOAK中の検証記録は保持した。

## 記録wireの元call配送台帳（H5d4c4c-prep2d2a、2026-11-05）

設計[PR #87](https://github.com/tyaro/temp-scada/pull/87)はworkへ統合済み（`a3dd209`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41950704041)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41950777284)全7job成功、head `19f3169` の自動レビュー指摘・未解決なし）。[Astraの採用設計](../design/runtime/historian-recording-wire-delivery-ledger.md)に沿い、Lease／Admission／AdmissionInspection／Cancelの四元callとCallInspectionを扱うpure TS台帳を実装した。

固定Scope・kind別ID・opaque tokenへ元要求全文を束縛し、不変な元terminalと、論理query／個々のattemptを分離する。元begin時にQ＋R＋1024bytesと初回probeのI＋R＋2048bytes、query／attempt各1creditを原子予約する。mutation6MiBとread2MiBを分離し、初回creditを後続登録へ貸さず、使用済み履歴と未使用creditを返却しない。

正常なattempt返信を保存してから元terminalへ適用し、元返信との矛盾でもattemptを保持する。競合後のduplicateは保存済みflagsを返して再適用しない。pending／notFound／unavailableは当該attemptだけの正常返信で、元call未回収を解消しない。元unknown返信を後のaccepted知識で書き換えず、元terminal未判明件数を実HTTP／IPCの物理終了や新送信資格へ置き換えない。

61共通シナリオを実台帳へ流し、独立Q/R/I oracleのexact／1不足、read枯渇後の既予約probe、reserved IDの保護、R/I故障注入、全parse入口のprototype／descriptor再入を確認した。getterはowned/frozen本文を共有し、poll cacheを再生成しない。通常App／coordinator／port、既存receiver、Rust／wire/schema／Project0.37.0／DB7／H1／SDK／Banto・依存は変更しない。

検証: TS全10,081件（新規95）、型0error/0warning・build、関連Chromium15件（新規1）、全体Prettier・変更文書リンク／anchorと差分。Astraの最終read-onlyコードレビューに修正必須所見はない。Rust source変更はなく、Rustを含む全体回帰はReady for Review PRのpush／PR CIで確認する。

次はObservationのpendingから結果への進行と各attemptを扱うprep2d2bの詳細設計。照会自身の応答喪失は未回収を保持してrepeatをBusyにする有限モデルであり、再帰照会・無期限運用・Promise adapter／local-v2／実transport／認証／native・P3bは後続とする。

## 記録wireの元call配送台帳設計（H5d4c4c-prep2d2a、2026-11-05）

prep2d1の[PR #86](https://github.com/tyaro/temp-scada/pull/86)はworkへ統合済み（`c572081`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41946398145)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41946467473)全7job成功、head `18c9d00` の自動レビュー指摘・未解決なし）。[Astraの元call配送台帳設計](../design/runtime/historian-recording-wire-delivery-ledger.md)で、正常元返信の保存と明示的な回復照会をpure TSの有限台帳へ分離する。

最初のprep2d2aはLease／Admission／AdmissionInspection／Cancelの不変元callと、そのcallに束縛したCallInspectionまでとする。Attach／Controlは既存receiverの専用経路を維持し、pendingから結果へ進むObservationはprep2d2bへ分ける。同じ論理照会と個々の送受信attemptを区別し、照会の正常pending返信から元callの回収・未実行・操作資格を合成しない。

元recordのQ＋R＋1024bytesと初回query／attemptのI＋R＋2048bytes、query／attempt各1枠を元begin時に原子予約する。mutation6MiBとread2MiBを分離し、未使用creditや正常終了後の予約も返却しない。初回回復分を後続登録へ貸さず、再照会は残容量内で明示登録する。元terminalとattemptの正常返信を二段階で保存し、元返信との矛盾があっても正常attemptは維持する。

今回は詳細設計のみ。通常App／coordinator／local port、receiver／Rust／wire schema／Project0.37.0／DB7／H1／SDK／Banto・依存を変更しない。実transport／認証／native／製品hostとP3bは保留する。次実装は保存・照合・pollまでとし、Promise配送や新送信schedulerへ拡張しない。

文書変更として対象Markdownと全体Prettier、相対リンク1,011件／anchor229件、差分を確認した。Astraとrootの最終整合レビューに修正必須所見はない。ローカル全体試験は繰り返さず、Ready for Review PRの全体CIで回帰を確認する。

## 記録wireの表示・元返信読取（H5d4c4c-prep2d1、2026-11-05）

設計[PR #85](https://github.com/tyaro/temp-scada/pull/85)はworkへ統合済み（`16cf2e3`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41892046902)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41892113807)全7job成功、head `5f92c76` の自動レビュー指摘・未解決なし）。[Astraのclient境界設計](../design/runtime/historian-recording-wire-client-boundary.md)に沿い、receiver自身へ`currentDisplay()`／`attachTerminal()`／`controlTerminal()`を実装した。

表示はcommit済みのowned状態だけから作り、未受信・現行購読・保持している以前の観測を区別する。epoch／owner終了／native回復要求／認可喪失／配送切断／受信停止を別軸で保ち、操作資格や時刻の鮮度を生成しない。ownerClosed control後の古いsnapshot.closed=falseを本文のまま保持し、上位sticky事実とlastKnownを併記する。

元Attach／Control返信はopaque tokenで非破壊に取得する。既存request／reply本文をfreeze済み参照のまま共有し、読取でquota・未回収件数・poll cacheを変更しない。元ACKが正常なら表示更新の容量不足・矛盾の後も取得でき、退役・切断・dispose後も回収を続ける。更新中のgetterはbusyで拒否し、current／currentDisplayは更新前のcommit済みcacheを返す。

追加19シナリオと境界試験をunit／Chromiumで実receiverへ流した。既存59シナリオも各stepで元ACK全文・pending／terminal・旧表示不変を照合する。native dispatchやPromise完了を表示から合成しない。通常App／coordinator／local port、Rust／wire/schema／Project0.37.0／DB7／H1／固定SDK／Banto・依存は維持する。

検証: TS全9,986件（新規34）、型検査0error/0warning・build、関連Chromium14件（新規1）、全体Prettierと変更文書リンク／anchor・差分。Astraの最終read-onlyレビューに修正必須の所見はない。Rust source変更はなく、Rustを含む全体回帰も成功した。[PR #86](https://github.com/tyaro/temp-scada/pull/86)はworkへ統合済み（`c572081`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41946398145)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41946467473)全7job成功、head `18c9d00` の自動レビュー指摘・未解決なし）。

次はprep2d2の有限な元call配送台帳について、具体型・保存上限・回復read枠と物理callの関係を詳細設計する。snapshot64件/8MiBとcall8MiBは返却しない有限モデルのまま。通常App接続・local-v2、認証・実native・製品hostとP3bは別工程とする。

## 記録wireの表示・元返信読取境界の設計（H5d4c4c-prep2d、2026-11-05）

prep2cの[PR #84](https://github.com/tyaro/temp-scada/pull/84)はworkへ統合済み（`cec4ab0`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41887023933)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41887065368)全7job成功、head `8454f0b` の自動レビュー指摘・未解決なし）。[Astraのclient境界設計](../design/runtime/historian-recording-wire-client-boundary.md)で、receiverからの表示と元call返信の読取を段階化した。

次のprep2d1は`currentDisplay()`による純粋な表示projectionと、`attachTerminal()`／`controlTerminal()`による元Attach／Control返信の非破壊読取までとする。ownerEpoch／closed／ownerBlocked／認可喪失／配送状態と受信停止を分け、旧世代のlastKnownを現行subscriptionの状態へ戻さない。表示は操作資格を返さず、snapshotやframeから元Promiseの完了を合成しない。

今回は詳細設計のみ。既存local port／coordinator／通常Appとreceiverの実装は変更しない。他の元call配送とlocal操作契約の改版、製品接続は後続工程に分ける。有限履歴64件/8MiBとcall8MiBの制限、Project0.37.0／DB7／H1／wire・schema／固定SDK／Banto・依存、実native／認証／P3bの保留を維持する。

文書変更のためローカル全体試験は繰り返さず、対象Markdown・全体Prettier、相対リンク1,000件／anchor229件と差分を確認した。Astraとrootの最終整合レビューに修正必須の所見はない。Ready for Review PRの全体CIで回帰を確認する。

## 記録wireの純粋receiver実装（H5d4c4c-prep2c、2026-11-05）

設計[PR #83](https://github.com/tyaro/temp-scada/pull/83)はworkへ統合済み（`7400ab2`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41876216620)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41876301076)全7job成功、head `453e18a` のレビュー指摘なし）。[Astraの採用設計](../design/runtime/historian-recording-wire-receiver.md)に沿い、固定Scope・private世代token・poll型の純粋TypeScript receiverを実装した。

元callの正常ACK保存とsnapshotの正式化を分け、表示側の矛盾・容量不足でも元terminalを保持する。ACK前のstateは全有限履歴を保持してrevision昇順で原子的に昇格し、controlは別slotで保持する。同revisionは全文比較し、未知低revisionはresync、既知低revisionの完全重複はHを戻さず許可する。Scope履歴は世代を跨ぎ、subscriptionRefを別世代へ再束縛しない。

切断・退役・dispose後も元replyを回収でき、未回収attach/controlがある間は新attachを拒否する。closed／ownerBlocked／認可喪失／配送切断と受信faultを分け、全mutationをdescriptor検査前から再入guardで保護する。共有59シナリオをunitとChromiumで同じ実装へ流し、独立予算oracle・境界・ownership・全mutationへの再入も検査する。

保持はsnapshot正式＋provisional合計64件/8MiB、requestと最大replyの先取りを含むcall合計8MiBで、返却/GCは行わない。通常例の4回目attachは容量拒否となり、長時間streamの無期限運用は保証しない。既知証拠を失わず有限停止する初回実装である。

通常App／coordinator／local portと実native・transportは未接続。次はwire→local表示契約と元call配送の詳細設計を行い、接続可否を判断する。Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存、P3bの保留を維持する。

検証: TS全9,952件（新規113）、型検査0error/0warning・build、関連Chromium13件（新規1）、全体Prettier・変更文書リンクと差分。Rust source/schema/依存は変更せず、Rust全体検証もPR全体CIで成功した。Astraの最終read-onlyレビューに修正必須の所見はない。[PR #84](https://github.com/tyaro/temp-scada/pull/84)はworkへ統合済み（`cec4ab0`）。[push CI](https://github.com/tyaro/temp-scada/actions/runs/41887023933)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41887065368)はともに全7job成功、head `8454f0b` の自動レビュー指摘・未解決なし。

## 記録wireの受信frame設計（H5d4c4c-prep2c、2026-11-05）

prep2b5aの[PR #82](https://github.com/tyaro/temp-scada/pull/82)はworkへ統合済み（`cc2bed9`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41871519106)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41871618502)全7job成功、head `212a8d2` のレビュー指摘なし）。[Astraの受信器設計](../design/runtime/historian-recording-wire-receiver.md)で、固定scopeとローカル世代ticketに束縛した純粋TypeScript receiverの境界を定めた。

attach ACK前のstate／control、同revisionの全文一致と矛盾、既知の古い重複、明示再attachと旧世代の後着を扱う。未知の低revisionは正当な配送順逆転でもresyncを要求する保守的な方針とし、nativeの巻戻しや未実行とは断定しない。履歴は有限予算で保持し、容量不足やprotocol faultで既知の証拠を消さない。

receiverはcallback・I/O・Promiseの完了処理を持たないpoll型のprojectionで、記録操作registryをTSへ複製しない。closed／native ownerBlocked／認可喪失／配送切断と受信器faultを別に扱う。今回は詳細設計のみで、receiver実装と共有fixtureは後続。現local portにはownerEpoch・closed・ControlFrame等がないため、通常App／coordinatorへそのまま接続しない。Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存、実接続とP3bの保留を維持する。
Astraの最終read-only整合レビューに必須所見はない。今回は文書変更のみのためローカル全体試験は再実行せず、全体Prettier・相対リンク・差分を確認し、Ready for Review PRの全体CIで回帰を確認する。

## 記録registryの複数scope資源モデル（H5d4c4c-prep2b5a、2026-11-05）

[Astra設計](../design/runtime/historian-recording-registry-global-budget.md)に沿い、scope登録時に容量と購読枠を全量予約する純粋Rust domainを実装した。全体16MiB・購読32・scope32、scope最大8MiBを縮小設定でき、既定scopeは2件まで。既存RegistryModelを内部所有し、25のtyped APIを借用facadeから転送する。可変modelの持ち出しや独立時計、貸借・closeでのdomain予約返却は提供しない。

resource／ownerRefの二重照合とprincipal束縛、初期mode／全limitsの不変再送、共通仮想時計のsticky逆行、sealと個別close・ticket Dropの区別を維持する。容量満杯でも既登録scopeの回復read・将来completionを保存し、別scopeの新規予約で証拠を失わない。設計[PR #81](https://github.com/tyaro/temp-scada/pull/81)はworkへ統合済み（`d55cbf3`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41865318059)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41865385671)全7job成功、head `6837461` のレビュー指摘なし）。

境界14件と型の持ち出し・独立時計を拒否するcompile-fail2件を追加した。既存289シナリオは単独／domain両経路で実行し、各domainケース後の登録exact再送も元ticket／初期資格／現在stateを変えない。TS／browserは既存DTOの契約とApp保存不変を確認する。

Rust workspace703件（新規unit14＋compile-fail2、child workerの再実行2件は別）、TS全9,839件、型検査0error／0warning・build、関連Chromium12件、Clippy全target `-D warnings`／rustfmtが成功した。Astraの最終read-only整合レビューに必須所見はない。全体Prettier・変更文書の相対リンクと差分を確認し、Ready for Review PRで全体CIを確認する。

次は受信frameの順序・同revision矛盾検出の詳細設計。domainは純粋simulationで、実host全体の資源やnative排他の実装とはしない。実adapter／hostとP3bは保留し、Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存と通常Appを維持する。

## 記録registryの複数scope資源設計（H5d4c4c-prep2b5、2026-11-05）

prep2b4bの[PR #80](https://github.com/tyaro/temp-scada/pull/80)はworkへ統合済み（`64efdee`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41859800728)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41859869176)全7job成功、head `5f99cf9` の自動レビュー指摘なし）。[Astraの複数scope設計](../design/runtime/historian-recording-registry-global-budget.md)で、単一scopeモデルの外に全体16MiB・購読32枠を持つ純粋Rust domainを置く境界を定めた。

scope登録時に設定容量と購読枠を先取りし、各scopeの回復read専用枠と受付済み処理の将来保存を守る。既定8MiBのscopeは2件までで、縮小設定なら増やせる。未使用容量の貸借とcloseによる枠の再利用は行わない。同じ模擬resource／ownerRefを別principalやepochで登録し直して旧不明状態を迂回させない。

既存RegistryModelを内部所有し、段階遷移は借用facadeから再利用する。domainは実native ownerの共有や物理dispatcherの排他を保証しない。今回は詳細設計のみで、複数scopeの実行コードは後続PR。Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存と通常Appを維持し、実adapter／host接続とP3bは保留する。受信frameの順序・同revision矛盾検出は別工程である。
Astraの最終read-only整合レビューに必須所見はない。今回は文書変更のみのためローカル全体試験は再実行せず、全体Prettier・相対リンク・差分を確認し、Ready for Review PRの全体CIで回帰を確認する。

## 記録registryの明示的な次workflow受入（H5d4c4c-prep2b4b、2026-11-05）

[Astraの詳細設計](../design/runtime/historian-recording-registry-workflow-renewal.md)に沿い、正常終端した現在predecessor ticketと同run資格の明示宣言による次workflow予約をRust純粋モデルへ追加した。設計[PR #79](https://github.com/tyaro/temp-scada/pull/79)はworkへ統合済み（`0f00a77`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41853212194)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41853281324)全7job成功、同headレビュー指摘なし）。

旧record・ID・元要求・結果・使用済みbytesとprojection high-water／未消費revisionを保持する。creation種別・predecessor・資格・全文が同じ再送はcurrentを動かさず、旧ticketの新操作や旧applyへの新readを拒否する。正常pauseまたはCleanJoined宣言を履歴全体で保持し、同runを宣言だけでRunningへ戻せない。未終端call・未知knowledge・未回収の観測／取消・readUncertain・recoveryの停止も維持する。

各workflowへ初回を含む1024bytesの管理費用と四段階の将来枠を累積予約する。caller／native IDは別会計を保ちつつ、拒否・期限切れattemptを含む全履歴で衝突を防ぐ。新50シナリオ947ステップ・10境界試験と既存239シナリオを確認し、154期待DTO・全入力をTS／browserの既存validatorへ照合する。

Rust workspace687件（新規11、child workerの再実行2件は別）、TS全9,839件（新規205）、型検査0error／0warning・build、関連Chromium12件（新規1）、Clippy全target `-D warnings`／rustfmtが成功した。Astraの最終read-onlyレビューに残る必須所見はない。全体Prettier・変更文書の相対リンクと差分を確認し、Ready for Review PRで全体CIを確認する。

複数scope allocatorと受信frameの順序・同revision矛盾検出は後続。実native／host接続とP3bは保留し、Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存と通常Appを維持する。

## 記録registryの次workflow受入設計（H5d4c4c-prep2b4b、2026-11-04）

prep2b4aのPR #78をworkへ統合（`238d82c`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra主設計の[次workflow受入](../design/runtime/historian-recording-registry-workflow-renewal.md)で、正常な現在predecessor ticketと、毎回の同run資格宣言による明示更新を具体化した。nativeのIdle／CompletedとsupervisorのRunning／clean Joined管理資格を照合し、DTOの正常終了だけで物理run状態を確定しない。

旧workflowを有限台帳へ保持してcurrentだけを移し、全ID・使用済み保持容量・未消費revision creditとprojection high-waterを引き継ぐ。旧ticketの読取・exact再送と新送信を分け、別predecessorからの分岐や旧changeRefの再束縛、旧workflowへの新reconcileを拒否する。自動resume／rearm／epoch交換による未知・recoveryの消去は追加しない。

今回は設計文書のみで、実行コード・通常App・wire／schema・Project0.37.0／DB7／H1／SDK／Banto・依存を変更していない。実接続とP3bは保留する。Astra設計とrootのnative／既存モデル照合を経て、整形・相対リンク・差分を確認し、Ready for Review PRの全体CIで回帰を確認する。

## 記録registryの単一workflow予約と段階進行（H5d4c4c-prep2b4a、2026-11-04）

設計PR #77をworkへ統合（`84b325b`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra設計の[prep2b4a](../design/runtime/historian-recording-registry-workflow-model.md)として、単一候補の全段階予約、lease時のattempt ID束縛、明示preflight／pause／apply／discardを実装した。元call未終端とcompletionを分離し、typed RejectedとAccepted後failed/notDispatchedのphaseを区別する。

固定約2MiBの一律admission予約を要求由来のlifetime上界へ両modeで統一した。独立reconciliation IDをread admissionと原子登録し、管理用256bytesだけをread枠へ加算する。既存四fixtureの容量期待を更新し、全192シナリオを維持した。新47シナリオ597ステップと10境界試験で、初回discard保護、retry追加枠、三次元投影境界、ID／revision overflow、fake native ID衝突と別model ticketを確認する。

Astraの初回レビューでphase表示の優先順位差を確認し、close／ClockFaultとsticky recoveryを優先し、元call終端後のunknown completionをUncertainとする回帰を追加した。最終read-onlyレビューに必須所見はない。正常終端後の次workflow、実native／host接続とP3bは後続であり、Project0.37.0／DB7／H1／schema／SDK／Banto・依存を維持する。

Rust workspace676件（新規11、child workerの再実行2件は別）、TS全9,634件（新規140）、型検査0error／0warning・build、関連Chromium8件（新規1）、Clippy全target `-D warnings`／rustfmtが成功した。Astraの最終read-onlyレビューに必須所見はない。全体Prettier・変更文書の相対リンクと差分を検査し、Ready for Review PRで全体CIを確認する。

## 記録registryのworkflow予約・段階進行設計（H5d4c4c-prep2b4、2026-11-04）

prep2b3のPR #76をworkへ統合（`0ffde65`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra主設計の[workflowモデル](../design/runtime/historian-recording-registry-workflow-model.md)で、既存のAccepted後保守停止を段階的に置き換える条件を定めた。最初に単一候補の明示段階進行と全段階予約を実装し、正常終端後の次workflow解禁を別段階へ分ける。

現行の固定予約では4admissionがmutation6MiBを超える問題を確認した。既知request由来の保持上界で4操作分を独立に予約し、applyの確定未受理後も初回discardを保持する。再試行は追加枠を使い、read専用予算を借りない。元call終端・受付知識・操作completionを独立に扱い、receiptや取消ackから物理静止・回復解除を合成しない。

独立reconciliation ID台帳もb4aで両modeのread admissionへ原子登録する設計とした。同admissionのexact再送は再登録せず、別admissionでのID再使用を拒否する。

今回は設計文書のみで、実行コード・wire／schema・Project0.37.0／DB7／H1／固定SDK／Banto・依存を変更していない。実native／host接続とP3bは保留する。

Astraの最終レビューとrootのnative／coordinator照合を完了した。文書の整形・相対リンク・差分を確認し、コード変更のない設計区切りのためローカル全体試験は再実行せず、Ready for Review PRの全体CIで回帰を確認する。

## 記録registryモデルのsnapshotと購読（H5d4c4c-prep2b3、2026-11-04）

prep2b2のPR #74をworkへ統合（`3c2c87b`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra主設計の[prep2b3](../design/runtime/historian-recording-registry-subscription-model.md)として、完全snapshotの原子的attach、不変元返信、最新一件state slotと独立control slot、明示detach／reconnectを実装した。古いunknown／nullを後着証拠で変えず、遅いsubscriberには最新の完全snapshotだけを保持する。

future projectionのbyte／node／depth保守上界とrevision creditを受付前に予約し、read予算枯渇後もcompletion・closeを公開できる。新48シナリオ293ステップと既存144シナリオをRustで実行し、TS／browserは141期待DTOの既存契約・所有とApp保存不変を確認する。旧三fixtureのread予算期待へinitial descriptor 1KiBを加算し、未対応Attach例は未登録notFoundへ更新した。受信state machine、workflow credit、複数scope allocatorと実接続は後続であり、Project0.37.0／DB7／H1／schema／SDK／Banto・依存とP3b保留を維持する。

Rust workspace665件（新規7、child workerの再実行2件は別）、TS全9,494件（新規191）、型検査0error／0warning・build、関連Chromium7件（新規1）、Clippy全target `-D warnings`／rustfmtが成功した。Astra最終read-onlyレビューに必須所見はない。全体Prettier・変更文書の相対リンクと差分を検査し、Ready for Review PRで全体CIを確認する。

## 記録registryモデルの取消と不変ack（H5d4c4c-prep2b2、2026-11-04）

prep2b1のPR #73をworkへ統合（`fb7bf08`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra主設計の[prep2b2](../design/runtime/historian-recording-registry-cancel-model.md)として、受理前取消登録・模擬通知・元call終端を分離した。通知はhandleごと高々一回、未知refのbindingは不変、pauseJoinのstopは撤回しない。CallInspectionはfinishまでpendingで、後から元ackを回収する。

alreadyCompletedは論理的な保存済みcompletionだけを表し、unknown静止やreadUncertainの物理終了を証明しない。取消によって元admission・操作結果・観測slot・sticky recoveryを変更しない。cancel ID4096・未終端1の上限と、read枠からrequest実測＋既存最大reply上界の固定予約を追加した。

新41シナリオ415ステップと既存55＋48シナリオをRustで実行し、TS／browserは同じ期待DTOの独立validator適合・所有・App保存不変を検証する。既存prep2aの未対応original例は、今回対応したCancelから未対応Attachへ置き換えた。schema・Project0.37.0／DB7／H1／SDK／Banto／依存版と通常Appを変更しない。

Rust workspace658件（新規6）、TS全9,303件（新規208）、型検査0error／0warning・build、関連Chromium6件（新規1）、Clippy全target `-D warnings`／rustfmt、全体Prettier・変更文書10件の相対リンク955箇所・差分検査が成功した。Astra最終read-onlyレビューに必須所見はない。snapshot／subscription・再接続、全workflow予約・複数scope allocatorと実native接続は後続で、P3b保留を維持する。

## 記録registryモデルの不変結果と観測（H5d4c4c-prep2b1、2026-11-04）

prep2aのPR #72をworkへ統合（`d1ba233`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra主設計の[prep2b1](../design/runtime/historian-recording-registry-observation-model.md)として、private model-bound handle ticket、不変operation／read completion、read-only観測を実装した。read Acceptedは既存apply handleと元全文に束縛し、元completionの証拠がないconfirmedや回復要求の後退を拒否する。

元unknown返信・受付知識・completionを別に保持し、readUncertainとreceiptFoundを元applyの静止や再送許可へ変換しない。観測はoperation/read各4096 ID・未回収pending各2。未知refのunavailableは不変で、ready結果の回収時だけその観測slotを解放する。新mutationの保守blockとP3b保留を維持する。

受付前の固定予約へoperation958464bytes／read512KiBのcompletion分を加算した。観測には元requestだけを保持・課金し、terminal payloadはhandleの一個の不変completionから返す。既存55シナリオの容量期待値も新予約へ更新した。新規48シナリオ480ステップをRustで実行し、TS／browserは同じ期待DTOの既存validator受入・所有とApp保存不変を確認する。

Rust workspace652件（新規6）、TS全9,095件（新規184）、型検査0error／0warning・build、関連Chromium5件（新規1）、Clippy全target `-D warnings`／rustfmt、全体Prettier・変更文書9件の相対リンク946箇所・差分検査が成功した。Astra最終read-onlyレビューに必須所見はない。取消・購読／再接続・workflow credit・複数scope allocatorと実native接続は後続であり、Project0.37.0／DB7／H1／SDK／Banto／依存版は変更しない。

## 記録操作registryの純粋状態モデル（H5d4c4c-prep2a、2026-11-04）

prep1のPR #71をworkへ統合（`bbc5359`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra主設計の[prep2a](../design/runtime/historian-recording-registry-model.md)として、仮想単調clockとlease、受付前の原子登録、模擬受付証拠、元callの不変終端とread-only照会をRustへ実装した。unknown元返信と後のaccepted知識を分離し、期限・principal／epoch・role・ID・bytesの境界を検証する。

retained本文は単一scope8MiB以内、read専用2MiBとmutationを分ける。admissionはrequest実測＋512KiB×2を固定予約し、knowledgeと元terminalを双方保持する。同値再送／二重proof／二重終端で二重課金しない。独立の保守meterを既存walkerから公開し、入力limitが最大4MiB／196608nodes／depth96を超える前に拒否する。

共通55シナリオ・201ステップの実遷移とDTO transcriptをRustで照合し、TS／browserは同じJSONの既存契約・不変所有・通常App保存不変を確認する。Astraレビューでraw scopeのbounded検査をjson!複製前へ移し、深さ・byte・nodeの回帰試験を追加した。最終レビューに必須所見はない。

Rust workspace646件（新規14）、TS全8,911件（新規83）、型検査0error／0warning・build、関連Chromium4件（新規1）、Clippy全target `-D warnings`／rustfmt、全体Prettier・変更文書8件の相対リンク938箇所・差分検査が成功した。Accepted／未確定後の新mutationは保守blockし、結果観測／cancel／snapshot・subscriptionとworkflow全段階予約はprep2bへ残す。実native・製品host・認証は未接続。Project0.37.0／DB7／H1／SDK／Banto／依存版とP3b保留は維持する。

## 記録操作wireの純粋JSON契約（H5d4c4c-prep1、2026-11-04）

設計PR #70をworkへ統合（`e0ab72b`、PR／push CI全7job成功、同headレビュー指摘なし）。Astra設計に沿い独立wire v1の14root、Rust／TS owned検証と全文／scope／subscription照合、最大replyの純粋容量検査を実装した。元call照会の対象を有限にし、従来c4a／d4a／H5a／d3の独立検査を維持する。

未知OperationResultのcompact→保守上界を958464bytes、snapshotを1MiBとして加算し、照会replyの上界3211264bytes／102400nodes／depth82を独立4MiB profile内で確認する。closureは公開validator・実registry・架空snapshotを使わない。共通受理406、全文一致6・相互照合12・会計境界40・容量10と、既存c4a924／H5a139／d3 target447を受け入れる。

Rust workspace632件（新規6）、TS全8,828件（新規1,991）、型検査0error／0warning・build、関連Chromium9件（新規3、拡張fixture後も新規3を再確認）、Clippy全target `-D warnings`／rustfmt、全体Prettier・変更文書6件の相対リンク796箇所・差分検査が成功した。Astra最終read-onlyレビューに必須指摘はない。通常App・既存local port・native owner・Project0.37.0／DB7／H1／固定SDK／Banto／依存版は維持し、実lease発行・registry adapter・native配送・製品hostとP3b保留を分離する。

## 記録操作wire・hostの接続前設計（H5d4c4c、2026-11-04）

c4b実装のPR #69をworkへ統合（`2643726`）。PR／push CI全7job成功、最終headの自動再レビュー指摘なしを確認した。Astra主設計でlease／結果観測／取消／完全frameと再同期、有限registryとhostの所有境界を文書化する。

上流固定snapshotと採用済み統合設計に合わせ、SCADA server coreの独立とアプリ埋込host 1を実host／shellの選定から分離する。次の独立区切りは純粋wire JSON検証c4c-prep1であり、今回の文書をschema実装、製品hostの提供やP3b解除とは扱わない。

## 非同期coordinator／monitor／UIのlocal実装（H5d4c4b、2026-11-04）

設計PR #68はworkへマージ済み（`e23bea9`、PR／push CI全7job成功）。Astra設計に沿い、Appより長寿命の外部共有root、test-only port、任意注入client・通常Appの三段階操作／受付照会／結果照会を追加した。同期経路を保ち、二重注入・異mode交換でも旧監視を常設保持する。

正常unknownからの明示照会による復帰と、未完了／reject／不正応答での有限停止を分ける。Astraレビューでlocal IDの末尾改行と、lease拒否後のretryが後続apply／discardの予約を消費する点を修正した。五role各4096、stage初回予約とretry追加枠、mutation満杯での独立readを受け入れる。新規単体100件、TS全6,837件、型検査0/0・build、新規Chromium16件／同期回帰13件、全体整形・変更文書9件リンク・差分を確認。Astra最終レビューに必須未決なし。実lease発行／native接続／製品transport・認証は追加しない。

PR #69の自動レビューで選択client交換時の旧view退役漏れを修正し、検査・pause・applyの回帰を追加した。lease解決とprop交換の同一turn再現からlive props qualificationを追加し、effect前送信も止める。照会・取消の通知中にreadUncertainへ変化した場合も送信直前に再検査する。未送信の取消中止で送信済み枠を消費しないよう修正し、再open／再接続後の明示取消も受け入れる。結果照会cacheの重複と古いunknownを冪等・単調に統合し、後着の元operation静止確認を保持する。callbackの再入・throw／非booleanは送信資格へ変換せず、元owner観測を継続する。

## 非同期monitor／UIの詳細設計（H5d4c4b、2026-11-04）

c4a実装のPR #67はworkへマージ済み（`1370d4c`、PR／push CIとも全7job成功、同head自動レビュー指摘なし）。Astra主設計で、外部共有coordinatorと非JSON test-only port、受付中／不明・native結果・read静止・呼出終了の分離、旧対象保持と安全な切替を文書化した。

今回は設計文書のみ。既存同期serviceと通常Appを変更せず、次の実装PRでc4aのJSONを使うlocal coordinator／monitor／UIを受け入れる。実lease発行・native adapter・製品transport／認証は後続。各format／依存版と、実Hub／S7／本番DB・上流・資格情報の保留を維持する。

## 非同期admissionの共通JSON検証（H5d4c4a、2026-11-04）

設計PR #66はworkへ統合済み（`eef9316`）。Astra設計に沿い、受付と受付照会、read障害の五rootを独立schema・Rust／TS owned検証へ実装した。全文echo・stage／ref一致、既存nested契約と、各要求から最大返信を構築できる容量を検査する。受理924・一致15・既知照合6・会計境界12・容量5を共有し、H5a139・d3 target447・対象d4a353も内包した。

AstraレビューでRustの小予算検査がInspectionReplyを迂回していた点を修正し、全九分岐と最大found返信のbyte／node境界を確認した。外側512KiBの有効巨大要求を捏造せず、構造JSONの外側境界と、同経路への試験用小予算によるclosure検証を区別する。

Rust workspace626件（新規8）、TS全6,737件（新規1,903）、関連Chromium6件（新規3）、型検査0error／0warning・build、Clippy全target `-D warnings`／rustfmtが成功した。Astra最終read-onlyレビューに残る必須指摘はない。

c4b monitor／UI・native adapter・実lease／transportは後続。各format／依存版と既存同期service・通常Appを維持し、実Hub／S7／本番DB・認証／上流の保留も変えていない。

## 記録操作の非同期bridge境界設計（H5d4c4、2026-11-04）

c3実装のPR #65はworkへマージ済み（`658bb5b`、PR／push CIとも全7job成功、同head自動レビュー指摘なし）。Astra主設計で、一般IPCの非同期受理を既存同期serviceへ偽装しない接続契約を文書化した。admission応答喪失と未dispatch拒否、native期限leaseとJSの論理timeout、元ownerの寿命・結果照会・有限保持を分離する。

今回は設計文書のみ。次のc4aで共通DTO／schema／Rust・TS pure検証を実装し、c4bのmonitor／UI受入を経て、host選定とP3b再開条件に沿った接続を進める。通常Appのnative接続・実lease発行・製品transport／認証は未実装。各format／依存版、実Hub／S7／本番DB・上流と資格情報の保留は維持する。

## 同owner内の明示結果照会のRust実装（H5d4c3、2026-11-04）

設計PR #64はworkへ統合済み（`cd6257a`）。Astra設計に沿い、元apply opaque handleへのreconcile、独立した有限read registry、同Supervisorの既存reader loan／join、d4a DTO投影とlatest／lastAppliedの単調統合を実装した。元completionと元quiescenceは変えず、notFoundでも再送を許可しない。

単体25件・公開API／実SDK loopback結合1件を追加。実commit後の応答喪失／panicからのFound、実出力予算rollbackと保存証拠破損、過去head／元要求echo、実blocking readの取消／期限と正常join後再照会、owner Drop／Runtime／poisonと資源保持を確認した。FULL原子性は既存Historian試験、ownerの型付き注入は別範囲として扱う。

Rust workspace618件（新規26）、Clippy全target `-D warnings`／rustfmt、既存の共通契約・操作workspaceのChromium16件が成功した。Astraの最終read-onlyレビューに必須指摘はない。

JS bridge／通常Appへのnative接続・回復gate解除は後続。各format／依存版・本番／上流の保留は維持する。

## 同owner内の明示結果照会の詳細設計（H5d4c3、2026-11-04）

PR #63はworkへマージ済み（`7a6eca5`）。PR／push CIとも全7job成功、同headの自動レビューは指摘なし。Astra主設計で、c2の元apply handleとc1 receipt readerをつなぐ明示reconciliationを文書化した。元要求の全文echo、同reader loan／join、read自身の静止と元apply静止の分離、immutable completionとlatest／lastAppliedの単調統合、回復gateと有限保持を定める。

今回は設計文書のみ。c3のnative公開API・read driver・投影／状態統合は未実装で、次の実装PRへ分ける。JS bridge・通常Appへのnative接続と製品transportは後続、Project0.37.0／DB7／H1／SDK／Bantoと各依存版を維持する。実Hub／S7／本番DB・接続設定／資格情報・上流は変更しない。

## 記録操作の共有native owner実装（H5d4c2、2026-11-04）

設計PR #62はworkへマージ済み（`35290a1`）。Astra設計に沿い、共有native owner・受理前registry・preflight／明示pause/join／同候補applyとd4a投影をRust libraryへ実装した。管理ownerとclient寿命を分け、四枠credit予約、一実行／queueなし、Supervisor返却後の終端公開、同期discardと回復gateを伝えるhandoffを提供する。

Runtime未pollでの終了やpanic、owner終了、source shutdown異常、投影不能時にも元handleと有限evidenceを保持し、新mutationを止める。Replayはapply成功へ昇格させず、整数表記をnative変換しても元Value／member順のechoを保持する。30件の単体と公開API／mock SDK2件を追加し、実記録継続・明示停止／join・apply後の非再開と履歴不変まで検証した。

Rust workspace592件（新規32）、Clippy `-D warnings`／rustfmt、既存共通Chromium3件が成功。Astraの最終read-onlyレビューに必須修正はない。実SQLite FULLの原子性はHistorian既存試験、owner側のFULL伝播／latchは型付きprivate worker注入で担保する。runtime dev-dependencyとして既存pin rusqlite0.41.1を再利用し、production依存・各format／依存版を変えていない。

c3の同owner内reconciliation、JS bridge、製品transportは後続。通常Appと実Hub／S7／本番DB、認証には接続していない。全体CIはReady for Review PRで確認する。

## 記録操作の共有native owner詳細設計（H5d4c2、2026-11-04）

PR #61はworkへマージ済み（`b9f9d26`）。Astra主設計で、c2の管理owner／共有client、同期受付とnative実行開始の区別、単一dispatcher、元run/contextとopaque handle、有限registryと三段階投影を具体化した。今回は設計PRを先行し、共有ownerからapply receiptまでを一つの実装PRで受け入れる。c3の結果照会は別に残す。

root／Astraレビューで、新workflow受理時の四枠credit予約、owner受付後のnative拒否による旧候補残存、返却済みSupervisorでの同期discard、移管前のowner-only回復要求のnative gateへの反映と有限evidenceを整理した。client／waitのDropで操作を取消さず、外部ownerの終了とは区別する。c3 readのborrowed joinとの接点、資源を失った場合の限界、別clockの境界も記録した。

文書・索引・計画のみを更新し、native owner実装・JS bridge・製品transportは追加していない。各format／依存と通常Appは維持する。検証は既存native API／d4a DTO／d4b serviceとの責務照合、Astraとrootの設計レビュー、Markdown整形とローカル参照先の確認。機能コードを変更しないため新しい機能テストは作成していない。全体CIはReady for Review PRで確認する。

## 元apply全文に対するnative receipt読取（H5d4c1、2026-11-03）

PR #60はworkへマージ済み（`bbc13b9`）。Astra設計でnative接続をc1の独立receipt読取、c2の共有native owner・受理前registry・三段階投影、c3の同owner内reconciliationに分割した。今回c1としてHistoryReaderへ`recording_plan_receipt_for_request`とsnapshot結果型を追加した。

保存request・receipt・mapping／保持版・first-use等を同snapshotで検証し、元applyのcanonical全文を照合する。同ID別内容はConflict、未登録はNone、破損・予算失敗を不在へ変換しない。現在CASや記録中の条件は再評価せず、古いreceiptを取得できる。writer移管やlatch解除を伴わず、None／Foundは物理完了・非commit確定・再送許可を表さない。

実SQLite FULLのrollback後も既存readerで不在を取得し、commit後応答喪失からreceiptを確認する。snapshot固定後の並行commit、canonical同値、元本文差、保存証拠破損、readonly authorizer、予算・取消・panic・cleanup失敗とlease寿命、8member／32originsの256行上限を検証した。Rust workspace560件（新規16）、既存共通Chromium3件、Clippy `-D warnings`／rustfmt・Markdown整形が成功。Astraの設計・実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

Project0.37.0／DB7／H1／SDK・Banto・依存と通常Appは変更しない。native owner・registryとd4b serviceへの実配送はc2/c3へ残す。実Hub／S7／本番DB、認証・製品transportの保留を維持する。

## 記録計画の操作workspace（H5d4b、2026-11-03）

PR #59はworkへマージ済み（`5c7f375`）。環境復旧後、d3と別の操作service、外部ownerを監視するApp常設monitor、通常Appの三段階UIと明示reconcileを追加した。期待版とdesired全文を固定し、検査・元run停止／join・同候補適用を独立させる。Replay／検査失敗では停止せず、適用後も自動再開しない。通常起動にはproviderを注入しない。

close／Project・service交換／disposeで取消を送らず、期限は結果待ちとして遅いreceiptを保持する。同期再入の発行gate、typed未dispatch拒否と未知の例外、immutable completionとcached最新結果、receipt／quiescence／recoveryの単調統合、正常な旧候補の元ownerへの明示discardと対象再接続を受け入れた。readのPromise異常は、正常なsubscribe結果が先着した場合も枠を解放しない。旧結果は元要求ラベルで一枠保持する。

Astraの複数回実装レビューで、通知順序・Project交換・旧候補解放・read枠の所見を修正し、最終の必須指摘はない。TS全4,834件（新規49）、関連Chromium25件（新規13）、型検査0error／0warning・build・整形が成功した。native projection、全App物理gate、受理前registryと実receipt照会はd4cへ残す。Project0.37.0／DB7／H1／SDK・Banto・依存は変更しない。全体CIはReady for Review PRで確認する。

## 記録操作・結果照会の共通検証（H5d4a、2026-11-03）

設計PR #58はworkへマージ済み（`100d99b`）。実行環境の復旧後、Astra詳細設計のContext／Change／OperationRequest・Result／ReconciliationRequest・Resultをpure schemaとTS／Rust validator、所有済みDTO・全文一致へ実装した。受理925・一致102・H5aネスト695・d3 target447を共有する。

期待版+1とPlanRef、disabledのnull、MAX_SAFE要求と増版不能の区別、stage／outcome、unknown／recovery／effectの整合を検証する。結果照会でreceiptが判明しても回復要求や物理未確認と併存できる形を保持する。memberの表示順を全文照合に含め、native canonical意味比較とは分けた。Project0.37.0／DB7／H1／SDK・Banto・依存と通常Appは変更しない。操作service／UI／native adapterと状態付きownerの検査は後続である。

Rust workspace544件（新規7）、TS全4,785件（新規2,173）、関連Chromium14件（新規3）、型検査0error／0warning・build・Clippy `-D warnings`／rustfmtが成功。Astraの最終実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

## 記録計画の明示操作契約（H5d4、設計、2026-11-03）

H5d3bはPR #57でworkへマージ済み（`7a3b5b8`）。Astra主設計で、登録済みmappingの希望設定を検査し、元runの明示pause／join後に同じ候補だけを適用する境界を詳細化した。操作serviceをreadonly inspectionから分け、UI外のownerに要求・native ticket・実行handle・receiptを帰属させる。

結果不明を未実行と扱わず、物理処理終了の証拠とcommitの証拠を分離する。初回設定／新mapping／SDK再解決・resumeは別capabilityへ分け、共通純粋契約・注入UI・native adapterの順で受け入れる。今回は設計文書と進捗・索引の同期だけで、実行コード・Project0.37.0／DB7／H1／依存と通常Appを変更していない。

検証は現native APIとの責務照合、Astra／rootの設計整合レビュー、Markdown整形とローカル文書リンク確認。実行コードを変更せず、追加の機能テストは作成していない。全体CIはReady for Review PRで確認する。

## 記録管理状態の明示照会（H5d3b、2026-11-03）

PR #56の共通契約はworkへマージ済み（`02f7273`）。AstraのH5d3契約に沿い、optional serviceを通常Appへ接続し、明示照会のreadonly管理workspaceを追加した。context／desiredとinspectをownerごとに捕捉し、一実行・最新一待機、待機を含む絶対期限、要求全文一致、Project／generation／service／open ownerの資格を維持する。

取消・期限切れ・画面／Project／service交換でも、物理readをPromise終了まで保持する。subscriber／abort再入、遅延成功、非Promiseとraw error拒否、未接続・不正context・DB部分観測を検証する。Project保存やwriter操作を増やさず、通常mainは未接続。Project0.37.0／DB7／H1／SDK・Banto・依存は変更していない。実native projection・製品接続とd4のmutable操作は後続である。

TS全2,612件（新規34）、型検査0error／0warning・build、関連Chromium24件（新規9）が成功。Astraの最終実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

## 記録管理状態の共通契約（H5d3a、2026-11-03）

設計PR #55はworkへマージ済み（`8ffe5ac`）、統合後push CIの全7ジョブ成功。Astra詳細設計のContext／Request／Responseを独立schemaとRust／TSのpure境界へ実装した。受理447・H5aネスト139・比較18・全文request9の共有期待値で、DB内整合・必須null・閉集合error・負UTC／safe整数・文字列保存・member順非依存を確認する。比較はowned入力または入口での再検証を要求し、ProjectやDBを変更しない。

共通JSONコピーのノード端点試験で、配列lengthを余分に数えていた判定を修正した。表示順・版・既存上限を保ち、編集と管理比較はpureな固定field比較を共用する。Project0.37.0／DB7／H1／固定SDK・Banto・依存は変更していない。管理UI／service／native projectionと製品接続は後続である。

Rust workspace537件（新規6）、TS全2,578件（新規617）、型検査0error／0warning・build、関連Chromium20件（新規2）が成功した。Astraの最終実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

## 記録計画の停止前チェック（H5c2a、2026-11-03）

Astra主設計の[preflight／supervisor分割](../design/runtime/historian-recording-supervisor.md)に従い、work H5b2を基準にnative read-only検査を実装した。保存済みmappingとapplyを別APIで扱い、共有prepareがwriteと同じ再送／版／本文／予約／容量を検査する。稼働中sessionだけを候補として許容し、writerを止めたり成功commitを生成したりしない。既存reader lease上限とsnapshot cleanupを維持し、停止・設定変更・再開の制御は後続へ分けた。

新規native14件を含むRust workspace451件、Clippy／rustfmt、既存H1／desired契約のChromium8件と全体Prettier・文書リンクが成功した。記録中の同snapshot、replay／競合／容量、32 origins／別保持版／8memberの256行予算、取消／SQL失敗／panic／cleanup拒否、2leaseとwriter lockを確認し、Astraの最終レビューに必須修正はない。全体CIはwork向けReady for Review PRで確認する。

## 記録の入口

| 確認する記録                 | 入口                                                                        |
| ---------------------------- | --------------------------------------------------------------------------- |
| 最新のI6完了とCI             | [タグ参照名置換](#i6-completion)                                            |
| 旧開発計画に残っていた経緯   | [状態色・機器・作図・I1〜I6](#旧開発計画に残っていた実施記録2026-10-21整理) |
| 単体開発の各保存区切り       | [I0〜I6の当時の記録](#independent-records)                                  |
| R5〜幾何グループ期の検証     | [当時の件数・CI](#status-validation-archive)                                |
| 実装状況から移したI1〜I5検証 | [当時の記録](#status-independent-archive)                                   |

## 適用済み計画からのRecorder／Host開始（H5c1、2026-11-03）

PR #46はworkへマージ済み（f8364affec009e27f802df0018f87f510752cabb）。Astra主設計のnative/Host専用managed開始を実装した。保存済みactivationの流用を拒否し、同writerを保持して固定descriptor/PlanRefを照合、一度のclock anchorからnative activationとRecorderを構築する。曖昧commit失敗は記録を開始せず、成功receiptはjoin completionへ保持する。manualと同じlatch/所有/SDK shutdownを使う。

native13・runtime unit2／integration6の新規21を含むRust458件、Clippy／fmtと契約Chromium8件が成功した。仮想1時間3600slot、activation遅延、応答喪失・取消・actual FULL、mock SDK実値・join/Dropを受け入れ、Astraのread-onlyレビューに必須修正はない。DB7/H1/Project/固定依存は維持し、設定変更supervisorはH5c2へ分けた。

## 記録計画とtimed sessionの原子binding（H5b2、2026-11-03）

Astra主設計のnative専用activation、ID別／latest照会を追加した。現在applied・mapping・保持版とfence、新session/clock epochを照合し、固定spec・PlanRef・永久metadata・開始証拠・receipt・headを同時保存する。旧要求再送はterminal sessionでも元receiptを返し、再実行しない。DB7へ進め、旧6を含む自動migrationは追加しない。Project0.36・H1・SDK／Bantoと依存は維持した。

native20件を追加し、全437件・Clippy／rustfmtが成功。8memberの異なる8予約元・容量・腐敗・FULL＋取消・panic/cleanup失敗・各COMMIT境界のprocess終了とrestartを受け入れる。Astraレビューで指摘された永久metadata欠落を回帰し、再生成による隠蔽を拒否した。SDK/worker起動、supervisorとProject/UIは後続へ残す。

## PR #44の別8member群切替レビュー修正（2026-11-03）

追加P2として異なる16 originsの8member群の往復切替を再現し、32個のseries／segment初利用・各別保持revisionを持つ構成まで回帰を追加した。identity pairの同一transaction内再利用と、関連する台帳／定義／mapping／previous commitのJOIN取得で重複読取を減らした。共通validatorによる本文・hash・receipt・初利用・commit順序の検査とbytes／SQL／VM課金、256行上限は維持する。Astraのread-onlyレビューに必須修正はない。

## PR #44の記録計画再適用レビュー修正（2026-11-03）

8memberのfirst-useが異なる8applicationに分かれると、旧appliedと新mappingの二重検証で256行上限に達するP2を再現・修正した。first-use根拠のcacheを一apply transaction内で共有し、使用時のcommit上限とdescriptor検証、予約metadata/hash検査、SQL／row／bytes課金を維持する。上限変更はない。結合後の再適用とreceipt、低予算rollback、operationをまたぐ破損再検出を回帰し、Astraのread-onlyレビューに必須修正はない。

## 記録計画の永続台帳（H5b1、2026-11-03）

H5aの[PR #43](https://github.com/tyaro/temp-scada/pull/43)はマージ済みで、[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41477917969)と[push CI](https://github.com/tyaro/temp-scada/actions/runs/41477765904)は全7job成功。Astraの詳細設計に従い、native管理台帳・mapping登録・原子的apply・receipt照会と新規sessionのmanaged gateを追加した。DB6へ進め、5は自動移行せず拒否する。SHA-256固定依存とmodel validatorへのpath依存を追加した。

再送は旧結果を返して再適用せず、mapping／applied／保持版のCASとdesired不変性を確認する。予約identityは検索用metadataから分離し、同じseries／incarnation／segmentの再割当を拒否する。Astraレビューのfirst-use根拠とmapping receipt時のhead検査を強化し、過去receipt本文へ再帰しない有限検証を維持した。隔離SQLiteで障害と復旧を検証し、記録開始とのbindingとsupervisorは次工程へ残す。Rust workspace414件（新規21）・Clippy／fmt、TS1778件・型検査0error／0warning・build、関連Chromium27件と全体Prettierを受け入れた。全体CIはReady for ReviewのPRで確認する。

## 独立した記録計画の純粋契約（H5a、2026-11-03）

[設計PR #42](https://github.com/tyaro/temp-scada/pull/42)はマージ済みで、[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41469698781)と[push CI](https://github.com/tyaro/temp-scada/actions/runs/41469603179)は全7ジョブ成功。H5aはDesiredRecordingPlan v1の共通Schema、Rust owned wrapper、TS owned／frozen parserとboolean validator、139共通fixtureを追加した。Budget／文字列判定は既存Trendと共用し、既存の受理とHistoryの既定node上限を維持した。

単一group／1〜8member、ID・period・MAX_SAFE、disabled、完全一致名、Unicode blank/scalar、未知／秘密field、構造予算、非JSON所有境界を確認する。native／TSで共有fixtureが一致し、Astraのread-onlyレビューに必須修正はない。browser初回のNode JSON import属性不足と、書出し操作後の保存状態のテスト期待を修正した。製品側の拒否条件や期待を緩和していない。Rust全393件（新規4関数）、TS全1,778件（新規155）、check 0error／0warning、build、Clippy／fmt、全体Prettier、関連Chromium31件（新規2）が成功した。全体CIは同PRの最新commitで確認する。

Project 0.36.0・DB5・H1・Host／SDK・通常Appと固定依存は維持する。記録計画の編集・配布・原子適用・起動復元は後続H5b〜dとし、構造受理をidentity／権限／配布済み版の証明にしない。[採用設計](../design/runtime/historian-recording-plan.md#h5aの実装と受入2026-11-03)に結果を残す。

## 記録計画の管理・適用の詳細設計（H5、2026-11-03）

PR #41のマージ後、ユーザーは残件一覧を確認し、次の「記録計画管理・適用」への着手を指示した。Astraが[H5の詳細契約](../design/runtime/historian-recording-plan.md)を主設計する。現行のPlanRefはplan ID／revisionだけを保持し、固定SessionSpecとSDK pinは実行入力の検証であって、desired／appliedの永続管理ではない。保持policyのCAS／receiptとは別に、記録計画の台帳と復元を必要とする。

今回の区切りは設計文書と小工程・受入条件の確定であり、実装を提供したものではない。計画の永続commitとSDK activationを分け、commit前の失敗は旧applied維持、commit後の起動失敗は新appliedと停止／失敗状態を維持する。成功応答をRunningの証明にせず、旧計画へ暗黙に戻さない。実装は独立desired契約→永続台帳→単一group supervisorへ進める。

Project 0.36.0・H1・DB format 5・Rust／TS・通常App・固定SDK／Banto依存は変更しない。実接続・認証・上流／S7環境への変更は保留する。PR #41の最終[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41464223430)と[push CI](https://github.com/tyaro/temp-scada/actions/runs/41464214034)はともに全7ジョブ成功した。文書整形・参照と現行コードの境界照合をこの設計区切りの検証とし、実行コード向けの新規テストは追加しない。

## PR #41の通常プレビューSVG role回帰（2026-11-02）

[失敗したCI](https://github.com/tyaro/temp-scada/actions/runs/41459100679)はfrontend／Rustが成功し、E2Eの4分割で計17件が失敗した。Trend actionを渡すと通常プレビュー全体のSVG roleをimgからgroupへ変えていたため、トレンドのないサンプル画面も既存のアクセシブルな画像名で見つからなくなった。描画・ファイル読込の失敗ではなく、検索対象となる画面のrole変更が共通原因だった。

Rendererのgroupは「previewでcallbackがあり、直下に可視Trendがある」場合だけに限定し、静的画面・非表示Trendだけの画面・editでは既存imgを維持する。既存テストの期待を緩めず、通常画像の検出、可視Trendのkeyboard起動とfocus復帰、編集時と非表示時の静的roleを通常Appで検証する回帰を追加した。失敗17件を含む関連71件とTrend配置7件のChromium計78件、型検査0error／0warning、build、全体Prettier検査が成功した。修正後の全体CIは同PRの最新commitで確認する。

role修正後の[push CI](https://github.com/tyaro/temp-scada/actions/runs/41462642766)は全7ジョブ成功した。[PR側](https://github.com/tyaro/temp-scada/actions/runs/41462651520)だけ小窓再表示直後のSpace操作が1件失敗した。trace／画面では初期移動先の小窓headerへfocusが移っており、headerへの遅延focusとテストのcard focusが競合していた。テストhelperで初期header focusを確認してからcardを操作するようにし、固定sleepや期待値の緩和を加えず、該当試験の連続10回を成功させた。

## 保存Trendからの明示履歴検索（H4c3、2026-11-02）

[PR #40](https://github.com/tyaro/temp-scada/pull/40)はマージ済みで、[修正後CI](https://github.com/tyaro/temp-scada/actions/runs/41453590820)全7ジョブ成功。H4c3はAstra主設計に従い、v2 namespace照合・全pen解決と保存presetから既存単一workspaceへの明示検索を追加した。定義順のraw／minmax、終了UTCからの安全な開始計算、ID対応のalias／colorを提供する。main preview／独立Popup／Inspectorから開き、起点画面・Popup instance・Project／serviceの寿命で退役する。v1手動検索とAbort非協力時の物理一枠を維持した。

TS全1,623件（新規18）、check 0error／0warning、build、全体Prettier検査、関連Chromium47件（新規11）が成功。browserで見つかったedit選択のテストtargetを既存のobject hit領域へ修正し、SVG openerのfocus復帰はBanto公開Modal fallbackで対応した。Astraのread-only実装レビューに通常経路の必須修正はない。[採用設計の受入記録](../design/runtime/historian-trend-definition.md#h4c3の実装と受入2026-11-02)へ最終結果を記載する。実source／transport／認証、Project版・H1・DB5・native・固定SDK／Bantoと上流環境は変更しない。

## PR #40の画像同梱サンプル版更新漏れ（2026-11-02）

[初回CI](https://github.com/tyaro/temp-scada/actions/runs/41438128625)はRust／frontendとE2Eの3分割が成功し、E2E 4/4でSymbol画像関連8件が失敗した。`symbol-image.project.json`は0.36.0へ更新済みだったが、圧縮済み`symbol-image.bantoscada`のmanifestだけ0.35.0に残っており、版不一致で読込を拒否していた。

同梱manifestと対応checksumを0.36.0へ揃え、Project本体とPNG原本のbytesは維持した。配布packageを実際に読み込んで現行JSON定義・PNG原本との一致を確認する単体を追加し、package単体5件と関連Chromium13件が成功した。読込側の旧版許可や自動移行は追加しない。修正後の全体CIは同PRの最新commitで確認する。

## ProjectのTrend保存と静的参照配置（H4c2、2026-11-02）

[PR #39](https://github.com/tyaro/temp-scada/pull/39)はマージ済み（`abff1ec8097630bbd300ebfe78747842685003b8`）、[全体CI 41429814220](https://github.com/tyaro/temp-scada/actions/runs/41429814220)成功。Astra主設計の[H4c2](../design/runtime/historian-trend-definition.md)を実装し、Project 0.36.0へ任意trends配列とtrendId参照shapeを追加した。共通H4c1 resourceと意味検査・独立wrapperの1MiB予算を再利用し、参照存在・Symbol禁止をnative／TSで検査する。旧0.35.0は明示拒否し、現行examplesと既存legacy変換の出力を揃えた。

「挿入→トレンド定義・配置」で定義・ペンを編集し、定義だけ保存／定義と配置の原子保存、共有原本の更新、参照切替、原本の独立コピー、未使用定義削除を提供する。失敗時はProject／Undo不変、管理ModalはProject object／世代／画面の一致を確認し、未保存入力を保護する。静的SVGカードは主画面・埋込み・ミニマップ・独立小窓へ定義名を反映する。カードは「履歴表示は準備中」と示し、検索actionは作らない。

同ownerの配置／配列／画面複製は参照を維持する。system clipboardは依存画面内のTrendも含めてコピー／切り取り／貼付を全拒否する。originやProject ID一致を許可の根拠にしない。参照配置が残る定義の削除を拒否し、配置削除で定義を自動削除しない。汎用の塗り設定をペン色として扱わない。

共通Project fixture18件がnative／TSで一致した。Rust全389件（新規1）・TS全1,604件（新規26）・型検査0error／0warning・build・Clippy／rustfmtが成功。関連Chromium47件（新規6件）が成功。新規6件で両テーマの保存／再読込・一括Undo／Redo・色／別名／順序、draft・shortcut・Project置換、共有編集／独立化／参照切替／削除、clipboard拒否、全SVG表示先を受け入れる。関連回帰も確認し、Astra最終レビューに必須修正はない。全体CIはPRで確認する。

H1／DB format 5／SDK固定版／Banto 6.9.0と外部依存は維持する。通常mainは未接続で、保存したnamespaceや系列の実在確認はまだ行わない。次のH4c3でcontext v2とpresetを既存単一HistoryWorkspaceへ接続し、読取active1を維持する。実adapter・transport／認証・inline chart・ChronoGazer還元は後続。上流・S7・実Hub／DB／設定・資格情報へ接続していない。

## 独立Trend定義の共通検証契約（H4c1、2026-11-02）

[PR #38](https://github.com/tyaro/temp-scada/pull/38)の採用設計はマージ済み（`4203d6d2e7caecd699f7a1f2c900d585aa33b07b`）、[全体CI 41422420597](https://github.com/tyaro/temp-scada/actions/runs/41422420597)成功。Astra主設計の[H4c1](../design/runtime/historian-trend-definition.md)として、独立TrendDefinitions文書の共通Schema、Rust／TS validator、共通fixtureを追加した。

最大128定義・各1〜8pen、namespaceとopaque seriesId、色・期間・mode・点数の有限契約を検証する。IDは同梱H1 resourceを参照し、文字列は明示Unicode空白集合とscalar条件、JSONは整数表記へ正規化したcompact UTF-8値で1MiB／depth32／node250,000に制限する。名前・色の綴り・順序を変えずに所有し、TSの返却snapshotは凍結する。系列実在や接続認証の証明は行わない。

共通85fixtureがRust／TS／browserで一致し、1MiB境界・1byte超過、nativeのfloat表記、Unicode／ID末尾改行、重複と点数予算、namespace分離を確認した。Rust workspace388件（新規4）・TS全体1,578件（新規100）・型検査0error／0warning・build・Clippy／rustfmt・関連Chromium16件（新規2）が成功。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

Project 0.35.0・App／main・DB format 5・H1・SDK／Banto依存は維持する。保存・配置・context v2は未実装。次はH4c2でProject側にも同じresourceと意味検査・予算を使い、参照整合性とSymbol配置禁止を加える。上流・S7・実Hub／DB／設定・資格情報へ接続していない。

## 永続Trend定義と画面参照の採用設計（H4c、2026-11-02）

[PR #37](https://github.com/tyaro/temp-scada/pull/37)はマージ済み（`00d860e8293dc31d269fb11a0a1f144f62901253`）、[全体CI 41416523675](https://github.com/tyaro/temp-scada/actions/runs/41416523675)成功。通常Appの明示履歴検索は提供済みである。次工程の[H4c](../design/runtime/historian-trend-definition.md)をAstra主設計で文書化した。

採用する最初の経路は「ProjectへTrend定義を保存→画面の参照shapeから単一の履歴workspaceを開く」である。ペン・色・表示期間・mode・点数を記録設定から分け、保存したnamespace／opaque系列IDと接続元の明示宣言が一致する場合だけ適用する。namespaceは実DBの検証済みidentityや認証の代わりにはならない。単位・型・由来は過去segment metadataを使い、同名系列や別namespaceへ自動で置き換えない。

設計PR #38は文書だけの変更で、Schema、Rust／TS、Project 0.35.0、通常App、DB format 5、SDK／Banto依存を変更しなかった。Trend保存・配置・色の適用は未実装。H4c1の独立契約、H4c2のProject 0.36.0／静的参照shape、H4c3のcontext v2／preset／画面actionの順に小さいPRで実装する。常時inline chart・liveとのmerge、実History adapter・transport／認証、ChronoGazer還元は後続である。同PRの検証は現行コードとの責務照合・文書整形・参照確認で、実行テストの追加や実Hub／S7／DB接続はない。

## 通常Appの履歴検索workspace（H4b2、2026-11-02）

H4b1は[PR #36](https://github.com/tyaro/temp-scada/pull/36)でマージ済み（`9d273aead1814088b34d7149d9d0e72bc3ab9332`）、[全体CI 41362821595](https://github.com/tyaro/temp-scada/actions/runs/41362821595)成功。Astra主設計の[H4b2](../design/runtime/historian-history-workspace.md)を実装した。通常Appの「表示→履歴トレンド」からBanto Modalで系列・UTC範囲・raw／minmax・点数を指定して明示検索できる。既定は未接続を説明し、sample系列や自動検索を作らない。

任意HistoryServiceのcontextは1MiB以下のowned／frozen plain JSONとして検証し、最大256件の一意なopaque系列IDとlabelを受け取る。現在ProjectのID／revision一致に加え、Project object・workspace世代・service identityで表示と取得を守る。form編集・close・Project／service変更で結果を退役し、同じcontrollerをModal開閉の外で保持して、Abort無視のread終了まで物理一枠を空けない。履歴Modal中は背後の編集shortcutを遮断する。H1のID grammar・最終query検証を共用し、UTCはcanonical文字列のround tripで検査する。

TS全体1,482件（新規39件）・型検査0error／0warning・build・関連Chromium32件（新規8件）が成功。通常Appへのservice注入だけで、未接続／不正・不一致・空context、両テーマraw／minmax、条件変更clear、tooManyPoints／partial、取消、close-reopen物理一枠、同source新service、同ID／revisionのファイル置換、Project編集とshortcut遮断、Project書出し不変を確認した。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

Project 0.35.0・SDK固定版・Banto 6.9.0・H1・Rust・DB format 5・依存は維持する。通常mainは未接続で、実SQLite／HistoryHostへのbrowser adapter・transport／認証は未追加。次は永続Trend定義・shape接続を設計し、opaque参照の保存と接続先での解決を分ける。ChronoGazer還元・実媒体受入等も後続。上流・S7・実環境へ接続していない。

ここから下の順序は移動元の並びを保持し、厳密な時系列に再構成していない。機能別の採用仕様は[文書索引](../README.md)を参照する。

<a id="menu-review-phase-b"></a>

## Menuのレビュー修正とブラウザ版の照合（2026-10-22・日本時間）

PR #9を更新済みPR #8（`ebd2d94`）へrebaseした。Menu全体を囲んでいたcontextKeyのkeyを子のMenuGroup／MenuItemだけへ狭め、trigger／popoverを保持した。context変更のeffectが同じpopupを閉じ、closed()がoriginを消去して条件付きでcanvas／行へfocusを戻す。openedKeyの照合と、項目実行前にdialogへ可視openerを渡す処理を維持した。Ctrl／Command＋A後の復帰と再操作、外へ移ったfocusの保持、⋮からの画面複製と未適用入力dialog確定後のtrigger identity／focusをE2Eへ追加した。タグ検索ではmacOS標準Shift＋Command＋Zを維持し、非macOSにCtrl＋Yのnative検索Redoと背景編集を遮断する検査を戻した（menu外の試験変更として別コミット済み。当初`3e2a0a4`、PR #8の文書修正取込後は`4c432d7`）。

ブラウザ版をローカルの`playwright-core@1.64.1/browsers.json`とキャッシュで照合した。同梱Chromium／Chrome Headless Shellは**156.0.8078.4（revision 1248）**で、導入済み。残っている**Chromium 148（revision 1223）**は旧Playwrightのキャッシュで、現在のCIが取得する版ではない。撤去当初のローカル受入は**Chrome 155.0.8059.85**を指定して実施した。148でcontext menuが即closeした過去の記録（adapterを一時復元しても再現）は保持するが、その原因は未特定で、156のCIにそのまま当てはめない。

別途の実測では、PR #8の旧headのselection-context初期focus不具合は156でも各3/3で再現したが、#8で修正済み。PR #9の旧head `610c76e`はLinux CIのE2E全shardが成功した。これはphase B修正後のCIとは別の結果である。4並列の全体runは高負荷の同じMacでbase workが733成功／9失敗／2skip、PR #8が741成功／2失敗／2skipだった。この比較は失敗件数のみで、失敗したテスト名の突き合わせはしていない。依存更新との因果関係や、両runの失敗原因が同じかは断定しない。負荷の影響は考えられるが全timeoutの原因は断定せず、過去の画像差分の原因も未特定。macOSのCtrl＋Y失敗はOS標準キーの違いとして説明でき、Linux CIでは成功している。

修正後の検証は型エラー／警告0、単体111ファイル・1,214件、build、変更ファイル整形が成功。macOS・Playwright 1.64.1で、CIと同版のChrome Headless Shell 156.0.8078.4（2並列）と導入済みChrome 155.0.8059.85（2並列）の関連13spec・76件がいずれも全件成功した。

Chromium 156の修正前確認は追加5テスト中4失敗・1成功だった。失敗したfocus復帰4テストはcanvas／レイヤーのCtrl／Command＋A後の復帰、⋮からの画面複製、未適用入力dialog確定後で、外へ移ったfocusの保持1テストは修正前から成功した。修正後の反復は、この追加5テストと既存の関連2テスト（context keyからの操作・復帰、context変更後の初期focus・矢印巡回）を合わせた**7テスト×3回＝21実行**で、すべて成功した。

全体はChromium 156・2並列で751件中747成功・2skip・2失敗。失敗は高負荷下（load average約200）のimage-crop-gestureとselection-opacityの40.8秒timeoutで、両specを1並列で再実行すると18件すべて成功した。負荷との因果関係は未特定で、再実行を含む結果を単一の全件成功runとは扱わない。

2026-10-23（日本時間）追記: レビュー修正後の`3f7cc0c`はGitHub ActionsのLinux CIで[push run 39799706570](https://github.com/tyaro/temp-scada/actions/runs/39799706570)・[pull_request run 39799715324](https://github.com/tyaro/temp-scada/actions/runs/39799715324)とも初回attemptでfrontend・Rust・E2E全4shardを含む全jobが成功し、runの再実行はない。各runのE2Eはshard順に200＋182＋184＋185＝751成功、失敗0・テストretryなし。`tag-picker.spec.ts`の非macOS Ctrl＋Y検査も含む。上記のmacOSローカル再実行とは別の検証結果であり、その後のPR #8文書修正取込後のheadのCI結果には読み替えない。

残課題（2026-10-23・日本時間）:

- Chromium 148でcontext menuが即closeする原因の調査は未完了（原因未特定）。
- 過去の4並列実行で発生した画像比較差分の原因の調査は未完了（原因未特定）。
- floatingのoriginが消えた場合に常設メニューへfocusを戻すfallback経路を狙うE2Eは未追加。
- 200px viewportで左へ4pxはみ出す既知制約（x=−4／幅204px）はBanto Issue未起票。[引渡し一覧](../reviews/banto-contribution-handoff.md#追加の上流報告候補viewportより広いmenu)の報告候補に留まる。

レビュー対応まとめの「採用しなかった提案：なし」を訂正し、上記4項目を未完了の残課題として記録する。

## Banto Menuの局所adapter撤去（2026-10-22・日本時間）

v6.9.0の上流#427／#430修正へ移管し、menu-viewport／settle-menu-focusとmain／App／DesignerMenubar／ContextActionsの接続を撤去した。横方向のmenubar移動、context対象選択、仮想triggerの画面外座標補正は維持する。撤去当初はcontextKeyごとにMenu全体を再生成して動的な項目の登録順と表示順を揃えたが、後続のレビュー修正（上節）でMenuGroupだけへ狭めた。未選択から選択対象へ切り替えた後の初期フォーカスと矢印／Homeの回帰を追加した。タグ検索のUndo／Redo試験に残るControl固定もOS標準キーへ揃えた。Project形式は0.35.0のまま。

型エラー／警告0、TS全1,214件、build、Chrome 155の修正後の関連ブラウザ54件が成功。修正後のmacOS全746件は、4並列の成功632件・Ctrlクリックのskip2件と、失敗／中断／未実行112件の1並列再開（全件成功）をIDで照合し、最新結果744成功・2skip・未検証0件を確認した。単一の全件一括成功ではない。4並列では画像比較1件と終盤の遅延によるtimeoutが発生し、アプリ・テスト・timeout・retryを変えない1並列再開では再現しなかった。Chromium 148ではcontext menuが直ちに閉じる失敗をContextActionsのadapter接続の一時復元でも再現し、導入済みChrome 155で再検証した。再install・ブラウザ取得は行っていない。

両テーマの320／360／480px幅でフォーカス・キー・Escと外接矩形を確認した。旧横幅制限だけの比較では常設Menuは240px以上で同幅だが、200pxでは上流版の左端が4pxはみ出す。[責務と検証範囲](../design/editor/designer-menu-viewport.md)を参照する。

## Banto基盤のv6.9.0更新（2026-10-22・日本時間）

アプリのadmin-core／theme／uiをv6.9.0（`1bd12fe023cf3958dbdde923e1bdd4fdb28a9139`）へ揃えた。v6.8.0→v6.9.0の公開APIに必須移行はなく、寸法トークンは任意採用。LAN／Windows配布支援・認証・Host接続は対象外。Menuの局所adapter撤去と上流修正の受入はPR #9の別工程とする。

依存更新時のE2E 746件は4並列で画像比較の差分と後半のtimeoutが出た後、残りを1並列で再実行して成功扱いにした記録で、単一の全件成功runではない。レビュー修正後の型検証はエラー／警告0、単体1,214件（111ファイル）とbuildが成功した（既存のbundleサイズ警告あり）。

Linux CIのshard 3/4は178成功・1失敗で、Shift＋F10後の初期focusを検出した。macOS・Node v24.22.1・Playwright 1.64.1・CIと同版のChrome Headless Shell 156.0.8078.4で、修正前の既存focus試験と追加回帰試験がそれぞれ3回中3回失敗した。Bantoのmount順の項目登録とSCADAのkey付き並べ替えによるDOM順の不一致が、v6.9.0の初期focusで顕在化した回帰である。ContextActionsのMenuItemを表示位置ごとに再利用し、登録順とDOM順を揃えた。修正後の関連8specはChrome 155.0.8059.85・2並列で50件すべて成功。Chromium 156・2並列で同8specとtag-pickerを実行し、57成功・1失敗だった。残るtag-pickerの失敗はmacOSでredoにならないControl＋Yを使う既存試験で、PR #9のテスト変更で対応する。

修正後のChromium 156・4並列の全745件は741成功・2skip・2失敗で、画像比較の差分はなかった。高負荷下（load average最大約200）でimage-replacementの遅延差替え試験が41.5秒でtimeoutし、同specを1並列で再実行すると9件すべて成功した。もう1件は上記tag-picker。再実行を含む結果を単一の全件成功runとは扱わない。比較のためbase work（v6.7.0）も同じChromium 156・4並列で全件を実行し、733成功・2skip・9失敗だった。この比較は失敗件数のみで、失敗したテスト名の突き合わせはしていない。依存更新との因果関係や、両runの失敗原因が同じかは断定しない。

常設メニューの幅はChromium 156でbase work（Banto v6.7.0＋adapter）と本PR（v6.9.0＋adapter）を比較し、200pxでともにx=4／右端196／幅192px、240pxでx=4／幅212.19px、320／480pxも同じだった。以前の200pxで左端−4px／幅204pxという観測はadapterの幅制限を外した状態であり、PR #8の回帰ではなくPR #9の撤去時の狭幅制約とする。実Hub・認証・Windows Hostは未検証。

2026-10-23（日本時間）追記: 修正後の`ebd2d94`はGitHub ActionsのLinux CIで[push run 39795992289](https://github.com/tyaro/temp-scada/actions/runs/39795992289)・[pull_request run 39796005140](https://github.com/tyaro/temp-scada/actions/runs/39796005140)とも初回attemptでfrontend・Rust・E2E全4shardを含む全jobが成功し、runの再実行はない。各runのE2Eはshard順に187＋193＋180＋185＝745成功、失敗0・flaky0・テストretryなし。上記のmacOSローカル再実行とは別の検証結果である。

<a id="image-crop-progress"></a>

## 小さい画面での常設メニュー復帰を修正（2026-10-20・日本時間）

左パネル追加`2822881`の全体CI39430512454で標準復元2件とメニューバー復帰1件の画面外項目を検出し、ローカルで3件を再現した。Banto Menuへ可用高と内部scrollの限定adapterを接続し、3件が成功した。menu-viewport・layout-reset・menubarの関連19件、型エラー／警告なし、本番buildも成功した。依存コードの複製はせず、上流Banto #427へ報告した。[原因・境界と検証](../design/editor/designer-menu-viewport.md)。新規機能は追加せず、正常な保存区切りで一旦停止するための修正。

## 左作業パネル全体を固定／浮動へ接続（2026-10-20・日本時間）

[具体設計](../design/editor/sidebar-floating-design.md)へAstraレビューを反映し、3タブを含む同じasideの移動・resize・独立保存、左右の前面化・単一gesture所有者を接続した。プレビュー／狭幅は一時固定に戻し、検索・draft・DOMを維持する。任意ドッキング・下部浮動は後続。共通化を`9e7e5b0`で先に保存し、全体CI39428835461の成功を確認した。関連検証と実画面は具体設計へ集約する。

## 静的Textの明示改行を保存・編集・描画へ接続（2026-10-20・日本時間）

[具体設計](../design/graphics/multiline-text-design.md)に従いProject0.32.0へ更新した。TS／Rust／schema／サンプル・共有ケースでLF正規化を揃え、静的な明示改行だけを専用描画へ接続した。空行・可視先頭行・末尾省略と全文AXを保ち、textareaのEnter／Ctrl＋Enter、IME・dirty・Undoを共用する。動的なタグ・slot・機器情報と既存一行描画は維持する。旧0.31.0は拒否する。

TS1062件、Rust50件、型・本番build・Clippy・サンプル19個が成功。ブラウザ検証と両テーマの実画面、既存一行サンプルのキャンバス画素一致を具体設計へ記録する。自動折返し・任意行間・正式Runtimeは後続。直前の浮動パネル取消修正`ebd23cb`は全体CI39423363080が成功した。

## 配置画像トリミングの保存・描画・操作（2026-10-20・日本時間）

[具体設計と両テーマの実画面](../design/images/image-crop-design.md)に従い、任意cropをProject0.21.0へ追加した。原本のEXIF適用後の割合を配置ごとに保持し、最小1px・有限値・範囲境界をTS／Rustで揃えた。原本共有・画像同梱保存・clipboard・履歴を維持し、外枠と切出し矩形の両方でclipして、編集・ミニマップ・埋込View・小窓の描画を共通化した。

プロパティは独立した全体適用フォームと原本／結果の見本を提供する。不正入力で見本を隠し、Enter・適用・Esc／取消・未適用入力保護へ接続した。切出し後の比率復帰は枠の幅と中心を維持する。異hashの差し替えはcropをUndo1回で解除し、同hashは保持する。既存draftの適用後にdecodeを開始でき、読込中のcrop変更・往復は古い差し替えを破棄する。

検証: TS全630件、Rust workspace30件、型チェック（エラー／警告なし）、本番ビルド、Clippyが成功。新規9件を含む関連ブラウザ42件が成功（全508件の再実行ではない）。両テーマ、実画素と透過PNG・EXIF付きJPEG、原本共有と同梱／clipboard往復、Undo、無効draftと遅延破棄を確認した。既存の500kBビルド警告は継続。背景crop・ドラッグによる切出し・cover／stretch・Symbol内画像は後続。

<a id="image-crop-foundation-progress"></a>

## 配置画像トリミングの計算基盤（2026-10-20・日本時間）

[具体設計](../design/images/image-crop-design.md)へAstraレビューを反映し、EXIF適用後の原本に対する割合・1px下限・浮動小数点境界と元画素viewBoxの計算を追加した。7件の単体試験と型チェック（エラー／警告なし）が成功。原本と入力を変更せず、全範囲を省略へ正規化する。Project0.20.0・描画・UIはこの区切りでは変更せず、保存契約と編集フォームへの接続を次に進める。

<a id="image-replacement-progress"></a>

## 配置画像の差し替え（2026-10-20・日本時間）

[具体設計](../design/images/image-placement-design.md#image-replacement)に従い、プロパティから選択配置のPNG／JPEGを差し替える操作を接続した。配置枠・名前・回転・opacity等を保ち、別配置と背景が共有する元原本を変更しない。同じ内容の別名ファイルはno-opとし、旧資産は現在参照がなくなっても履歴で必要な間保持する。保存形式は0.20.0を維持する。

未適用入力を保護し、読込中の選択・モード・画面・Project・元asset・ロックの変化で古い要求を破棄する。元の状態へ戻っても復活させない。Symbol定義・非Image・ロック・プレビューからの変更はコマンドでも拒否する。トリミング・cover／stretch・Symbol内画像は後続。

検証: TS全602件、型チェック（エラー／警告なし）、本番ビルドが成功。画像差し替え7件と配置・背景の関連ブラウザ計23件を確認した（旧案内文を期待していた1件は期待値更新後に再実行して成功）。全499件の再実行ではない。共有原本・履歴・同梱保存、両テーマ、未適用入力と遅延取込の破棄を確認した。既存のビルドサイズ警告は継続している。

<a id="preview-fullscreen-progress"></a>

## ブラウザ全画面での表示確認（2026-10-20・日本時間）

[具体設計](../design/images/preview-fullscreen-design.md)に従い、プレビュー用のFullscreen APIを接続した。ヘッダーと左パネルを一時的に隠し、終了・画面切替・小窓・確認Modalを全画面内で使える。標準終了イベントで配置を戻し、編集復帰とProject差替えで自分が開始した全画面を終了する。許可失敗・非対応・遅延応答の後始末を用意し、Project・履歴・パネル設定を変更しない。運用kiosk・OS設定・認証の完成ではない。

検証: 単体6件を含むTS全599件、型チェック（エラー／警告なし）、本番ビルド、全画面5件＋小窓10件の関連ブラウザ15件が成功。全492件の再実行ではない。両テーマ・ネイティブAPI／終了イベント・小窓とModal・保存内容不変・自動終了・許可拒否／API非対応を確認した。

<a id="preview-popup-progress"></a>

## プレビュー専用の画面内Popup（2026-10-20・日本時間）

[具体設計](../design/images/preview-popup-design.md)に従い、表示プレビューの一時小窓をUIへ接続した。検索付きの選択、4件と合計20,000展開配置の制限、同じ画面の前面化、タイトルと右下のマウス／キーボード操作・Esc取消と終了、枠内への再配置に対応した。背景の監視表示を継続し、画面切替・編集復帰・Project世代差替えで小窓と選択Modalを破棄する。

Project・Action・Undoへ保存しない。背景・画像・Symbol・埋込Viewと数値Textの専用描画を共有し、Rendererを再帰配置しない。BantoのlayeringでModal／Menu優先と条件付きフォーカス復帰を扱う。非モーダル小窓がF1・ファイルキーを抑止しないよう既存判定も修正した。設備操作・Faceplate・正式Runtime・位置の永続化は後続。

検証: TS全593件・型チェック（エラー／警告なし）・ビルドと、Popup10件を含む関連ブラウザ30件が成功。全487件の再実行ではない。Astraレビューを反映し、小領域の端数、ModalとのEsc優先、capture中の取消・前面化・Project差替え、F1／ファイルキー・フォーカス復帰・保存内容不変を確認した。[両テーマの実画面](../design/images/preview-popup-design.md#検証と実画面)を掲載した。

<a id="history-007"></a>

## 画面内Popupの計算基礎（2026-10-20・日本時間）

[具体設計](../design/images/preview-popup-design.md)へAstraレビューを反映した。プレビュー専用・一時的な非モーダル小窓として、4件・同じ画面の前面化・小窓全体の描画予算・枠内へのclampと縮小を計算する基礎を追加した。単体4件で件数とコストの境界、既存表示の保持、原子的拒否、入力不変を確認する。UI・起動・移動とサイズ操作・Escとフォーカスは次に接続する。Project0.20.0の保存契約は変更しない。

<a id="screen-view-progress"></a>

## 別画面の埋込表示（2026-10-20・日本時間）

[具体設計](../design/images/embedded-screen-design.md)に従い、Project0.20.0で同一Project・1段の読取Viewを接続した。検索と使用不可理由付きの追加、プロパティでの参照先変更、入力保護付きの元画面への移動、使用先画面・配置名付きの削除保護を提供する。自己／欠損／入れ子・循環・32件と展開後20,000配置の上限を確定時にTS／Rustで全体検証する。非表示配置・Symbol内部配置も数える。

背景色・背景画像・Image・Symbol・数値Textの読取値を共有して非対話描画する。外枠と参照元の両境界をclipし、contain余白は透明。外枠の編集・回転・opacity・表示・ロック・所属・複製とUndo／Redo、Project全体のJSON／画像同梱往復を接続した。Viewを含むcopy／cutは混在全体を理由付きで拒否し、OSへ書込・削除しない。正式Runtime・Action・Hub実接続・画面内Popupは未実装。

検証: TS全589件・Rust29件・型チェック（エラー／警告なし）・Clippy・ビルドと、埋込9件を含む関連ブラウザ58件が成功。全477件の再実行ではない。上限境界・非表示参照・共有元変更・clip実ピクセル・画像同梱往復・数値TextのGood／Stale／未接続を確認した。Astraレビューと非正方形Symbolの実測も実施した。[両テーマの実画面](../design/images/embedded-screen-design.md#検証と実画面)を掲載する。

<a id="history-009"></a>

## 埋込Viewに向けた共通描画の分離（2026-10-20・日本時間）

[具体設計](../design/images/embedded-screen-design.md#共通描画の分離)に従い、背景とSymbol／Image／Primitiveの表示を非対話コンポーネントへ分離した。編集操作はRendererに維持した。TS全567件・型チェック・ビルドと関連ブラウザ25件で確認した。保存・View表示・UIは次の工程で接続し、現行0.19.0の提供範囲を増やすものではない。

<a id="screen-reference-foundation-progress"></a>

## 埋込Viewの参照計算基礎（2026-10-20・日本時間）

[Astraレビューを反映した具体設計](../design/images/embedded-screen-design.md)に従い、同一Project・1段・読取専用の最小範囲を整理した。使用先の索引、自己／欠損／重複参照、全体の入れ子・循環、View数と展開後配置数の計算基礎を追加した。画像・Symbol・読取値を共有し、使用中画面の削除を保護する設計とした。

現行clipboardは1画面断片の契約なので、初期のView copy／cutは混在全体を明示拒否し、同一編集中Project・別Projectへの持ち運びを別段階とする。Project全体の保存は対応する予定。単体5件と型チェック（エラー・警告なし）が成功。共有参照の使用先索引、全体の追加順に依存しない深さ拒否、32件と20,000展開配置の境界、空画面・入力不変を確認した。現在は0.19.0のままで、保存・UI・表示への接続は未実装。

<a id="pattern-paint-progress"></a>

## 繰返しパターンの編集・保存（2026-10-20・日本時間）

[仕様](../design/graphics/pattern-paint-design.md)に従い、Project 0.19.0へpatternを追加した。矩形／楕円の塗りで斜線・交差線・点を選び、間隔・太さ・角度、前景と任意背景の色・αを同じフォームで明示適用する。見本は共通Primitiveから描画し、未適用入力の状態だけを表示する。入力不正では見本へ理由を出し、図面・履歴を変更しない。

種類への初回切替は元の色・αを引き継ぎ、塗り種類・模様種類の太さと角度・背景のありなしのdraft往復を保持する。塗りなしでもpattern設定を保存する。単色Symbolは前景・背景RGBのみを置換し、それぞれのαと間隔・太さを保持する。有効patternを含むRGB一括編集は全体拒否し、無効pattern＋有効枠線なら枠線だけを変更する。

TS／Rust／schema・新規生成・例・両clipboardを同期し、太さと間隔の相関制限、無効塗りの保存設定も検証する。旧0.18.0は自動移行しない。配置のresizeでは間隔を維持し、配置回転とSymbol拡縮では模様も一緒に変換する。Astraの読取専用レビューを反映した。

検証: TypeScript全562件、Rust27件、型チェック（エラー・警告なし）、Clippy、本番ビルドが成功。共有契約で3種類・透明／色付き背景・α・必須欄・未知欄・間隔／太さ／角度・相関上限・無効塗りを照合した。JSON・図形v1と画像原本同梱v2のclipboard・Undoを確認した。

ブラウザは新規pattern7件を含む関連21件と、clipboard・α・タイル実描画を含む31件が成功した（重複7件を除く計45ケース。全468ケースの再実行ではない）。半透明の交点と境界のα、同RGBの前景＋背景の通常合成、配置opacity、透明部分のhit、resize／回転、Symbol・IDの非衝突、未適用見本・種類のdraft往復・入力事前検証・両テーマと狭いパネルを検証した。Astraレビューでも重大な不整合はなかった。

独自サンプルを両テーマで撮影し、交差線の最大αと透明セルを実ピクセルで検証した。初期JS552.91kB（gzip 167.11kB）、既存500kB超警告は継続。任意画像タイル・自由ハッチ原点・pattern枠線は後続。

![繰返しパターン・ライト](../assets/frontend-ux/pattern-paint-light.png)

[ダーク](../assets/frontend-ux/pattern-paint-dark.png)・[サンプル](../../examples/pattern-paint.project.json)・[撮影スクリプト](../../scripts/capture-pattern-paint.mjs)。

<a id="pattern-foundation-progress"></a>

## 繰返しパターンのタイル計算（2026-10-20・日本時間）

[Astraレビューを反映した設計](../design/graphics/pattern-paint-design.md)に従い、斜線・交差線・点のタイル形状を先行実装した。交差線を1回のfillとして描くことで、交点だけ半透明色が濃くなることを防ぐ。間隔・太さ・種類の制限と小数座標を単体3件で検証し、Chromium3件で交点のα・タイル境界・点の繰返しを実ピクセルで確認した。

Project・UIは0.18.0のまま。patternの保存契約・単独フォーム・Symbolと共通描画への接続は次工程。

<a id="linear-gradient-progress"></a>

## 2色線形グラデーション（2026-10-20・日本時間）

[設計](../design/graphics/linear-gradient-design.md)に従い、Project 0.18.0で矩形／楕円の塗りをenabled＋solid／linearGradientの判別型へ整理した。塗りRGB・αをpaint内の一箇所へ保存し、旧root fill／colorAlphaの重複保存を拒否する。Text・Polyline・Symbol配置色は従来の単色契約を保持する。旧0.17.0の自動移行は行わない。

塗りなしでも設定を保持し、単独の明示適用フォームで両端の色・α・角度を編集する。未適用入力・IME・他フォームの事前検証を共用する。種類への初回切替は元の色を引き継ぎ、切替済みの入力は適用前まで保持する。Enterはフォーム全体の適用、blurでは一部を確定しない。

共通Primitiveで局所座標の端点を使い、回転・resize・Symbol・表示プレビュー・ミニマップを共用する。SVG IDは描画インスタンスごとに分ける。単色Symbolは両端RGBだけを上書きしてαを保持し、有効gradientを含むRGB一括編集は全体拒否する。無効gradient＋有効枠線の色変更は保存paintを保持する。Astraの読取専用レビューを反映し、説明文と実際のdraft挙動も一致させた。

検証: TypeScript全522件、Rust27件、型チェック（エラー・警告なし）、Clippyが成功。新規の共有契約ケースで両形状・定義内・異なる端点α・型／色／角度／未知欄・無効塗り・root色の重複・描画座標のoverflowを照合した。大きい有限寸法を一律に禁止せず、描画端点を表現できない場合を読込時に拒否する。JSON・図形clipboard v1・画像原本を伴うv2・Undo往復も確認した。

全ブラウザ458ケースを実行し445件が成功、13件が失敗した。12件は旧入力欄／保存先等の期待値を更新し、1件は未変更paintの項目順によってUndoが増える不具合を修正した。検証後の内容比較を既存の正規化比較へ統一し、不正入力を無変更として捨てない。失敗13件の再実行が全件成功し、修正後のgradient・塗り・αの関連20件も成功した。全体と再実行を合わせた確認であり、修正後に全458件を再実行したという意味ではない。

独自サンプルを両テーマで撮影し、液面のRGB・α変化をSVGから実ピクセルへ描いて検証した。本番ビルドは初期JS545.43kB（gzip 164.69kB）、既存の500kB超警告は継続。放射gradient・多点stop・図上ハンドル・pattern・αの一括編集は後続。

![線形グラデーション・ライト](../assets/frontend-ux/gradient-paint-light.png)

[ダーク](../assets/frontend-ux/gradient-paint-dark.png)・[保存契約と操作](../design/graphics/linear-gradient-design.md)・[読込用サンプル](../../examples/gradient-paint.project.json)・[撮影スクリプト](../../scripts/capture-gradient-paint.mjs)。

<a id="linear-gradient-foundation-progress"></a>

## 線形グラデーションの計算基礎（2026-10-20・日本時間）

[2色線形グラデーションの設計](../design/graphics/linear-gradient-design.md)へAstraレビューを反映した。矩形・楕円の塗りをenabledとsolid／linearGradientの判別型へ整理し、RGBとαの二重保存を避ける。単独Inspector・Symbol配色・共通色の拒否・入力保護の規則を具体化した。保存契約の再編とUI／共通描画への接続は次工程。

`linear-gradient.ts`で局所座標の端点計算を追加した。0°左→右、90°上→下。四隅の射影範囲から端点を作り、非正方形の45°でも角度を維持する。幅・高さ・角度の有限性を検査し、不要な加算overflowを避ける。

TypeScript全492件が成功（新規6件）。直交方向・非正方形45°・縦横比／角度を変えた全四隅の射影・正規化・不正値・大きな有限座標を確認した。この段階でProjectモデルと画面は0.17.0のまま。アプリでgradientを編集・表示できる完成とはしない。

<a id="asset-clipboard-progress"></a>

## 原本を含む図形clipboard（2026-10-20・日本時間）

[画像clipboardの第2段階](../design/images/image-clipboard-design.md)を実装した。画像なしは従来v1・4MiB、画像ありはv2・原本16MiB／encoded32MiB／metadata4MiBに分ける。選択した図形・依存Symbol・必要原本だけを同梱し、同じhashは1回だけ保持する。背景や未選択の資産は含めない。単体画像8MiBとProject／Storeの上限も維持する。

copyイベントのDataTransferへawait後に書き込まず、ユーザー操作中にPromise付きClipboardItemをAsync Clipboardへ渡す。snapshotと原本leaseを確保し、原本をProject・Undoへ入れない。cutは書込成功後にscope・revision・選択・draftを再検証し、変わっていればコピーだけとして削除を中止する。対応外や拒否で参照だけのコピーへ切り替えない。

pasteでは全原本のbase64・hash・metadata・実decodeを一時Storeで確認し、資産・Symbol・配置をまとめてUndo1回で確定する。同じhashは既存資産へ共有し、別Projectの資産IDは新IDへ対応付ける。容量不足や欠損では部分配置せず、現在Projectと履歴を保持する。繰返し貼付のcacheには原本base64を残さない。Projectモデルは0.17.0を維持する。

検証: TypeScript486件、型チェック（エラー・警告なし）・ビルドが成功。新規単体7件で原本の一度だけの同梱・バイト一致・別Projectへの混在pasteとUndo・同hash共有・依存限定・破損／不足／余分／寸法不一致・Symbol禁止・pin／dispose・容量上限・資産ID衝突の再対応を確認した。

新規ブラウザ7件が両テーマの別ブラウザ往復、原本・配置名・依存Symbol、繰返し貼付とUndo／Redo、書込成功後のcut、対応外／拒否時のclipboard保持、遅延cutのcopy-only化、破損と容量不足、共有定義禁止と遅延検証取消に成功した。容量不足は1枚目の取込成功→2枚目失敗を起こし、Project・履歴を保持し、未参照原本のStore.countが0へ戻ることを再検証した。関連するOS貼付9件・画像配置6件・既存clipboard8件も成功した（関連計30ケースを複数実行で確認。全453ケースの再実行ではない）。途中のViteモジュール識別を使う検証fixtureを修正し、初回ナビゲーションの一時timeoutも再実行で成功した。

Astraの読取専用レビューでも、容量・snapshot／lease・原子的確定・ID再対応・scope往復・base64の保持範囲を照合した。両テーマで実際のcopy→別Project読込→pasteを撮影し、原本の実ピクセルを確認した。初期JS536.37kB（gzip 162.57kB）、ZIP chunk16.40kB（gzip 7.67kB）。既存の500kB超警告は継続。画像差替え・トリミング・Symbol内画像は後続。

![画像原本を含む図形を別Projectへ貼付・ライト](../assets/frontend-ux/asset-clipboard-light.png)

[ダーク](../assets/frontend-ux/asset-clipboard-dark.png)・[撮影スクリプト](../../scripts/capture-image-placement.mjs)（`--clipboard`）。

<a id="image-paste-progress"></a>

## OS画像の貼り付け（2026-10-20・日本時間）

[画像clipboardの段階設計](../design/images/image-clipboard-design.md)へAstraレビューを反映し、第1段階の画面直置きを実装した。native pasteの文字列とFileを同期確保し、SCADA断片を優先、次に単一PNG／JPEGを既存の画像取込へ渡す。壊れたSCADA断片は付随画像へ切り替えず拒否する。入力欄・メニュー・Modal・previewでは横取りせず、共有定義では画像だけを理由付き拒否する。メニューpasteは明示操作でのみ`read()`を呼び、権限拒否時はCtrl／Command＋Vかファイル配置を案内する。

所有先・可視範囲・画面寸法を貼付開始時に固定し、clipboard待ちにもscopeのepochを追加した。画面／モードを離れて戻っても古い貼付・切取を再開しない。原本検査・共有・Undo・保存と未適用入力の保護は既存経路を共用する。Projectモデルは0.17.0を維持する。

検証: TypeScript479件、型チェック（エラー・警告なし）・ビルドが成功。新規単体5件で優先順位・形式／容量拒否・メニュー読取・代替形式・権限拒否を確認した。ブラウザのOS貼付9件と既存画像配置6件が成功し、既存clipboard8件も再検証して成功した（関連計23ケースを複数実行で確認、全446ケースの再実行ではない）。受渡しPNGのバイト一致とα128、原本共有、Undo／Redo、JPEG、壊れた画像、入力欄・preview・Symbol、draft取消／続行、遅延decode・遅延menu readを確認した。

初期JS532.33kB（gzip 161.06kB）、遅延ZIP chunk16.40kB（gzip 7.67kB）。既存の500kB超警告は継続。その後、図形と画像原本を一緒に運ぶ[第2段階](#asset-clipboard-progress)も追加した。

<a id="image-placement-progress"></a>

## 画面上のImage配置（2026-10-20・日本時間）

[Imageの設計](../design/images/image-placement-design.md)に従い、Project 0.17.0で画面直置きの静止PNG／JPEGを追加した。現在参照の集計を背景＋Imageへ拡張し、最後の参照削除まで資産宣言を維持する。Rust／TypeScript／schema・現行サンプルを揃えた。最小ZIP profileは`banto-scada.image-project` version 1へ更新し、旧0.16.0・背景profileの自動移行は行わない。

ファイルメニュー「画像を配置」から原本を選ぶ。取込開始時の可視範囲と所有画面を固定し、元画像を拡大せず、画面内の可視部分の80%以内へ比率を保って置く。画面と重ならない場合は画面中心を使い、描画後に配置を見える位置へ出す。非同期取込の途中でProject・画面・編集scopeを離れた依頼は復活させない。

画像はcontainで枠に収め、余白も選択できる。枠の幅／高さ・座標・回転・配置opacity・配置名、移動・整列・複製・ロック／非表示・Undo／Redo・ミニマップ／表示プレビューを既存操作へ接続した。「元比率へ戻す」は枠の幅から高さを計算し、中心と回転角を維持する。原本名・寸法と配置名は独立する。画像にRGBや色αの欄は出さない。

画像混在の共通色は理由を示して無効にし、編集コマンドも全体を拒否する。画像のコピー／切り取りはclipboardへの書込み・削除の前に拒否し、画像を含む貼付データも拒否する。画像以外だけのclipboardは継続する。Symbol内画像はschemaと編集コマンドで拒否する。画像同梱保存では背景・配置画像・原本・設定を別環境へ復元する。

検証: TypeScript474件・Rust27件・Clippy・型チェック（エラー・警告なし）・本番ビルドが成功。新規単体6件で参照共有と最後の宣言除去、比率復帰の中心保持、混在色・clipboardの原子的な拒否、Symbol禁止と欠損参照、初期枠を確認した。RustもImage参照とSymbol内禁止を検証する。

新規ブラウザ6件が全件成功。両テーマの実撮影ピクセル・contain余白の選択・枠と回転・opacity・配置名と原本名・別ブラウザへの原本一致の復元、背景との共有・複製・削除・Undo、clipboard保護・色の無効化・遅延decode取消、ドラッグ／枠resize・ロック／非表示を確認した。関連する背景10件・既存clipboard8件・メニュー6件・新規Project5件・下部パネル8件・回転13件も成功した（複数回の関連検証を合算した計56件。現在の全437ケースを一括再実行したものではない）。

両テーマの実画面を撮影し、画像の実ピクセルを確認してから保存した。初期JSは529.88kB（gzip 160.92kB）、遅延ZIP chunkは16.40kB（gzip 7.67kB）。既存の500kB超警告は継続し、分割・性能評価は後続。OS画像clipboard・画像差替え・cover／stretch・トリミング・Symbol内画像・正式Runtimeの完成ではない。

![画像配置と原本情報・ライト](../assets/frontend-ux/image-placement-light.png)

[ダーク](../assets/frontend-ux/image-placement-dark.png)・[撮影スクリプト](../../scripts/capture-image-placement.mjs)。画像素材は独自生成した静的な設備参考図。

<a id="background-image-progress"></a>

## 背景画像と画像同梱の最小package（2026-10-20・日本時間）

[画像保存基盤の設計](../design/images/image-assets-design.md)に従い、Project 0.16.0へassets宣言と画面の背景参照を追加した。Rust／TypeScript／schema・生成・現行サンプルを揃え、旧0.15.0は自動移行しない。資産IDの全体一意性・hash共有・参照一致・寸法／容量を共通fixtureで検証する。原本をProjectやUndoへ複製しない。

プロジェクトの画面設定から取込／差替え／解除し、contain・cover・stretch・元サイズと不透明度を明示適用する。差替えで表示設定を保持し、同じ原本は既存資産を再利用する。背景色と図形は保持し、Editor／表示プレビュー／ミニマップへ共通表示する。背景は通常選択に含めない。最後の参照解除で宣言を外しても、履歴が必要とする原本は保持し、Undo／Redoで復帰する。

画像ありは原本・宣言・checksumを同梱した `project.bantoscada`、画像なしはJSONで保存する。ファイルメニューを「Projectを開く／保存」に揃え、Ctrl／Command＋S・置換確認内も同じ保存経路を使う。画像付きの単体JSON、壊れたZIP・宣言不一致・不足／余分なentryを拒否する。fflate 0.8.3（MIT）は遅延読込し、宣言サイズと実展開量を制限する。

非同期書出しは開始snapshotと資産leaseを保持し、完了後も後続編集を未保存として残す。書出し中は対象名を示し、重複要求を案内する。Project差替え後のbaselineを更新しない。Astraレビューで指摘された「別画面・モードへ移動して戻ると古い取込が復活する」境界を、scope変更時の依頼失効で防いだ。IME確定Enterの誤適用も保護した。

検証: TypeScript468件・Rust26件・Clippy・型チェック（エラー・警告なし）が成功。新規契約・Store・package検証で原本共有・宣言照合・ZIP切れ／暗号化／重複／不正パス／実展開量・標準deflateを確認する。

ブラウザ全430件の実行では426件が成功し、4件は旧テストの不整合だった。背景用file欄とProject読込欄の区別、Text書式を保持するfixture、表示文字と計測ノードの区別、assetsを含む保存キーの期待値を更新した。アプリは変えず、該当ファイルと新規背景テストの計28件が全件成功し、追加GC検証1件を含む現在431ケースの成功を、全体実行と再検証を合わせて確認した（単一の431件実行ではない）。新規背景テストは両テーマ・別環境へのpackage往復・原本一致・Undo・保存snapshot・遅延decode取消・画面／モードを離れて戻る境界・IMEを含む。追加でRedo破棄後の原本回収も確認した。型チェック（エラー・警告なし）・本番ビルド・両テーマの撮影も成功。撮影後に背景選択を日本語ボタンへ揃え、関連16件と実filechooser経由の1件を再検証して成功した。初期JSは524.79kB（gzip 159.63kB）、遅延読込のZIP chunkは16.40kB（gzip 7.67kB）。既存の500kB超警告は継続し、初期読込の分割・性能評価を後続に残す。

撮影ではSVGのDOM確認に加え、画像のdecode完了と実際の撮影ピクセル（背景上のタンク枠線）を確認してから成果物を保存する。両テーマで再撮影し、工程図と背景が揃っていることを目視確認した。

この最小profileは背景画像を持ち運ぶ段階実装。正式package全体・directory・contentHashと競合・Design Domain・配布管理・Image配置・OS画像clipboardの完成とはしない。

![背景画像を工程図へ適用した画面・ライト](../assets/frontend-ux/background-image-light.png)

[ダーク](../assets/frontend-ux/background-image-dark.png)・[撮影スクリプト](../../scripts/capture-background-image.mjs)。画像は独自生成した設備エリアの静的サンプルで、外部リポジトリの画面・素材を取り込んでいない。

<a id="image-assets-foundation-progress"></a>

## 不変画像Storeの基礎（2026-10-20・日本時間）

Astraレビューを[画像保存基盤の設計](../design/images/image-assets-design.md)へ具体化し、ProjectとUndoのJSONへ原本を複製しないAssetStoreを先行実装した。原バイトのhash共有・Blob／URLキャッシュ・内容と実decode・寸法／容量・APNG拒否・宣言一致を検証し、現在／履歴の保持集合と非同期I/Oのpinから安全に回収できるAPIを用意した。破棄済みStoreへ遅れて登録しない。

TypeScript442件と型チェック（エラー・警告なし）が成功。新規5件で不正内容・decode失敗・宣言不一致・方向による寸法交換・原本共有・metadataの防御コピー・pinとURL解放・処理中disposeを確認した。ブラウザ1件では実PNG／JPEGを生成してdecode・原本往復・PNGのα128・共有URLと回収を確認した。本番ビルドも成功し、既存のJSサイズ警告は継続。Project／履歴の保持集合・package入出力・背景画像UIへの接続は次工程。この時点で背景画像・Image配置の完成とはしない。

<a id="color-alpha-progress"></a>

## 単色と枠線のα（2026-10-20・日本時間）

Astraの読取専用レビューを反映し、[仕様](../design/graphics/color-alpha-design.md)に従ってProject 0.15.0へcolorAlphaとstroke.alphaを追加した。どちらも省略1・有限な0〜1。配置opacityを保持したまま塗り／文字／線／Symbol単色と枠線を別々に調整する。旧0.14.0は自動移行しない。

単一配置の色αは数値のEnter／フォーカス移動で確定し、枠線αは既存paintの明示適用を使う。塗りなし・Symbol定義色では保存αを表示して無効化し、再び有効にしたとき復帰する。既存RGB一括編集はαを保持。Symbol単色への切替は保存αも有効になると案内する。

描画は矩形／楕円のfillとstrokeを独立させ、線本体＋矢印と単色Symbolは合成後へ一度だけ適用する。Editor・プレビュー・ミニマップ・サムネイルと共用し、編集hit・選択枠・ハンドルを透過しない。gradient／pattern・α一括編集は後続。

検証: TypeScript437件・Rust25件・Clippyが成功。新規α6件と既存Symbol配色11件のブラウザ計17件が全件成功。別の実行で配置opacity4件・paint10件・共通色6件・線種8件も成功し、計45ケースの成功を確認した（単一の45件実行ではない）。型チェック（エラー・警告なし）・本番ビルド・両テーマ撮影も成功。初期JSは503.93kB（gzip 151.83kB）で既存のサイズ警告が継続する。線と矢印の透明hitは実座標のクリックで選択を確認し、Symbolの重なりはSVGをcanvasへ描画して非重複部と重複部のαが全て51/255になることを検証した。旧Symbol配色テストはText計測用ノードまで集計していたため、表示文字を対象に直し再検証した。

![塗りと枠線のα・ライト](../assets/frontend-ux/color-alpha-light.png)

[ダーク](../assets/frontend-ux/color-alpha-dark.png)・[撮影スクリプト](../../scripts/capture-color-alpha.mjs)。

<a id="opacity-progress"></a>

## 配置全体の不透明度（2026-10-20・日本時間）

[仕様](../design/graphics/opacity-design.md)に従い、Project 0.14.0へ任意のopacity（省略1・有限な0〜1）を追加した。矩形／楕円・Text・Polyline・Symbol配置と共有定義内部に適用し、既存の寸法・色・paint・visible・lockを保持する。旧0.13.0は自動移行しない。

単一選択で百分率をEnter／フォーカス移動で確定、Escで取消。未適用の名称等を保持し、0%も透明hit領域とレイヤーから選べる。Symbolは合成後に一度適用し、子のopacity・両色モードと共用する。選択枠・操作ハンドルは不透明を維持。Undo／Redo・JSON・clipboardも保持する。一括編集とpaintごとの色αは後続。

検証: TypeScript434件、Rust24件とClippyが成功。関連ブラウザ22件（不透明度4件・数値10件・clipboard8件）が全件成功。先行実行で線種8件も成功し、新規Symbol検証のselect対象をformから実際のselectへ修正した。配置opacityの仕様変更による既存操作の変更はない。型チェック（エラー・警告なし）・本番ビルドと両テーマ撮影も成功。初期JSは501.55kB（gzip 151.35kB）で既存のサイズ警告は継続し、初期読込の分割を後続とする。

![配置全体の不透明度・ライト](../assets/frontend-ux/opacity-light.png)

[ダーク](../assets/frontend-ux/opacity-dark.png)・[撮影スクリプト](../../scripts/capture-opacity.mjs)。選択したポンプを45%にし、静的な工程図で見え方を確認する。

<a id="line-style-progress"></a>

## 実線・破線・点線（2026-10-20・日本時間）

[仕様](../design/graphics/line-style-design.md)に従い、Polylineと矩形／楕円の枠線へ共通の任意lineStyleを追加し、Project／最小Runtimeを0.13.0へ更新した。省略は実線で、0.12.0は自動移行しない。Rust／TypeScript／schema／現行サンプル・生成経路・版の検証を同期した。描画用のdash配列は保存せず、破線は線幅の4／2倍・butt、点線は0／2倍・roundから求める。矢印は実線、hit領域は連続したままで、線種だけではboundsを変更しない。

単一の線はオブジェクトフォーム、枠線はpaintフォームで明示適用する。複数選択は現在の共通／混在と「変更なし」を区別し、指定した項目だけを変更して1回のUndoにする。幅・色だけの更新では線種を保持し、無枠を含む新設は既存の「あり」と色・幅の明示規則を維持する。なしと線種の矛盾・ロック混在・異種選択は全体を拒否する。Astraのレビューを受け、JSONの明示solidを単独paintで無変更適用しても履歴を増やさないようにした。

検証: TypeScript431件・Rust23件・Clippy・型チェック（エラー・警告なし）・本番ビルドが成功。新規ブラウザ8件で両テーマの単独適用・幅に比例する間隔・矢印・Undo／Redo／JSON・ミニマップ／表示プレビュー、明示solidの無変更、枠線プリセット、一括・非表示・無枠新設・指定解除、入力保護・ロック、点線の隙間、色・回転・両Symbol色モードを確認した。

既存65件を含む73件の実行では72件が成功し、残る1件は現在線種を加えた表示文言の期待値だった。アプリを変えず期待値を更新し、そのファイル8件の再実行が成功した。未適用線種を保った線幅だけのEnter確定も新規テストへ追記し、該当1件を再検証した。α・gradient／pattern・画像はこの区切りへ混ぜていない。

![実線・破線・点線を工程図へ適用した画面・ライト](../assets/frontend-ux/line-style-light.png)

[ダークの実画面](../assets/frontend-ux/line-style-dark.png)。配管3本とタンク枠の線種を表示する静的サンプル。[撮影スクリプト](../../scripts/capture-line-style.mjs)を使用した。Astraが両テーマの線種・矢印・ハンドル・入力欄を確認し、重大なUI問題はなかった。

ビルドは成功したが、初期JS chunkが500.84kB（gzip 151.12kB）となり、既定500kB超のサイズ警告が出た。警告の上限を上げて隠さず、初期読込の分割・性能評価を後続へ記録する。

<a id="history-023"></a>

## 追加要望の用語確認を反映（2026-10-20・日本時間）

ユーザー回答により、画面取込は「別画面を現在の画面内へ埋込表示」、メッシュは「斜線・網掛け・点の繰返しパターン」、子ウィンドウは「監視画面内の小窓」と確定した。[拡張設計](../design/proposals/scada-graphics-runtime-extension-design.md)・基準設計書・READMEを同期した。以下の前日記録の確認待ちは、この回答で解消している。

埋込Viewは同一Projectの画面参照・viewport・循環／使用先検証、Popupは通常の非モーダル詳細と確認Modalの区別を設計へ追加した。初期の読み取り表示を提案し、設備context／正式Runtimeの完成とは区別する。自由メッシュグラデーション・他製品converter・OS別窓を今回の対象から外し、線種・α→画像資産／背景・Image→gradient／pattern・画像貼付→埋込View／画面内Popupの順を具体化した。アプリ・schemaは変更していない。

<a id="graphics-runtime-extension-review"></a>

## 画像・描画表現・運用画面の追加検討（2026-10-19・同日後続）

ユーザーの「切りの良いところで検討」の指示に従い、フォルダードラッグを84022d5で保存した後、[拡張検討案](../design/proposals/scada-graphics-runtime-extension-design.md)を作成した。背景画像・画像取込／貼付、塗り／gradient／mesh、線種、透過色／α、Faceplate、画面取込、子ウィンドウ、kioskをAstraと照合し、実現方法・相対コスト・依存関係・受入条件を記載した。

追加機能は未実装。paint・線種・α→AssetStoreと持ち運べる保存→背景／Image→画像clipboard・gradient→画面／設備context・Runtimeの順を提案する。自由メッシュ・他製品converter・OS別窓／本番kioskは、初期の描画拡張より大きい工程として分ける。画面取込・メッシュ・子ウィンドウの意味はユーザーへ質問済みで、方式は未確定のまま比較する。今回の検討で認証を再開したり、正式package／Runtimeの完成扱いにしたりしない。Astraの最終レビューを受け、単色Symbolの配置色αを合成後のグループへ一度だけ適用する規則も提案へ追記した。

<a id="folder-drag-progress"></a>

## フォルダー自身のドラッグによる親変更（2026-10-19・同日後続）

Astraのレビューに従い、[仕様](../design/editor/folder-drag-design.md)のフォルダー名／アイコンから親を変更する操作を実装した。配置dragと判別型のセッション・token・scopeを共用し、既存move-folderへ接続する。保存する変更は対象フォルダーのparentIdだけで、配下の所属ID・座標・描画順・表示／ロックと配置選択を保持する。展開記号・操作ボタンは移動元にせず、終了後のclickで開閉しない。

自己・子孫・部分木の高さを含む16段超過をhoverから禁止し、moveカーソル・強調を出さない。移動元と配下の件数・非表示数、移動先／禁止理由を別行で案内し、長い文の後ろに理由が隠れないようにした。現在の親へは履歴なし、ルート解除・入力確認・Undo／Redoを既存経路で扱う。元親も開始時に固定し、確認後に変わっていたら中止する。

検索・対象自身の開閉を保持し、成功時は移動先の祖先を展開する。Astraの追加レビューにより、各スクロールframeで対象の存在・元親・世代／所有先・編集可否も確認する。深さの全件計算はframeへ入れず、sourceとdestinationの検証を分離した。Project 0.12.0・Rust・schemaは変更していない。Astraが両テーマの案内・移動先枠を確認し、重大なUI問題はなかった。

検証: TypeScript427件、型チェック（エラー・警告なし）、本番ビルドが成功。新規ブラウザ9件で両テーマのnative drag、locked／非表示配下と選択・開閉・座標の保持、自己／子孫／深さ・ルート／同値、Undo／Redo／JSON、入力確認・取消・不正値、検索条件外への移動、共有定義・世代変更、Undoによる元親変更での自動スクロール停止を確認した。既存の配置drag10件、フォルダーUI／保存16件、部品配置8件も成功した。

![フォルダーを予備設備の直下へ移動する前の案内・ライト](../assets/frontend-ux/folder-drag-light.png)

[ダークの実画面](../assets/frontend-ux/folder-drag-dark.png)。配置選択を保ったまま、フォルダーと配下の親を変更する案内状態。[撮影スクリプト](../../scripts/capture-folder-drag.mjs)を使用した。

<a id="text-style-progress"></a>

## Textの書式と枠内表示（2026-10-19・同日後続）

Astraの提案に従い、[仕様](../design/graphics/text-style-design.md)の単一Text書式と枠内レイアウトを実装した。Project／最小Runtimeを0.12.0にし、必須style（文字サイズ・標準／太字・左／中央／右）をRust／TypeScript／schema／生成経路／現行サンプルへ同期した。サイズは枠のリサイズから独立する。1行の文字列だけを保存し、改行の貼付を黙って削除しない。

文字サイズは既存の数値確定・Esc・IME保護、太さ・揃えは既存の明示適用を使い、他の未適用入力・Undoを維持する。実SVG外形と1.2倍行高で枠内を判定し、上下中央・左右余白2 unitで描画する。静的文字は書記素を保って末尾省略し、数値と取得状態は一部の桁を残さず全体を###へ置換する。さらに小さい枠はベクター警告、空文字は空表示にする。全文と枠不足の理由は編集用hit領域にも渡す。Quality／解決状態・Projectの元文字列・文字サイズは変更しない。

Astraのレビューを受け、非表示中の計測失敗をパネル表示復帰で再試行し、フォント完了／失敗にも追従するようにした。値・書式・枠寸法のkeyを追跡し、無関係な配置編集・選択・回転・ズームでは再計測しない。共通Primitiveにより表示プレビュー／ミニマップ／共有Symbol・サムネイルでも同じ表示契約を使う。フォント選択・同梱、複数行・縁取り・一括書式は後続。

検証: 書式・1行境界の共通fixtureをRust／TypeScriptで確認。新規ブラウザ9件と既存タグ表示3件が成功し、両テーマの書式・Undo／Redo／JSON、枠寸法と独立した文字サイズ、日本語・絵文字の省略と外形、数値状態の全体置換、極小枠・空文字、入力保護、回転と共有Symbol、非表示計測失敗からの復帰、フォント更新と余分な再計測の抑制を確認した。関連ブラウザ66件、TypeScript425件・Rust22件・Clippy・型チェック（エラー・警告なし）・本番ビルドが成功した。旧形式の大きなTextは枠寸法を保持して既定文字サイズを上限512へ収め、その境界をRust／TypeScriptで追加確認し、旧形式を含む工程図ブラウザ2件も再実行した。

![文字サイズ・太字・揃えと省略表示・ライト](../assets/frontend-ux/text-style-light.png)

[ダークの実画面](../assets/frontend-ux/text-style-dark.png)。見出しの太字・左揃え、説明文の中央揃えとポンプ名の省略を示す静的サンプル。[撮影スクリプト](../../scripts/capture-text-style.mjs)を使い、保存された元文字列は省略しない。Astraが両テーマの実画面を確認し、文字書式の操作・確定案内・省略表示に重大な問題はなかった。

<a id="interaction-snapshot-progress"></a>

## 編集途中の履歴変更に対する中断（2026-10-19・同日後続）

移動・サイズ変更・配管頂点のドラッグ開始時に、その画面または共有定義のモデル参照を保持する。Undo／Redo・削除などで同じIDの所有先が別のモデルへ切り替わった場合も、古い開始値から確定せず、プレビューとpointer captureを解除する。表示プレビューへの切替とEscも同じ中断処理を使う。

開始時の数値入力保護が同期確定した後で参照を保持するため、未適用の数値を確定してから始める通常のドラッグは継続する。画面・共有定義のIDだけで判定せず、Svelteの深いProxy化を避けた参照比較を使う。effectに加えpointer move／upの入口でも再確認し、更新とイベントの順番による古い編集を防ぐ。Project 0.11.0・保存契約・Rustは変更していない。

検証: 新規ブラウザ15件が成功。回転33°の配置について、3種類のドラッグそれぞれでUndo・Redo・削除・表示プレビュー切替後に古い編集が残らないこと、例外が発生しないこと、数値の同期確定直後でもドラッグと独立したUndoが機能することを確認した。既存の移動・数値確定・サイズ変更・回転・スナップ・範囲選択の関連ブラウザ36件、TypeScript421件、型チェック（エラー・警告なし）、本番ビルドも成功した。

<a id="object-rotation-progress"></a>

## 配置の回転（2026-10-19・同日後続）

[仕様](../design/editor/object-rotation-design.md)に従い、Project・最小Runtime・ローカルパッケージを0.11.0へ更新した。全配置に必須rotationを追加し、保存JSONは0以上360未満の有限角だけを受け付ける。UI／コマンドでは負角・360°以上を正規化する。同値・整数回転だけの違いは履歴を増やさない。旧0.10.0は自動移行せず拒否し、既存0.1.0の移行は角度0を補う。Rust／TypeScript／schema／現行サンプル・組込部品と生成経路を同期した。

単一選択のInspectorで角度をEnter／フォーカス移動により確定する。Esc取消、IME、十進数検証、他のdraft・ロック・非表示の既存規則へ接続した。共通の左右90°はツールバーと編集メニューへ置き、共有定義・他配置・位置・寸法を保持する。画面や定義内の矩形・楕円・Text・Polyline・Symbol配置を同じ契約で扱う。回転ハンドル、任意pivot、共通中心の複数回転は後続。

Editor／表示プレビュー／ミニマップ・定義サムネイルで回転を描画し、Symbol配置と定義内の回転を合成する。pivotはDOMではなくlocal layout／幾何bounds／宣言viewportの中心から決める。回転後の保守的な描画外接範囲を選択・整列・範囲選択・方向キー・貼付・選択fitへ共用する。選択外接枠の空白角はクリック領域にせず、回転した本体側のhit領域で背後の配置を遮らない。

サイズ変更は回転した本体辺へdeltaを逆変換し、反対辺を固定するorigin補正を行う。角は画面上の点をスナップし、辺は法線に射影して主成分軸でスナップする。PolyLineの頂点編集はpivot変化を補正し、未操作頂点を保持する。プレビュー・確定に同じ計算を使い、回転0の丸め・不動域・スナップは従来と揃える。リサイズカーソルも実際の向きへ合わせる。

Astraが保存契約・生成経路・描画合成・頂点補正・0°互換をレビューし、透明hit領域の修正を反映した。検証: TypeScript421件・Rust21件・Clippy・型チェック・本番ビルドが成功。新規ブラウザ13件で両テーマの描画経路、数値／90°・正規化／同値・Undo／Redo・JSON、サイズ／頂点の固定点、共有定義と非正方形Symbol、lock／hidden・IME／draft、狭幅、範囲選択／整列／選択fit、空白角のクリックと右クリックの共通グループを確認した。

全体ブラウザ369件を実行し、342件が成功した。残り27件は旧形式に補う角度0の期待値、新しい描画グループへのセレクター追従、小さいSymbol viewportでのCSS寸法量子化の判定に整理できた。アプリを変更せずテストを現行契約へ更新し、その27件を含む5ファイル42件の再実行が成功した。倍率の許容は固定小数桁からSVG寸法の1/64 CSS pxへ換算する判定にし、実際の描画精度を検証する。Astraが両テーマの実画面を確認し、角度入力・選択枠・ハンドル・操作密度に重大な表示問題はなかった。

![ポンプ配置を90°回転した画面・ライト](../assets/frontend-ux/rotation-light.png)

[ダークの実画面](../assets/frontend-ux/rotation-dark.png)。共有定義・ラベル・配管を変更せず、配置の角度を90°としている。配管の自動接続は行わない。[撮影スクリプト](../../scripts/capture-rotation.mjs)を使用した。

<a id="rotation-foundation-progress"></a>

## 配置回転の計算基盤（2026-10-19・同日後続）

Astraの提案に従い、次の工程を[配置の回転](../design/editor/object-rotation-design.md)とした。現時点では**座標計算の基盤だけで、回転の保存・UI・Rendererへの接続は未実装**。Projectは0.10.0を維持する。

有限角の正規化・正確な直角変換・local／所有先座標変換・描画外接範囲、反対辺を固定する回転後リサイズ、未操作頂点を固定する暗黙pivot補正を独立した関数にした。角は画面上の点、辺は法線への射影と主成分軸でスナップする。既存リサイズの丸めは既定で維持し、新しい計算では吸着後の二重丸めを避ける。Astraレビューにより、微小な負角が360へ丸まる境界を修正し、頂点pointerの不動域・delta丸め・両軸吸着を既存関数と比較した。方向キーはpointerの前処理とは分離する。

検証: 新規19件を含むTypeScript416件・型チェックが成功。既存のサイズ変更ブラウザ2件と本番ビルドも成功し、現在のアプリ操作を維持している。次に保存モデル・描画経路・数値UI・既存操作への接続を行い、そこで回転機能の完了を判定する。

<a id="layer-drag-progress"></a>

## レイヤー配置のドラッグによる所属変更（2026-10-19・同日後続）

[仕様](../design/editor/layer-drag-design.md)に従い、配置の名称／アイコンからフォルダーへドロップして所属を変えられるようにした。選択済みの行からは選択全件、未選択行からはその1件を対象にし、選択自体は変えない。フォルダー行全体を移動先として強調し、挿入線や描画順変更には使わない。ドラッグ中は対象・非表示件数・移動先パスと、ルートへ外す領域を表示する。案内を一行に固定し、移動先の長さによる行位置の変化を防ぐ。開始時のnative dragを妨げないよう、案内は最初のdragoverから表示する。

既存のset-folderとdraft guardを共用し、ドロップ前に対象ID・所有先・世代、ドロップ時に移動先を固定する。確認後に存在・ロック・所有先・移動先を再検証する。非表示配置を含めて明示移動し、ロック混在は全体を拒否する。専用MIMEのセッショントークンを使い、外部・部品パレット・取消済み・旧世代のドロップを編集しない。配置行・目・錠・操作ボタン・フォルダー自身を誤った移動先／移動元にしない。

座標・サイズ・描画順・表示・選択を保持し、複数所属変更を1回のUndoにまとめ、同値では履歴を増やさない。成功時は移動先を展開し、検索を保持する。長い一覧では端でスクロールし、取消・タブ／所有先切替でも停止する。Astraの読取レビューを受け、スクロールの各frameでもセッションの有効性を確認するようにした。Project 0.10.0・Rust・schemaは変更していない。

検証: 型チェックはエラー・警告なし、TypeScript397件、本番ビルドが成功。新規ブラウザ10件で両テーマの実マウス操作、単独／複数・未選択行・非表示・ロック、閉じた移動先、ルート解除、同値、Undo／Redo／JSON、入力取消／不正値／適用、native dragendを挟む保留、外部token・取消・タブ・世代、長い一覧の自動スクロールと停止、共有定義の所有先を確認した。既存のフォルダー操作と部品ドラッグ配置の関連ブラウザ21件も成功した。

![フォルダーへ配置をドラッグしている画面・ライト](../assets/frontend-ux/layer-drag-light.png)

[ダークの実画面](../assets/frontend-ux/layer-drag-dark.png)。撮影は所属変更前の案内状態で、移動先の直下へ入ることを示している。[撮影スクリプト](../../scripts/capture-layer-drag.mjs)を使用した。

<a id="selection-view-progress"></a>

## 選択範囲の表示（2026-10-19・同日後続）

[仕様](../design/editor/selection-view-design.md)に従い、ツールバーの全体表示の隣と表示メニューへ「選択範囲を表示」を追加した。キャンバス／レイヤーの配置行では修飾キーなしFも使える。1回だけ表示中心と倍率を合わせ、以後の選択やモデル変更へ自動追従しない。Project 0.10.0・Rust・Schemaは変更していない。

対象は枠線・線／配管・矢印を含む描画外形で、Symbolは既存のviewportを使う。各配置を画面の表示領域と交差させてから外接範囲を求め、画面外の配置同士だけで空の範囲が対象になることを防ぐ。非表示を含む場合は全体を無効にし、黙って除外しない。選択なし・参照切れ・全件画面外も理由付きで無効とする。visibleなlocked配置は許可する。部分的に画面外なら表示可能部分へ合わせ、完全に画面外の件数を通知し、選択と座標を維持する。

ルーラー・スクロールバーを除く実寸から各辺32 CSS pxの余白を取り、初回のバー出現時には実寸を再計算する。手動倍率の25〜400%を優先し、25%でも入らない対象は全体が収まると保証しない。極端な値のoverflowを拒否する。表示は画面別の既存viewへ保存し、「全体表示」でfitへ戻せる。

ツールバーのポインタ操作ではフォーカスを奪わず、有効／不正な数値のdraftも保持する。Project・選択・revision・Undoを変更しない。Tabやメニューを開くための通常のフォーカス移動では、既存の数値blur確定の規則を維持する。Fは入力・IME／229・repeat・修飾キー・メニュー・Modal・タグ選択中、連続配置と図形／サイズ／頂点・範囲選択・パンの途中には使わない。

検証: 型チェック（エラー・警告なし）・TypeScript393件・本番ビルドが成功。新規ブラウザ10件で両テーマの倍率・中心と一回表示、JSON／履歴不変、単独／複数、メニュー、数値draft保持、Fの境界とドラッグ、locked／hidden・画面外、1280×720・共有定義、25／400%を確認した。既存の倍率・ホイール・ミニマップ・数値確定・メニューとの関連ブラウザ34件も成功した。 Astraが両テーマの実画面と仕様を確認し、重大な追加修正はなかった。

![選択したSymbolへ表示を合わせた画面・ライト](../assets/frontend-ux/selection-view-light.png)

[ダークの実画面](../assets/frontend-ux/selection-view-dark.png)。共有定義の色で表示する配置を選び、表示だけを変更している。[撮影スクリプト](../../scripts/capture-selection-view.mjs)で撮影した。

<a id="selection-outline-progress"></a>

## 矩形・楕円の枠線一括編集（2026-10-19・同日後続）

[仕様](../design/editor/selection-outline-design.md)に従い、矩形・楕円だけの複数選択へ枠線の有無／色／幅を追加した。Project 0.10.0のpaintを使い、schemaは変更していない。現在の枠線あり／なし件数を示し、色・幅は枠線ありの対象だけで共通値／混在を集計する。全件なしでは現在の色・幅も「なし」と表示する。

変更指定は、枠線「変更なし」・色未指定・幅空欄から始める。既存枠線は色だけ／幅だけを変更でき、未指定属性と塗りを保持する。枠線なしを含む場合は「あり」と色・幅の両方を明示する。指定値は新設対象だけでなく選択全体へ適用する。「なし」と色・幅の同時指定はフォーム・コマンドの両方で拒否する。指定解除ボタンは値と未適用入力の保護状態を解除する。

共通set-outline-styleコマンドが、patch・型・ID・重複・色・幅・新設時の必要属性・ロックを事前検証する。非対応型を含む場合は対象を暗黙抽出せず全体拒否する。非表示対象は件数を示して編集でき、表示へ戻さない。同値・HEXの大文字／小文字だけの違いでは履歴を増やさず、明示適用を1回のUndoへまとめる。座標・本体寸法・塗り・所属・順を保持する。

フォームは世代／所有先／選択IDを固定し、独立draft・通常Enter／IME・全フォームの一括事前検証へ接続する。blurでは適用しない。共有定義の明示編集中は内部図形だけを変更し、親配置のモード・色・寸法を保持する。Symbolの単色描画では既存の単色指定を使い、定義色の配置では定義の枠線色を使う。

検証: 型チェック（エラー・警告なし）・TypeScript386件・本番ビルドが成功。新規ブラウザ10件で、部分指定・同値・Undo／Redo／JSON、枠線新設・明示解除・混在集計、指定解除とdraft保護、他フォーム不正時の一部適用なし、ロック・非表示・IME、混在型、両テーマの1280×720と共有定義を確認した。新規10件を含む、既存の共通色・線／配管・塗りと枠線・複数選択との関連ブラウザ35件が成功した。Astraが両テーマの実画面とフォームを確認し、最終コミットを妨げる重大なUX問題はなかった。

![矩形・楕円の枠線一括編集・ライト](../assets/frontend-ux/selection-outline-light.png)

[ダークの実画面](../assets/frontend-ux/selection-outline-dark.png)。現在の線幅は6で、幅8は未適用入力として表示している。[撮影スクリプト](../../scripts/capture-selection-outline.mjs)で撮影した。

<a id="shape-paint-progress"></a>

## 矩形・楕円の塗りと枠線（2026-10-19・同日後続）

[仕様](../design/graphics/shape-paint-design.md)に従い、Project・最小Runtime・ローカルパッケージを0.10.0へ更新した。矩形・楕円のshapeに必須paintを追加し、塗りの有無と枠線の有無／色／幅を分離した。旧0.9.0は自動移行せず拒否する。既存0.1.0の移行は塗りあり・枠線なしを補い、ID・幾何・revisionを保持する。

単一選択のInspectorに独立した明示適用フォームを追加した。塗りなしでも保存色を保持し、無効時は下の色欄を無効にして説明する。枠線なしはnullとし、再有効化時に前の線色／幅を復元する保証はしない。枠線の詳細は有効時だけ表示し、0より大きく64以下の幅を検証する。未適用入力・通常Enter／IME・複数フォームの事前検証・ロック・Undo／Redoへ接続した。

共通色は有効な塗りと枠線を変え、無効な項目を有効化しない。両方無効の形状を含む場合はフォームとコマンドの両方で全体拒否する。現在の共通色も有効な描画色から求める。非表示の配置は既存の明示編集を維持する。

本体寸法と枠線込みの描画外形を分け、幅／高さ・サイズハンドルは本体、選択枠・範囲選択・整列・中心配置・貼付は描画外形を使う。Symbolの単色は有効な塗り／枠線色だけを上書きし、線幅と有無を保持する。定義viewportは自動拡張せず、枠線が領域外へ出る場合は編集画面で案内する。テーマで図形の色を書き換えない。

ファイルメニューへ独自の塗り・枠線サンプルを追加した。複数選択の枠線一括編集、Textの縁取り・破線・角丸、回転・幾何グループ・動的状態は未実装。

検証: TypeScript380件・Rust20件・型チェック・Clippy・本番ビルドが成功。新規ブラウザ8件で両テーマの描画とミニマップ／プレビュー、明示適用・入力取消・一括事前検証、共通色、ロック・IME、Undo／Redo／JSON、狭幅、Symbolの単色／定義色と切れの案内を確認した。全体ブラウザ325件が成功した。数値入力を既存の十進数規則へ揃え、HEX色の大文字／小文字だけの差で共通色の履歴を増やさない調整後、新規9件を含む関連26件・TypeScript380件・型チェック・本番ビルドも成功した。Astraが両テーマの実画面をレビューし、重大な追加修正はなかった。

![矩形・楕円の塗りと枠線・ライト](../assets/frontend-ux/shape-paint-light.png)

[ダークの実画面](../assets/frontend-ux/shape-paint-dark.png)。枠線のみの楕円を選択し、保存中のpaintと同じ値を表示している。[撮影スクリプト](../../scripts/capture-shape-paint.mjs)で撮影した。

<a id="symbol-color-progress"></a>

## Symbolの静的な配色（2026-10-19・同日後続）

[配色の仕様](../design/graphics/symbol-color-design.md)に従い、Project・最小Runtime・ローカルパッケージを0.9.0へ更新した。Symbol配置に必須のcolorModeを追加し、Rust／TypeScript／Schema／サンプル・新規生成を同期した。0.8.0は自動移行せず拒否する。新規配置は配置の単色を使い、プロパティの「色の使い方」で共有定義の色へ明示切替できる。定義色の使用中も単色の保存値を保持し、切替で再利用する。

定義内の矩形・楕円・文字・線・矢印の静的配色を、Editor・表示プレビュー・ミニマップで共用する。定義の配色更新は定義色の配置へ反映し、単色の配置色を保持する。非表示の内部図形を表示へ戻さない。レイヤー／部品の小さなアイコンは種類表示を維持し、実配色のプレビューとして扱わない。

共通色で定義色のSymbolを含む場合は対象件数を示し、「配置単色へ切り替える」の明示チェックを必要とする。初期OFFで色だけの入力では適用できない。共通コマンドも確認フラグ・型・ID・ロックを検証し、全体を1回のUndoにまとめる。共有定義や配置の幾何・所属を変更しない。モードの未適用入力は独立フォームと既存の入力保護へ接続し、数値の確定と混同しない。

ファイルメニューに独自作成の「Symbol配色サンプルを開く」を追加した。既存のファイル置換・入力保護を共用する。状態別表示・タグ連動・型付きslot・Equipment／Faceplateは未実装。

検証: 型チェック・TypeScript339件・Rust19件・Clippy・本番ビルドが成功。新規ブラウザ11件で両テーマのEditor／preview／minimap、定義更新、モードと他フォームの入力保護、明示単色化、ロック・非表示、Undo／Redo、複製と別Projectへの貼付、サンプル読込と狭幅を確認した。全体ブラウザ317件が成功した。Astraの実画面レビュー後、単色の保存値と描画色を区別するラベル・説明の全幅化を調整し、関連ブラウザ18件・型チェック・本番ビルドも成功した。

![Symbolの単色と定義色・ライト](../assets/frontend-ux/symbol-colors-light.png)

[ダークの実画面](../assets/frontend-ux/symbol-colors-dark.png)。同じ共有定義の3配置で、配置単色と定義色を比較している。

![共通色による単色化の明示チェック・ライト](../assets/frontend-ux/symbol-color-conversion-light.png)

[ダークの単色化フォーム](../assets/frontend-ux/symbol-color-conversion-dark.png)。色コードは未適用・単色化チェックはOFFで、図面へ変更済みの状態ではない。[撮影スクリプト](../../scripts/capture-symbol-colors.mjs)で撮影した。

<a id="selection-line-progress"></a>

## 線・配管の一括スタイル編集（2026-10-19・同日後続）

Astraレビューに従い、複数選択のInspectorへ線・配管の線幅／終端矢印を追加した。現在値（共通値／混在）と適用する指定を分け、線幅は空欄、矢印は「変更なし」から始める。線幅だけなら既存の矢印を、矢印だけなら各線幅を保持する。矢印の「なし」は明示的な解除で、「終端」は最後の頂点と示す。数値は0より大きく64以下とし、0・不正文字・非有限値は空欄と区別して拒否する。

明示適用／通常Enterで、指定した項目だけを1回のUndoへまとめる。blurでは一括変更しない。入力を空へ戻すと変更指定を解除し、IME変換中のEnterを適用しない。同じ値への適用は履歴・revisionを増やさず、適用後は未指定へ戻す。図形・文字・Symbolを含む混在選択では線だけを暗黙抽出せず、線・配管だけの選択が必要と案内する。Symbol配置から内部の線は変更しない。

共通set-line-styleコマンドが全ID・重複・型・patch・ロックを事前検証する。ロック混在は全体拒否。非表示の線は対象件数を示して明示変更でき、表示へ戻さない。位置・頂点・色・所属・描画順・選択・表示中心を保持する。共有定義の明示編集中なら内部の線だけを変え、親配置は保持する。既存のPolyline属性を使い、schema 0.8.0は変更しない。

フォームは読込世代・所有先・選択IDを固定し、色・移動量など他の未適用入力と共存する。全フォームを事前検証してから適用し、不正入力で一部だけ確定しない。選択変更・モード切替・ファイル操作の既存draft guardを共用する。

検証: 型チェックはエラー・警告なし、TypeScript305件・本番ビルドが成功。新規ブラウザ8件で、部分指定・明示解除・同値・Undo／Redo／JSON、不正値と他フォームの事前検証、混在型・非表示・ロック、IME、共有定義、倍率・スクロール・選択、両テーマの1280×720を確認した。既存の共通色・数値確定・Inspector・範囲選択・共有Symbolの関連32件も成功した。長いInspectorをスクロールしても見出しと閉じるボタンを上端に残す調整後、両テーマの狭幅と既存Inspectorの関連9件が成功した。変更ファイルの整形・差分・相対リンクを確認した。

![線・配管の共通スタイル・ライト](../assets/frontend-ux/selection-line-light.png)

[ダークの実画面](../assets/frontend-ux/selection-line-dark.png)。`scripts/capture-selection-line.mjs`で撮影。線幅6・終端矢印は未適用入力で、図面へ確定済みの値とは区別する。

<a id="layer-folder-ui-progress"></a>

## レイヤーフォルダーの階層UI（2026-10-19・同日後続）

[詳細仕様](../design/editor/layer-folders-design.md)に従い、左のレイヤーを整理フォルダーの階層表示へ接続した。検索欄は1行を保ち、ルート作成アイコンを隣へ追加する。フォルダー行は開閉とフォーカスのみ。配置選択・Inspector・未適用入力を保持し、フォルダーを幾何グループとして扱わない。各階層でフォルダー順と配置の描画order順を使い、所属と描画順が独立すると明示した。

右クリック・操作ボタン・Shift+F10／Context Menuキーから子作成・改名・親変更・空削除へ進む。F2はフォーカス中のフォルダーを改名し、Deleteは空削除の確認を開く。以前の配置を誤って複製・削除・切り取らない。非空なら配置・子フォルダーの件数を示し、再帰削除や暗黙移動をしない。

配置の右クリック「配置の所属を変更」は単一／複数選択に対応し、所有先・対象名・非表示件数・現在の所属と移動先を表示する。現在値が共通なら同値確定は無効。混在なら未選択で、ルートを含めて明示選択が必要。Astraレビューに従い、開いてEnterを押すだけの誤解除を防いだ。同名フォルダーはフルパスとorderの補助表示で識別する。親変更では自己・子孫を除外し、子孫を含む16段上限を超える候補を無効にする。実行時もモデルで再検証する。

フォルダーパス・配置名等を横断検索し、一致した祖先と配下を一時展開する。空フォルダーも検索し、検索解除で通常の開閉へ戻す。検索外の選択とInspector入力を保持する。キャンバスから条件内の配置を選ぶと祖先を開き、通常の移動確定後も移動先を辿れる。表示中心は動かさない。

各ダイアログは確定までモデルを変えず、既存draft guardを通してから所有先・対象ID・読込世代を固定する。取消で起点へフォーカスを戻す。IME、背景の保存・Undo・複製、ネイティブUndoが背景の入力へ届く境界も保護した。確定ボタンはBantoのsolid／on-solidを使い、両テーマの通常・hoverで4.5:1以上を検証した。

検証: 型チェックはエラー・警告なし、TypeScript300件・本番ビルドが成功。新規ブラウザ13件で作成・改名・空削除・所属・親変更・Undo／JSON、ロック・非表示、検索・開閉・入力保持、canvasからの祖先展開、共有定義内部、再読込世代、両テーマ・1280×720・キーボード・IME・文字コントラストを確認した。全体ブラウザ298件が成功した（8.7分）。同じcanvas選択の再クリックでも祖先を開く調整後、フォルダー・Binding・共有定義使用先の関連21件を再確認して成功した。両テーマの実画面、整形・差分・相対リンクも確認した。

![レイヤーフォルダー・ライト](../assets/frontend-ux/layer-folders-light.png)

[ダーク](../assets/frontend-ux/layer-folders-dark.png)、所属変更ダイアログの[ライト](../assets/frontend-ux/layer-folder-target-light.png)／[ダーク](../assets/frontend-ux/layer-folder-target-dark.png)。`scripts/capture-layer-folders.mjs`で撮影した実画面。工程図は静的な編集サンプルで、Hub値や運転状態とは接続していない。

<a id="layer-folder-model-progress"></a>

## レイヤーフォルダーの保存契約（2026-10-19・同日後続）

[フォルダー設計](../design/editor/layer-folders-design.md)に従い、Project・最小Runtime・ローカルパッケージを0.8.0へ更新した。画面／共有Symbol定義に必須のfolders配列、配置に任意のfolderIdを追加し、Rust・TypeScript・Schema・現行サンプル・新規生成・組込Symbolを同期した。旧0.7.0の自動移行は追加せず拒否する。既存0.1.0移行は空のfoldersを補う。

UUIDの全体一意性、同じ所有先の親と所属、循環・自己参照、256件／16段の上限、名前・orderを検証する。作成・改名・親変更・所属変更／解除・空削除のコマンドを追加した。所属変更はロック混在で全体拒否、非表示配置も明示対象へ含める。フォルダー自身の整理は配下ロックを継承しない。座標・描画順・共有参照・表示を変えず、同値は履歴を増やさない。

画面・定義の複製と独立コピーはfolder ID・parentId・folderIdも再発行する。配置の同一所有先での複製は所属を保持する。clipboard断片の最上位配置は所属を外し、貼付先は常に直下。依存定義は階層を保ち、別Projectへ取り込む場合はIDを再発行する。同一Projectでは現存定義を再利用する。

この区切りは保存契約と共通編集処理のみ。左の階層表示・フォルダーのメニュー・移動先ダイアログ・パス検索は次の工程で、現在の平坦な一覧から操作はできない。

検証: 型チェックはエラー・警告なし、TypeScript単体296件、Rust18件、clippy、本番ビルドが成功。共有35ケースを画面／定義それぞれで確認し、全図形・Unicode・上限・不正参照を検証した。新規ブラウザ3件でメタデータ追加前後の図面画素一致、プロパティ変更と保存、画面／定義の複製、OS clipboardによる別Projectへの貼付を確認した。全体ブラウザ285件では282件が成功し、既存テスト3件の旧移行期待値・保存キー一覧・上限定義fixtureへfoldersを補った。修正後の対象3件を再確認して成功した。

<a id="layout-reset-progress"></a>

## 標準固定レイアウトへの復元（2026-10-19・同日後続）

Astraのレビューに従い、「表示」と常設メニューに「標準レイアウトに戻す」を追加した。起動時と復元時の既定値を共通定義にし、左右幅240px／288px・タグ参照高さ240px、左／プロパティ／タグ参照、メニューバー・ミニマップ・ルーラーを標準へ戻す。狭幅や利用可能な高さの制約による表示時のclampは維持する。タグ参照がない場合は空のパネルを無理に描画せず、表示設定だけを戻す。

作業中のアクティブタブ・ツリーの開閉・タグ参照の展開と検索・部品検索・レイヤー検索・部品表示形式・選択・未適用入力・テーマ・お気に入り内容は保持する。フォームを再生成せず、draftを適用／破棄せず、確認ダイアログも追加しない。Project・revision・Undo／Redo・schema 0.7.0を変更しない。浮動／再ドッキング・名前付き配置保存は未実装。

一括非表示の旧復帰状態を解除し、以後の表示切替が復元前の構成を復活させないようにした。寸法と表示をまとめて反映し、手動倍率と図面の表示中心を保持する。fitはfitのまま再計算する。パネルのリサイズ中なら操作を取り消し、その後のポインター移動で標準寸法が上書きされないようにする。結果を短い通知で知らせ、常設メニューへフォーカスを戻す。

幅・高さ・メニュー／ミニマップ／ルーラーの設定は既存のBanto UI設定へ保存する。保存できない項目があっても画面上の復元は維持し、警告を1件にまとめる。テーマ・お気に入り等の保存キーは変更しない。左右／下部の表示は従来どおりタブ内の表示状態で、任意の構成を名前付きで保存する機能は追加しない。

検証: 型チェックはエラー・警告なし、TypeScript単体215件・本番ビルドが成功した。新規ブラウザ10件で複数draft・タブ／ツリー／検索／テーマ／お気に入り・JSONの保持、一括非表示の復帰解除、再読込、参照高さ・展開・検索、25%／100%／400%／fit、保存失敗の警告1件、進行中のリサイズ取消、両テーマの狭幅を確認した。全体ブラウザ282件では281件が成功した（7.8分）。既存ツールバーのEnd／左端からの折返しが「下揃え」を末尾とする固定期待値で失敗したため、新しく追加した垂直の等間隔配置へ更新した。末尾の狭幅表示も確認に追加し、アプリコードを変更せずツールバー5件が成功した。相対リンク・整形・差分も確認した。

<a id="distribute-progress"></a>

## 中心の等間隔配置（2026-10-19・同日後続）

Astraのレビューに従い、ツールバー・編集メニュー・複数選択の右クリックへ「中心を水平方向に等間隔」「中心を垂直方向に等間隔」を追加した。3件以上で有効になり、既存boundsの中心で並べて両端を固定し、中間だけを移動する。図形間の隙間を均等にする機能とは区別して、操作名とガイドへ明記した。異なるサイズの図形では重なりが残る場合がある。

操作軸以外の座標・サイズ・形状・表示順・名前・Binding・共有参照を保持する。同じ中心座標なら既存orderで順序を安定させ、両端が同じ中心なら変更しない。スナップは適用せず小数座標を保持する。浮動小数点の丸めだけの差は変更しない。同値再適用ではrevision・履歴を増やさず、全体の変更はUndo1回にまとめる。

共通コマンドで件数・IDの存在と重複・方向・有限な中心座標を検証する。ロックが含まれる場合は全体を拒否し、非表示の配置は件数を示した明示操作の対象へ含めて表示状態を保持する。未適用の色等は既存draft guardで事前検証し、入力の適用と配置の変更を別々にUndoできる。共有定義を明示編集中なら内部図形が対象になり、親の配置データを変更しない。schema 0.7.0を維持する。

検証: 型チェックはエラー・警告なし、TypeScript単体215件・本番ビルドが成功した。新規ブラウザ6件で両方向、両端固定・同値適用・Undo／Redo・JSON、スナップON、色draftの事前検証、ロック・非表示、共有定義、両テーマ・狭幅・キーボードを確認した。関連する既存操作を含む回帰52件も成功した。複数選択の既存2件とF1ガイド1件も成功し、今回の関連検証は55件。ライト／ダークの実画面、図面の画素一致、相対リンク・差分も確認した。直前の共通色編集では全体266件が成功しており、今回の変更後は影響する領域の回帰検証を行った。

![3台のポンプの中心を等間隔に配置・ライト](../assets/frontend-ux/distribute-light.png)

[ダークの実画面](../assets/frontend-ux/distribute-dark.png)。`scripts/capture-distribute.mjs`は静的サンプルの3台を実際のコマンドで等間隔にして撮影する。Hubや設備操作には接続しない。

<a id="selection-color-progress"></a>

## 複数選択の色編集（2026-10-19・同日後続）

Astraのレビューに従い、Inspectorの複数選択へ「選択した配置の色」を追加した。「現在の色」と「適用する色」を分け、混在色は中立の斜線チップで示す。適用する色の欄は常に未指定から始め、空欄では変更しない。色コード（#RRGGBB）と色名・コード付きの6候補を用意し、候補クリックは入力だけを更新する。黒を暗黙に指定せず、設備状態を示す色名にも置き換えない。任意色はコードで指定でき、独自／ネイティブの色ピッカーは今回追加しない。

候補のキーボード操作、部分入力・不正値の保持、妥当な値だけの入力プレビュー、IME中のsubmit抑止に対応する。色を空欄へ戻すとdraftも解除する。blurでは適用せず、適用／通常Enterで全対象へ反映する。適用後は色の指定欄を未指定に戻す。同色への適用は大文字・小文字を区別せず履歴・revisionを増やさない。

共通set-colorコマンドが、対象IDの存在・空／重複・色の形式・ロックを適用直前に検証する。一部だけを変更せず、全体を1回のUndoへまとめる。配置の座標・名前・表示・Binding・Symbol参照を保持する。画面内では単色Symbolの配置色だけを変え、共有定義を変更しない。共有定義を明示編集中なら内部図形の色を変え、配置による単色指定は維持する。色以外の共通スタイル・状態別表示・透明度・線幅の一括編集は未実装。

対象件数と非表示件数を明示し、非表示の未ロック配置は再表示せずに変更できる。ロックを含む選択はフォームを閲覧専用にする。入力は読込世代・画面／共有定義・選択IDで区切り、適用先を再検証する。選択変更・画面切替・読込は既存draft guardを使い、移動量等と同時にdirtyなら全フォームを事前検証してから適用する。schema 0.7.0を維持する。

検証: 型チェックはエラー・警告なし、TypeScript単体209件・本番ビルドが成功した。新規ブラウザ6件で混在・未指定・取消・不正入力・同値適用・Undo／Redo・JSON、移動量との事前検証、ロック・非表示、共有定義、両テーマ・狭幅・キーボード・IMEを確認した。全体ブラウザ266件も成功した。両テーマの実画面・図面の画素一致・相対リンク・差分も確認した。

![共通色の未適用入力・ライト](../assets/frontend-ux/selection-color-light.png)

[ダークの実画面](../assets/frontend-ux/selection-color-dark.png)。`scripts/capture-selection-color.mjs`で撮影した。画像の色指定は未適用入力で、図面へ確定した状態とは区別する。

<a id="standard-names-progress"></a>

## Project名とF2／F1（2026-10-19・同日後続）

「ファイル」→「プロジェクト名を変更」で左のプロジェクト設定を開き、名前欄へフォーカス・全選択する。フォームは未適用入力として保持し、適用ボタン／通常のEnterで共通コマンドへ渡す。blurでは確定せず、IME変換中のEnterやsubmitでは変更しない。前後空白をtrimし、空白だけ・契約の上限を超える名前を拒否する。正規化後の同値適用は履歴を追加しない。

Project名の変更は既存manifest.nameだけを使い、UUID・画面・配置・共有定義・タグ参照・schema 0.7.0を変えない。ヘッダーとプロジェクトの根へ反映し、Undo／Redo・JSON読込／書出し・未書き出し判定へ含める。ダウンロードのファイル名や保存先を変更する機能ではない。フォームは読込世代とProject IDで区切り、別の操作によるモデル更新でも未適用の文字列を上書きしない。別のフォームもdirtyなら既存の入力保護を使う。

F2は、フォーカス中の画面タブ／画面一覧行ならその画面名、レイヤーの配置行ならその配置名へ移動する。キャンバス本体では単一選択の配置名へ進む。同じ対象の未適用入力は保持し、別の対象へ移る場合はdraft guardで取消・適用・破棄を選べる。非表示の配置はレイヤーから明示して編集でき、ロック中やキャンバスの複数選択では名前欄へ移動しない。入力欄・メニュー・ダイアログ・表示プレビュー・IME・リピート・修飾キー併用ではF2による移動を行わない。右クリックにも「配置名を変更」を追加した。

F1は既存の操作ガイドを開く。他のダイアログや処理中には重ねず、閉じると起点へフォーカスを戻す。画面名・Project名のフォームにもIME中の誤submit防止を適用した。

検証: 型チェックはエラー・警告なし、TypeScript単体205件と本番ビルドが成功した。新規ブラウザ6件と既存の画面右クリック・左ツリーを含む14件を確認済み。非表示のプロパティ・折り畳んだ設定の復帰も含め、全体ブラウザ260件が成功した（6.9分）。

<a id="visibility-progress"></a>

## 静的な図面の表示切替（2026-10-19・同日後続）

Astraのレビューに従い、`visible`（省略時true）を全図形と共有定義内部へ追加した。レイヤーの目のアイコンと単一選択の右クリックから変更する。表示プレビューにも反映する静的な設定であるとtitle・操作名・ヘルプに示す。非表示にする操作は対象の選択を解除し、入力は既存draft guardで保護する。再表示は位置・重なり・選択を勝手に変えず、同値設定は履歴を追加しない。入力適用と表示変更は別々にUndoできる。

非表示の配置をエディタ・ミニマップ・表示プレビューの描画、ヒット対象・範囲選択・全選択から外し、サイズ・頂点・選択枠も描画しない。レイヤーには薄い行と目の状態を残し、Inspectorからも再表示できる。共有定義内部の表示変更は全参照配置と部品・管理用サムネイルへ反映する。全図形が非表示でも保存データや定義を削除せず、編集画面に再表示の案内を出す。案内は表示プレビューへ含めない。

非表示は編集権限ではない。レイヤーから選択した配置はInspectorで編集でき、ロック中は既存の閲覧専用を維持するが、表示切替自体は許可する。選択中の非表示件数をツールバー・レイヤー・Inspector・右クリックの対象に明示する。キャンバスからの方向キー移動・非表示混在のドラッグ・Delete・切取は全体を拒否する。レイヤー・明示メニュー・Inspectorからの移動・整列・削除等は許可し、既存のロック制約は維持する。一部だけを黙って変更しない。

コピー・貼付・複製はvisibleとlockedを保持し、非表示の貼付をキャンバスで自動選択しない。タグ参照・Symbol使用先も保持し、一覧に非表示を示して、再表示せずにInspectorへ移動できる。Hubへの読取要求は表示状態から切り離して保持する。編集だけの一時非表示・動的な表示条件・フォルダー単位の切替・グループ継承は後続。

Project・最小Runtime・ローカルパッケージを0.7.0へ更新し、TypeScript・Rust・共有Schema・サンプル・新規生成を同期した。旧0.6.0の自動移行は追加せず拒否する。リリース前の互換性を保証しない方針を維持する。

検証: 型チェックはエラー・警告なし、単体202件・Rust17件（SDKモック接続2件を含む）・本番ビルドが成功し、Rust Clippyも警告なし。新規ブラウザ9件で工程図／ミニマップ／表示プレビュー、非表示選択の編集・再表示・履歴、全非表示の復帰とロック併用、入力の取消と適用、キャンバスと明示操作の分離、コピー・貼付・JSON、共有定義・サムネイル、タグ使用先、両テーマ・狭幅・キーボードを確認した。全体ブラウザ254件では253件が成功した（6.7分）。既存のパネル切替テスト1件は、表示ボタンのaria-pressedも選択件数へ含めたため失敗した。図形選択ボタンへ検証対象を限定し、同じケースを3回再確認した。アプリの変更は不要だった。長い配置名が目のアイコンへ重ならないよう行の余白を調整し、両テーマのブラウザ境界検証・実画面・相対リンクも確認した。

![非表示の配置と再表示の入口・ライト](../assets/frontend-ux/visibility-light.png)

[ダークの実画面](../assets/frontend-ux/visibility-dark.png)。`scripts/capture-visibility.mjs`で撮影した。

<a id="edit-lock-progress"></a>

## 配置の編集ロック（2026-10-19・同日後続）

Astraのレビューに従い、静的な表示切替と分けて編集ロックを実装した。全図形と共有定義内部へ任意のboolean `locked`（省略時false）を保存し、単一配置のロック専用コマンドを使う。レイヤーの錠アイコンと単一選択の右クリックから変更でき、ロック中はレイヤーで選択してInspectorからも解除できる。入力があれば既存のdraft guardを通し、取消・無効入力ではロックしない。入力の適用とロックは別々にUndoでき、同値設定は履歴を追加しない。

ロックしても図面・ミニマップ・表示プレビューに描画する。キャンバスのヒット対象・範囲選択・全選択から外し、レイヤーからは選択可能にする。選択枠は表示するが、サイズ・頂点ハンドルは表示しない。Inspectorはロック中の配置を含む場合に閲覧専用となり、変更不能の理由を表示する。解除・共有定義への移動は閲覧専用フォーム外に残す。錠アイコンには名前付きラベルと状態を付け、通常はホバー／フォーカス時、ロック中は常時表示する。

共通コマンドでも適用直前に検証し、名前・座標・サイズ・文字・Binding・参照先・独立コピー化・移動・整列・重なり順・削除・直接の複製を拒否する。ロックを含む複数選択は一部だけを変更しない。別の非ロック配置の並べ替えに伴うorder再採番は許容する。コピーは読取操作として許可し、切り取りはクリップボード書込前に拒否する。貼り付け・画面や共有定義全体の複製はロック属性を保持し、貼り付けたロック配置をキャンバスで自動選択しない。

これは権限や共有状態の固定ではない。Symbol配置をロックしても参照する定義の変更は反映し、定義内部のロックも内部配置の直接編集だけを防ぐ。Undo／Redo・Project置換・画面全体の管理操作もロック状態ごと扱う。静的な表示切替・編集時だけの非表示・動的な表示条件・グループ継承・ロック権限は未実装。

Project・最小Runtime・ローカルパッケージを0.6.0へ更新し、TypeScript・Rust・共有Schema・サンプル・新規生成を同期した。旧0.5.0の自動移行は追加せず拒否する。ロックはHubの読取投影やタグ参照を変更せず、認証延期とPLC直結禁止を維持する。

検証: 型チェックはエラー・警告なし、単体190件・Rust16件（SDKモック接続2件を含む）・本番ビルドに成功し、Rust Clippyも警告なし。新規ブラウザ7件でキャンバス／範囲／全選択の除外、Inspectorと解除・履歴、混在選択の原子的拒否、入力取消・適用・不正数値、OSクリップボード書込前の切取拒否とコピー／貼付・JSON往復、共有定義の移動・内部頂点、両テーマ・狭幅・キーボードを確認した。全体ブラウザ245件では243件成功、既存のパネル高さ100%と補助パネル復元の2件がタイムアウトした。後者は起動直後の編集ボタンの安定待ちで、前者は表示中心の待ちで停止した。アプリ・テストコードを変更せず、同じ2件を各3回（計6回）再実行し成功した。整形・相対リンク・差分・両テーマの図面画素一致も確認した。

![編集ロックと閲覧専用プロパティ・ライト](../assets/frontend-ux/edit-lock-light.png)

[ダークの実画面](../assets/frontend-ux/edit-lock-dark.png)。`scripts/capture-edit-lock.mjs`で撮影した。

<a id="placement-name-progress"></a>

## 配置名とレイヤー・使用先検索（2026-10-19・同日後続）

Astraのレビューに従い、表示／ロック／グループと切り離して任意の配置名を追加した。画面の基本図形・Text・折れ線／配管・Symbol配置と、共有定義内部の図形へ適用する。Inspectorの単一選択フォームで入力し、既存の適用・draft guard・Undo／Redoを使う。名前は最大200コードポイントの単一行、制御文字や前後空白を保存しない。フォームの入力上限は既存UIと同じ200 UTF-16単位。入力時の前後空白をtrimし、空欄はname属性自体を削除する。同値適用は履歴を追加しない。

名前がない場合は従来の種類・表示順（Symbolは共有定義名）へフォールバックする。重複名を許容し、識別・参照解決はUUIDで行う。複製・OSクリップボード・別Projectへの貼付でも名前を保持し、自動連番・一括改名は追加しない。画面上に名前を自動描画せず、Text文字列・タグ外部名・Symbolの共有定義名も変更しない。定義内部の名前はその定義の変更として扱う。

レイヤーは配置名・種類・従来の表示・ID・Text／外部名で検索する。改名で検索条件から外れても選択とInspectorを保持し、条件外の選択があることを一覧に表示する。検索は図面上の可視性を変更しない。長い名前は省略表示と全文titleを使う。Symbol使用先・タグ参照一覧も配置名で検索し、UUIDによる既存の移動・入力保護を維持する。

Project・最小Runtime・ローカルパッケージを0.5.0へ更新し、共通JSON Schema・TypeScript・Rust・サンプル・新規Project生成・現行検証を揃えた。旧0.4.0を自動移行せず拒否し、既存の0.1.0読込経路だけ現行形式へ更新する。クリップボードの外枠v1は維持するが、内部Projectは現行schemaで検証するため、旧0.4.0の断片も拒否する。リリース前の後方互換性を保証しない方針を維持する。

検証: 型チェックはエラー・警告なし、本番ビルドとTypeScript単体178件・Rust15件（SDKモック接続2件を含む）が成功。共有fixtureで各図形と定義内部の名前をRust／TypeScriptの両方で検証した。新規ブラウザ5件で検索条件外の選択保持、入力の取消／破棄・IME・同値適用、重複名とJSON往復・解除、共有定義内部、同名Symbol／Textの使用先から正しいIDへの移動が成功した。Unicode空白・区切り・末尾改行を含む共通fixtureを追加して、単体178件とRust15件を最終確認した。Rust Clippyも警告なし。ライト／ダークの実画面を撮影・確認した。全体ブラウザ238件も同じコードで成功した（6.7分）。

![配置名とレイヤーの実画面・ライト](../assets/frontend-ux/placement-names-light.png)

[ダークの実画面](../assets/frontend-ux/placement-names-dark.png)。`scripts/capture-placement-names.mjs`で撮影した。工程図の内容と色は両テーマで同じ。

<a id="new-project-progress"></a>

## 新しいProjectと標準ファイルキー（2026-10-19・同日後続）

「ファイル」と常設メニューに「新しいProject」を追加した。新しいProject／画面には個別のUUID v7を発行し、白い960×540の「画面1」だけを持つschema 0.4.0として編集モードで始める。履歴・選択・定義編集・読込世代をリセットする。空の初期内容は「新しいProject・未書き出し」と表示し、内容変更がなければ離脱確認を出さない。編集後は未書き出し表示となり、Undoで空の基準へ戻ると確認不要に戻る。

Ctrl／Command＋Nは新規作成、OはJSONのファイル選択、S／Shift＋Sは既存のJSONダウンロード。Shift＋Sは名前付き保存・保存先選択・既存ファイル上書きを実装したという意味ではない。ブラウザの予約キーが優先される環境ではメニューを使う。N／OはShift併用・IME・リピート・処理中・確認ダイアログ中に実行せず、タグ選択中はブラウザの新規ウィンドウ／開く／保存も抑止する。

新規作成は既存のdraft guard→内容変更確認を共用する。キャンセルではProject・選択・入力・履歴を保ち、適用して続行で内容が変われば、その後にProject置換の確認へ進む。開く操作はファイル選択とschema検証が成功してから入力の確認へ進むため、選択取消・不正ファイルではdraftに触れない。ファイル読込request・読込世代・input要素の接続を再確認し、古い非同期読込や以前のファイル選択先から現在のProjectを上書きしない。

検証: 型チェックはエラー・警告なし、単体150件（独立ID・現行契約の往復・初回編集Undoの2件を追加）・本番ビルドが成功した。新規ブラウザ5件で空の新規作成・編集モード・離脱基準・JSON往復・独立ID、入力／内容の取消と適用、Ctrl＋Oの選択取消・不正ファイル、Modal／IME／repeatの境界、古い非同期読込の拒否を確認した。全体ブラウザ233件も同じコードで成功した（6.1分）。

<a id="tag-picker-progress"></a>

## 数値Textへのサンプルタグ選択（2026-10-19・同日後続）

改訂Cのfixture UXとして、プロパティの外部名入力横からBanto Modalでタグ選択を開けるようにした。割付先の画面・Text配置・フィールドと要求型を表示する。候補は静的metadataの6件で、サンプル候補・Hub未接続・実在や接続成功は未確認と常設表示する。現在値は表示しない。数値8型を互換対象にし、「互換タグのみ」を外すとbit／stringも不適合の理由付きで閲覧できるが、割付できない。既存SymbolへのBOOL割付を追加したものではない。

階層はconnection／groupに相当する明示的なparent metadataから作り、externalNameのドットから推測しない。名称・外部名・型・単位・説明・階層名で検索し、一致階層は一時展開する。単クリック・ツリーの上下左右／Home／Endは候補と詳細の確認、フォルダーのEnterは開閉に限る。タグ行のEnter・ダブルクリック・「選択して入力」だけが外部名を返す。検索Enter・IMEの確定キーでは選ばず、非表示候補・不適合・フォルダーでは確定できない。

返却先はInspectorの未適用入力だけで、選択時にはProject・revision・Undoを変更しない。他の未適用項目と同じ「変更を適用」→JSON保存を使う。キャンセル・Esc・閉じるでは元の入力を保持し、起点へフォーカスを戻す。Projectのローカル読込世代・画面／配置・入力要素・catalog参照／世代・型を返却直前に確認する。対象変更や同じIDのファイル再読込でも古い候補を書き戻さない。手入力と空欄による割付解除は残し、存在・型が未確認であると表示する。

ダイアログ内では共通保存・Undo等を編集画面へ渡さない。入力欄以外のCtrl／Command＋Z・Yはブラウザの既定Undoも抑止し、背景の入力へ影響しないようにする。検索欄の文字編集は標準操作を使う。数値Textの保存契約とProject schema 0.4.0は変更しない。

実catalogやSDK／Hostとの接続、取得中／失敗・切断時の取得状態、catalog更新の実配信、大規模catalogの性能評価は後続。上流SDK契約は実接続の工程で再確認し、今回独自の購読やPLC直結を追加しない。catalogの世代拒否はmetadata helperの契約検証、Project再読込は実ブラウザで確認する。

![サンプルタグを選択する実画面・ライト](../assets/frontend-ux/tag-picker-light.png)

[ダークの実画面](../assets/frontend-ux/tag-picker-dark.png)。`scripts/capture-tag-picker.mjs` で撮影した。

検証: 型チェックはエラー・警告なし、単体148件（metadataの階層・型・世代・不透明な外部名の契約2件を追加）・本番ビルドが成功した。新規ブラウザ6件で候補確認→draft→適用→Undo、他の入力保持、検索・型フィルタ・非表示候補・IME、ツリーキー・Enter／ダブルクリック、ダイアログ内のショートカット境界、同じIDのProject再読込、両テーマ・狭幅を確認し、全体226件が成功した。追加のフォルダーダブルクリック・検索中の親移動・catalog世代の監視を調整し、検索欄の履歴が空の場合も背景へネイティブUndoが届くケースを検出した。ダイアログ外へのhistoryUndo／historyRedoのbeforeinputを取り消し、検索欄の通常Undo／Redoを保った最終関連29件（タグ選択8件・数値入力10件・保存8件・割付3件）が成功した。画像・整形・相対リンク・差分も確認した。

<a id="history-047"></a>

## 選択配置の方向キー移動（2026-10-19・同日後続）

キャンバス本体にフォーカスがあるとき、方向キーで選択した配置を1 design unit、Shift併用で10 unit動かす。倍率によらず同じ設計座標の移動量を使う。スナップONでは選択全体の左端X／上端Y（配管の線幅・矢印を含むbounds）を基準に操作軸の次のグリッド線へ進み、Shiftは10段階進める。全図形へ同じdeltaを適用して相対位置を保ち、負座標も許容する。境界の浮動小数誤差で同じ線に止まらないよう補正する。

既存move-manyとdraft guardを共用し、確認後も選択・編集対象・読込世代・モードを再確認する。キャンセルは入力・図形を保持し、確認中のキーを蓄積しない。レイヤーの矢印はツリー操作用に残し、入力・IME・Ctrl／Meta／Alt・サイズ／頂点ハンドル・パン・連続配置・プレビューのキー動作を横取りしない。未選択時の矢印は標準スクロールを使う。移動時の自動パンは行わない。1 keydownを1回のUndoとし、長押しは既存の最大50履歴を消費する。キーを押してから離すまでを1履歴へまとめる方式は後続。Project schemaは0.4.0を維持する。

検証: 型チェックはエラー・警告なし、単体146件（移動量とグリッド境界2件を追加）・本番ビルドが成功した。新規ブラウザ7件で3倍率の移動量・表示位置の維持・Undo、複数選択の相対位置とスナップ、入力の取消／適用・IME、入力欄・専用ハンドル・レイヤー・パン・プレビューとの分離、共有定義と連続配置を確認した。関連11件では既存スナップ／サイズ変更と新規5件が成功し、新規1件の入力欄の期待値を実際のtext型数値入力に合わせた。後続の関連21件では19件成功、新規2件のテスト操作（プレビュー復帰後の再選択、組込定義のpolyline選択）を現行UIに合わせ、同じアプリコードで新規7件を最終再実行して成功した。整形・差分・相対リンクも確認した。

<a id="rulers-progress"></a>

## 図面の原点・倍率に追従するルーラー（2026-10-19・同日後続）

編集キャンバスの上・左に22pxの固定帯を予約し、design unitのルーラーを追加した。帯は図面を覆わず、表示中の目盛りだけを生成する。大目盛りは倍率に応じた1／2／5系列で約64px以上の間隔を取り、小目盛り・負座標・ゼロを表示する。文字と線の太さは図面倍率で拡大しない。図面の範囲を背景で示し、画面・共有定義の寸法と実際の原点・スクロール・枠線へ追従する。グリッド表示やスナップとは独立した表示補助で、ガイド作成は今回の対象外。

「表示」および常設メニューから隠す／表示でき、BantoのUI設定 `scada.designer.rulers` に保存する。保存不能時もタブ内では切り替えを継続して通知する。手動倍率では切替前の表示中心を保ち、全体表示では領域からfitを再計算する。プレビューでは帯ごと隠し、編集へ戻ると設定を復元する。目盛りを読み上げ対象にせず、帯からの配置・範囲選択・パンは開始しない。選択・未適用入力・Project schema 0.4.0・revision・履歴は変更しない。

![ルーラーを表示した実画面・ライト](../assets/frontend-ux/rulers-light.png)

[ダークの実画面](../assets/frontend-ux/rulers-dark.png)。`scripts/capture-rulers.mjs` で撮影した。

検証: 型チェックはエラー・警告なし、単体144件（目盛り生成2件を追加）・本番ビルドが成功した。新規ブラウザ9件で25%／100%／400%／fitと縦横スクロール時の座標一致、表示中心・入力・選択保持、保存とプレビュー復帰、共有定義、両テーマ・狭幅・CSS 200%拡大、帯での連続配置抑止、設定保存失敗を確認した。CSS拡大の検証で固定の1px余白によるずれを検出し、実際のviewport境界へ合わせて9件を再検証した。調整前の関連18件（倍率・パン・ホイール）は成功、範囲選択・連続配置・パネル幅を含む追加34件は31件成功で、新規側の3件を位置補正とテストの操作ラベル修正後の9件に含めて成功を確認した。実画面の確認で画面情報と目盛りの重なりも調整し、ルーラー・Studio shellの最終12件を再検証して成功した。実ブラウザのページ倍率200%を試したという意味ではなく、CSS拡大の検証である。両テーマの実画面・整形・差分を確認した。

<a id="history-049"></a>

## OSクリップボードとDeleteによる編集（2026-10-19・同日後続）

編集メニューとキャンバス／レイヤー配置の右クリックにコピー・切り取り・貼り付けを追加した。配置一覧またはキャンバスにフォーカスがあるときはCtrl／Command＋C・X・VとDeleteを使える。入力欄の文字編集、IME、プロジェクトツリー、メニュー・ダイアログ、表示プレビューは横取りしない。キー連打によるDeleteは無視する。メニュー操作はClipboard API、標準キーはネイティブClipboardEventを使う。ブラウザの許可やセキュアコンテキストが必要な場合があり、失敗は通知する。古い内部コピーへ黙って代替しない。

コピー形式は4MiB上限の専用JSON（`banto-scada.objects` version 1）。形式・キー・Project検証を通し、通常テキストは図形化しない。配置の相対位置・重なり順・タグ参照と必要な共有定義をスナップショットに含める。同じタブの同じProject読込世代では現行共有定義を参照し、別タブ・別ファイル・再読込後では定義と内部図形も新しいIDで取り込む。貼り付けは表示中央へ置き、同じ内容・対象・表示範囲で繰り返すと20 design unitずつずらす。1回の貼り付け・切り取りは各1回のUndoで戻る。共有定義への入れ子Symbol・タグ付きTextの貼り付けは全体を拒否する。Project schemaは0.4.0を維持する。

未適用入力は既存の適用・破棄・キャンセルで解決してから実行する。切り取りは削除可能性を先に検証し、OSへのコピー成功後に削除する。非同期待機中にProject・読込世代・編集先・選択・未適用入力が変われば元を残し、コピー済み／切り取り中止と通知する。定義の最後の図形を切り取る場合はOSクリップボードも変更しない。

検証: 型チェックはエラー・警告なし、単体142件・本番ビルド・新規ブラウザ8件が成功した。全体204件の実行は203件成功、既存の配管頂点テスト1件がファイル再読込後のタブ待機で30秒を超過した。同じコードでスナップ関連3件を単独再実行し、すべて成功した。新規ケースはOSコピー／貼付・繰返し位置・Undo・Delete、通常テキスト拒否、書込拒否、非同期待機中の選択変更、入力欄の標準編集・未適用入力の取消／破棄、共有定義の読込世代境界、プレビュー／対象外領域、全定義図形の切取拒否を確認する。整形・相対リンク・差分も確認した。

<a id="history-050"></a>

## Windows標準に合わせたホイール操作（2026-10-19・同日後続）

ユーザー指示により、編集キャンバスにCtrl＋ホイールのポインタ基準ズームと、Shift＋ホイールの横スクロールを追加した。通常の縦スクロール・トラックパッドの横方向入力はネイティブ動作を維持する。ピクセル・行・ページ単位のwheelを正規化し、Shift操作では縦へ同時移動しない。Ctrl＋ShiftはCtrlのズームを優先し、Alt／Meta付きイベントは横取りしない。

Ctrlの上回転で拡大、下回転で縮小する。100px相当で倍率を1.1倍に変え、細かな入力も反映する。範囲は25〜400%。大きな図面の全体表示が25%未満なら、縮小指示で倍率を25%へ引き上げない。連続倍率はツールバーに現在値として表示し、既存の倍率選択・全体表示へも戻せる。仮想余白と既存のzoomAtを使い、ポインタ下の設計座標を可能なスクロール範囲内で保つ。

wheelはキャンバスのローカルリスナーで処理し、Ctrl操作を倍率の上下限でも消費してブラウザのページズームへ漏らさない。入力欄をフォーカス解除せず、選択・未適用入力・Project・履歴を変えない。途中の図形移動／サイズ／頂点操作、範囲選択、パンのプレビューは取り消してから表示を動かし、古い座標をmouseupで確定しない。連続配置の部品選択は保持し、古い配置ポインタだけを消す。

図面ズームを優先するのは編集キャンバス上のCtrl付きwheelのみ。ブラウザが同じ形式で送るピンチも含む。その他の領域、全体表示に固定している表示プレビュー、Ctrl＋`+`／`-`／`0`のキー操作はブラウザ標準を維持する。既存の保存・Undo／Redo・全選択・複製ショートカットは継続する。コピー／切り取り／貼り付け等、Windows標準操作の全項目が実装済みになったことは意味しない。

Project schemaは0.4.0を維持する。検証: 型チェック（エラー・警告なし）、単体138件（wheel単位・倍率計算の2件を追加）と本番ビルドが成功した。新規ブラウザ7件で縦／横の実ホイール、ポインタ下の座標保持、連続イベント、可変倍率表示、入力フォーカスとdraft保持、領域外・プレビューとの境界、上下限、図形移動取消、行／ページ単位、25%未満のfit、範囲選択と連続配置を確認した。viewport・ミニマップ・数値入力・範囲選択・連続配置と合わせた45件では44件が成功し、ホイールを使わない400%連続配置の固定座標クリックが1件失敗した。座標取得をレイアウト反映後に行うようテストの待機を調整し、連続配置9件＋ホイール7件の再実行は全16件成功した。整形・相対リンク・差分も確認した。

<a id="range-selection-progress"></a>

## 空白ドラッグによる範囲選択（2026-10-19・同日後続）

選択ツールで図面の空白から左ドラッグし、枠に完全に収まった配置をまとめて選択できるようにした。5 CSS px以上動かしてから枠を表示し、ポインタを放した時点で確定する。左右どちらから囲んでも同じ判定を使う。ドラッグ開始時のShiftは既存選択との和集合、通常ドラッグは選択を置き換える。小さな移動は従来の空白クリックとして選択解除、Shift付きなら既存選択を保持する。枠だけが触れる部分的な包含は選ばない。

倍率・スクロールを逆変換したdesign座標で判定し、グリッド／スナップは範囲の境界に適用しない。四角形・楕円・Text・共有Symbolの配置寸法と、配管の線幅・矢印を含む既存の選択境界を使う。Symbol配置は一つの配置として選び、定義編集時はその内部図形を対象とする。図面外へ出るポインタ位置は画面端へ制限するため、描画境界が画面からはみ出す図形はレイヤー／全選択から選ぶ。自動スクロールは追加していない。

選択候補の計算中は既存の選択とProjectを保持し、確定は既存のdraft保護を通す。座標欄からフォーカスを移す場合は数値のblur確定と描画更新を先に完了し、更新直後の最初のドラッグも継続できるようにする。数値変更と選択を履歴へ混在させず、不正数値は既存の確認・取消で保持し、IME変換中は選択を適用しない。取消では以前の選択と入力を保持する。確認を待つ操作は編集対象・Project読込世代と配置の存在を再検証する。Esc・pointer cancel・ウィンドウ非アクティブ・スクロール・ズーム／領域変更・編集対象／モデル／操作モード変更で途中の範囲を取り消し、後から古い選択を適用しない。Spaceや編集ショートカットへ移る場合も範囲を取り消す。パン・連続配置・プレビューでは開始せず、既存図形からの移動・ハンドル操作と分ける。

範囲選択だけではrevision・履歴・保存内容を変更せず、その後の複製・移動等は既存の複数選択コマンドを使う。Project schemaは0.4.0を維持する。選択ツールのツールチップと操作ガイドに操作を追記した。

![範囲をドラッグしている実画面・ライト](../assets/frontend-ux/range-selecting-light.png)

[確定後・ライト](../assets/frontend-ux/range-selected-light.png)、ダークの[ドラッグ中](../assets/frontend-ux/range-selecting-dark.png)／[確定後](../assets/frontend-ux/range-selected-dark.png)。`scripts/capture-range.mjs` で実アプリを撮影した。

検証: 型チェックはエラー・警告なし、単体136件（範囲の包含判定3件を追加）・全体ブラウザ188件が成功した。新規7件で25%／100%／400%、逆向き・Shift・空白クリック・Esc、未適用入力の取消／破棄、pointer cancel・スクロール、パン／連続配置／プレビューとの分離、共有定義内の選択と履歴非混入を確認した。さらに数値入力の追加1件で最初の範囲が取り消される問題を検出し、blur時のモデル反映を先に完了するよう修正した。調整後、追加ケース・範囲選択・数値入力・連続配置・複数選択の関連29件が成功した。不正数値の確認ダイアログは既存契約と揃え、取消後の入力保持とIME変換中の選択抑止も確認した。本番ビルド・両テーマの実画面・整形・相対リンク・差分を確認した。

<a id="history-052"></a>

## Projectファイル操作をメニューへ集約（2026-10-19・同日後続）

メニューバーに読み込み・保存が揃ったため、左下に常設していたProject JSONの読み込み欄・保存ボタンと、プロジェクトタブ内のサンプル読み込みを削除した。左パネルをツリー・部品の作業領域として下端まで使う。ファイル選択用inputはパネル外に非表示で保持し、「ファイル」メニューから既存の読み込み処理を呼び出す。

メニューバーを隠した状態でも操作を失わないよう、常設の「☰」メニューへ同じファイル操作を追加した。保存のCtrl+S、読み込みの検証・置換確認、保存時の未適用入力・数値入力保護は既存処理を共用する。保存状態は引き続きツールバーに表示する。Project schemaや保存形式は変更しない。

![左下のファイル操作を除いた実画面](../assets/frontend-ux/file-menu-light.png)

[ダーク](../assets/frontend-ux/file-menu-dark.png)、ファイルメニューを開いた[ライト](../assets/frontend-ux/file-menu-open-light.png)／[ダーク](../assets/frontend-ux/file-menu-open-dark.png)。`scripts/capture-file-menu.mjs` で撮影した。

検証: 型チェックはエラー・警告なし、本番ビルドと最終ブラウザ全181件が成功した。新規1件で左パネルの重複操作がないこと、ファイル選択ダイアログ経由の読込、メニューバー・左パネル非表示時のファイル操作、未適用入力の読込取消と保存時の破棄を確認した。既存の読込・保存テストはユーザーと同じメニュー操作へ移行し、期待する保存内容と入力保護は維持した。新規テストの保存後メッセージの期待値を修正して全体を通した。両テーマの実画面、整形・リンク・差分も確認した。

<a id="minimap-progress"></a>

## 工程図のミニマップ（2026-10-19・同日後続）

操作試作の右下のミニマップを、図面を覆わない下端の帯にお気に入りドックと並べた。現行Rendererを閲覧用として再利用し、実際の保存済み背景色・図形・共有定義を描画する。縮小図はアクセシビリティツリーから除き、主キャンバスと読み上げを重複させない。現在の表示範囲は図面内へ切り取った枠で表示し、手動倍率ではクリック／ドラッグで指した位置を中心へ移動する。端は既存スクロール可能範囲へ制限する。矢印キーは表示幅／高さの1/5ずつ移動し、Enter／Spaceは全体表示、ドラッグ中のEsc・pointer cancel・ウィンドウ非アクティブは開始位置へ戻す。全体表示中はクリックしても倍率と表示位置を維持する。

画面と共有定義それぞれの編集に追従し、編集対象・Project読込世代の変更では操作対象を作り直して古いドラッグを持ち越さない。表示移動は図形選択・Project・履歴・文字などの未適用入力を変更しない。数値欄のフォーカス移動での確定は既存契約を維持する。連続配置中にミニマップを操作しても部品を配置せず、ツールは継続する。

「表示」メニューで非表示／再表示でき、Banto UI設定 `scada.designer.minimap` にブラウザ内の表示選択だけを保存する。保存できなければ警告してタブ内で継続する。表示プレビューと補助パネル一括非表示では隠し、一括非表示から戻せば選択した表示状態を使う。Project schemaは0.4.0を維持する。浮動化や正式Runtimeの機能を追加したわけではない。縮小描画を追加しているため、大規模Projectでの性能評価・最適化は後続とする。

ライト・全体表示の実画面:

![ミニマップ付きのライト画面](../assets/frontend-ux/minimap-fit-light.png)

[ダーク・全体表示](../assets/frontend-ux/minimap-fit-dark.png)、200%表示の[ライト](../assets/frontend-ux/minimap-zoom-light.png)／[ダーク](../assets/frontend-ux/minimap-zoom-dark.png)、1280×720の[ライト](../assets/frontend-ux/minimap-small-light.png)／[ダーク](../assets/frontend-ux/minimap-small-dark.png)。`scripts/capture-minimap.mjs` で起動済みアプリの実画面を撮影した。

既存テストでページ全体からタグ・背景・共有定義の描画を検索していた箇所を、主キャンバスに限定した。縮小図にも同じ描画があるためで、Projectや表示内容の期待値は維持した。下部参照パネルの開閉は、summaryクリック直後ではなくネイティブdetailsのtoggleとSvelteの高さ更新を経てから表示中心の保持を終えるようにし、25%の表示で中心がずれるタイミングを修正した。

検証: 型チェックはエラー・警告なし、単体133件、本番ビルド、最終ブラウザ全180件が成功した。新規5件で表示位置と枠の追従・クリック／矢印キー・ドラッグ取消・全体表示・未適用入力・連続配置・表示設定の保存／復元・プレビュー非表示・画面／共有定義切替を確認した。参照パネルの中心保持の修正後、関連23件も成功した。ライト／ダークの全体・200%表示と1280×720の実画面、変更ファイルの整形・相対リンク・差分を確認した。

<a id="continuous-placement-progress"></a>

## クリック位置への連続配置（2026-10-19・同日後続）

操作試作の「部品を選んでからキャンバスへ置く」手順を、明示的な連続配置ツールとして追加した。通常の部品クリックは従来どおり表示中心への即時配置、ドラッグは従来どおりドロップ位置への配置を維持する。共通ツールバーの「連続配置」をONにして部品パネル／お気に入りの部品を選ぶか、部品の右クリックの「クリック位置へ連続配置」から開始する。部品を選ぶだけではProjectや図形選択・未適用入力を変更しない。部品を選ぶ前の待機中も、キャンバスで既存図形を動かさない。明示的な「現在の画面へ配置」のメニューは即時配置を使う。

選択中の部品はパレットとドックで表示し、下部に部品名・操作案内・終了ボタンを出す。ポインタには画面内だけ十字カーソルと＋を表示する。図面内のクリック位置を部品の中心として配置し、続けてクリックすれば同じ部品を追加できる。倍率・スクロールを設計座標へ変換し、スナップがONなら中心をスナップ、Altで一時解除する。画面外の余白・ドラッグと判定する5px以上の移動・pointer cancelでは配置しない。配置中は既存図形をクリックしても移動／リサイズを開始しない。

1回の配置は既存のコマンド1回でUndo／Redoできる。配置時に未適用の文字・タグ・色などがあれば既存の確認を通し、取消では入力と選択を保つ。無効な数値やIME変換中は配置しない。確認を待つ間の座標・部品・Project世代・編集対象・配置ツールの世代を捕捉し、終了や対象変更後に古い配置を再開しない。数値のEnter／blur確定や既存の入力保護は継続する。

Esc・終了ボタン・選択／パンツールで終了できる。キャンバス上の右クリック／操作キーも配置を終了し、その回は操作メニューを開かない。部品選択と配置成功後はキャンバスへフォーカスを渡し、続けてSpaceやEnterを使える。キャンバスにフォーカスしたEnterは画面内の表示中心へ配置する。Space／中ボタンは一時パンとして配置を中断し、解除後に継続できる。入力欄でのEscやIME、メニュー／確認ダイアログのEscは既存の責務を優先する。

画面・共有定義の編集対象、モード、Project読込世代が変わったら終了する。共有定義を対象に選んでいた場合、その定義がUndoなどで消えても終了する。共有定義の編集中は基本図形だけを使い、入れ子配置は作らない。単なる図形選択／revisionの変化では終了しない。ツール状態とポインタ位置はProject・Undo・ブラウザの保存設定に含めない。Project schemaは0.4.0を維持する。

実画面: [ライト](../assets/frontend-ux/continuous-placement-light.png)／[ダーク](../assets/frontend-ux/continuous-placement-dark.png)、[1280×720・ライト](../assets/frontend-ux/continuous-placement-small-light.png)／[ダーク](../assets/frontend-ux/continuous-placement-small-dark.png)。

検証: 型チェック（エラー・警告なし）、単体133件、本番ビルドに成功。全体実行では173件成功・余白クリックの新規テスト1件が失敗し、パネル幅の境界ハンドルに当たっていたテスト座標を画面外の余白内へ修正した。部品選択前の待機を加えた関連17件が成功し、フォーカス受渡しの調整後も数値入力を含む関連19件が成功した（全175ケースの成功を再実行を含めて確認）。新規9件で25%／100%／400%、スナップとAlt、一件ずつのUndoとEsc、未適用入力・無効数値・IME、既存図形の保護、右クリックとドック、Enterと一時パン、対象切替・同一Project読込・定義編集、画面外余白・pointer cancel・ドラッグ、共有定義が消えた場合の終了、選択前の待機・狭い画面の非overflowと終了時フォーカスを確認した。両テーマ・2サイズの実画面、整形・相対リンク・差分も確認した。

<a id="favorites-progress"></a>

## お気に入り部品ドック（2026-10-19・同日後続）

操作試作の下部ドックに対応する最初の実装として、編集時の作業領域下端にお気に入り部品を置いた。初期登録は組込ポンプ・バルブ・Text。部品パレットの各カードに独立した☆／★ボタンを付け、基本図形・組込シンボル・Projectの共有定義を登録／解除できる。登録は配置や共有定義作成を伴わず、検索・未適用の文字／タグ・図形選択・Project revision・Undoへ混入しない。数値入力からフォーカスが移る場合の通常の確定契約は継続する。

お気に入りはBantoのブラウザUI設定 `scada.designer.favorites` へ保存する。空の一覧も保存し、不正な設定形式は既定値へ戻し、未知の登録は無視する。登録順を維持し、上限は64件。基本図形と組込部品はProject共通、共有定義は表示名に「共有定義」を添えて組込部品と区別し、Project IDと定義IDの組で登録し、他Projectに同名／同IDの定義があっても表示しない。現在のProjectで削除された定義は表示せず、名前変更は現在の定義へ追従する。共有定義の編集中は基本図形だけを出し、入れ子配置を防ぐ。設定の保存に失敗してもタブ内の登録と編集を継続する。「表示」メニューの「お気に入りを標準に戻す」で、他Project向けの登録も含めた設定を初期化できる。

ドックのクリックは表示中キャンバスの中心へ配置し、ドラッグはドロップ位置へ配置する。いずれも既存の配置処理・入力保護・Project世代と編集対象の再確認・Undo／Redoを共用し、確認後に別画面へ置き直さない。右クリック／操作メニューから配置と登録解除ができ、解除後は残る部品か＋へフォーカスを戻す。＋は左パネルの部品タブを開く。登録のない場合も＋と短い案内を残し、復帰できる。

ドックは浮動パネルではなく、図面を覆わない下端の領域を予約する。部品が多ければドック内を横スクロールし、ページ全体を横に広げない。左パネルだけを隠しても利用でき、補助パネルの一括非表示ではドックも隠す。プレビューには出さない。連続配置や常設の最近使った部品、カメラなど未実装オブジェクトは追加していない。Project schemaは0.4.0のまま。

実画面: [ライト](../assets/frontend-ux/favorites-dock-light.png)／[ダーク](../assets/frontend-ux/favorites-dock-dark.png)、[1280×720・ライト](../assets/frontend-ux/favorites-dock-small-light.png)／[ダーク](../assets/frontend-ux/favorites-dock-small-dark.png)。

検証: 型チェック（エラー・警告なし）、単体133件、全E2E166件、本番ビルドに成功。共有定義の表示名の区別と標準復元を追加後、関連9ケースを再確認した（中心位置を画面の整数寸法とSVGの小数寸法で比較する確認は、1CSS px未満の許容差へ揃えて対象4ケースを再実行し成功）。新規の単体2件では設定形式・上限・重複・未知登録・Project分離・定義削除・入れ子防止を検証した。新規E2E4件では入力保持・登録時の非変更・確認取消／破棄・中心配置・Undo・設定再読込・Project非混入・左パネルの再表示、共有定義の名前追従・Project分離・定義編集、ドラッグ・登録解除後のフォーカス・両テーマ・狭い表示・プレビュー、保存失敗・全解除・標準復元を確認した。実画面・整形・相対リンク・差分も確認した。

<a id="history-056"></a>

## 操作試作を基準にした Studio 外観の適用（2026-10-19・同日後続）

ユーザー指定の `/workspace/scratch/scada-ux-prototype/preview-1920x1080.png` を画面全体の外観基準にし、ヘッダー・ツールバー・画面タブ・作業領域・左右パネルをまとめて調整した。以前の一覧のフラット化だけでは全体の配置・密度・色合いが反映できていなかったため、専用の `studio.css` にDesignerの外観を分離した。

ヘッダーはブランド・Project名・既存6メニュー・常設メニュー・テーマを1行にまとめ、下に小さな共通ツールバーと画面タブを配置する。狭い幅ではメニューを次行へ退避する。画面タブは保存済みの全画面を表示し、クリックは既存の入力保護を通す。左右／Home／Endはフォーカス移動だけ、Enterで切替。選択中画面とキーボードの移動先だけ横スクロールで見えるようにし、図面やページ全体の位置を動かさない。編集時は既存の画面操作メニューも利用できる。表示プレビューでは画面切替だけを残す。

明るい青白色／濃い青灰色の外枠と青緑のアクセントを、Bantoが解決したlight／darkへ連動させる。OS連動と既存テーマ設定の保存は維持する。左右固定を標準とするユーザー回答に従い、図面を覆う浮動パネルへは変えていない。パネルの境界調整、表示切替、下部参照一覧も維持した。プロパティには選択対象の種別／共有定義名と配置順を表示し、数値入力を中心に余白と文字密度を揃える。

作業領域とグリッドはドット表示とし、用紙の影と作業領域の囲い枠を外した。SVG内のドットは既存のグリッド表示切替と間隔設定に従う。Projectに保存された背景・図形色はテーマ変更で上書きしない。実画面の白い用紙は既存の明るい工程図サンプルが保存する背景であり、外枠の色と別に扱う。

これは外観と画面切替の適用で、試作の機能全体を移植したものではない。多色・立体的な設備シンボル、画面内の浮動／ドッキング、お気に入りドック、ミニマップ、連続配置、タグ選択・実catalogは後続。Project schemaは0.4.0を維持し、データ・履歴・入力保護の契約を置き換えない。試作の原本と外部リポジトリの画面・アセットは取り込んでいない。

実画面: [1920×1080・ライト](../assets/frontend-ux/studio-shell-light.png)／[ダーク](../assets/frontend-ux/studio-shell-dark.png)、[1280×720・ライト](../assets/frontend-ux/studio-shell-small-light.png)／[ダーク](../assets/frontend-ux/studio-shell-small-dark.png)。既存の明るい工程図サンプルと部品パレットを使い、グリッドを有効にして撮影する。

検証: 型チェック（エラー・警告なし）、単体131件、本番ビルドに成功。全E2E実行は158件成功・4件失敗で、旧グリッドのpath／strokeへの期待値、旧外枠の高さを前提にした低背時の分岐、SVG座標変換後の幅の文字列完全一致を確認した。ドットのcircle／fill、新しい作業領域でも高さ制約が働く550px、小数点以下8桁の許容差を使う数値比較へ更新後、対象4件を含む関連20件が成功し、全162ケースの成功を確認した。新規3件では画面タブの入力確認・取消／適用・名前変更・手動キーボード切替、左右パネルを隠した切替・プレビュー・両テーマとProject背景の非変更、多数画面の横スクロールとページの非overflowを検証した。ドットの濃さを調整後も型チェック・本番ビルドを再実行し、両テーマ・2サイズの実画面を確認した。

<a id="history-057"></a>

## ツリー行をフラットなデザインへ調整（2026-10-19・同日後続）

ユーザーの「カードに入れず参考デザインへ寄せる」という指示に従い、画面・レイヤー・共有シンボルの各行から常時の枠・背景・大きな余白を除いた。行が連続するツリーとし、hoverと選択時だけ淡い背景を付ける。プロジェクトは青、レイヤーは青緑の選択背景を使い、キーボードフォーカスは別の内側リングで識別する。行の操作ボタンも枠を外し、hover／focus時に表示する既存操作を維持した。

左パネルの余白・枝の間隔・件数表示を整理し、重複した画面名を含むレイヤー説明は短くした。共有シンボルも縮小アイコン付きの行へ揃え、サンプル／タグ参照への移動と下部ファイル操作の外枠も除いた。検索欄と設定用入力は操作欄として残す。Projectモデル・選択・入力保護・右クリックの契約は変更しない。

実画面はツリー表示の[ライト](../assets/frontend-ux/project-tree-light.png)／[ダーク](../assets/frontend-ux/project-tree-dark.png)、レイヤー検索の[ライト](../assets/frontend-ux/layer-tree-light.png)／[ダーク](../assets/frontend-ux/layer-tree-dark.png)を更新した。

検証: `pnpm check`（エラー・警告なし）、関連E2E28件、本番ビルドに成功。画面／レイヤー／共有定義の選択・右クリック・入力保護・キーボード操作、両テーマ・小画面を確認し、実画面を撮り直した。見た目の調整のためモデルの単体テストやschemaは変更していない。

<a id="history-058"></a>

## プロジェクト・レイヤーのツリー表示（2026-10-19・同日後続）

ユーザーの添付イメージをもとに、プロジェクトを「画面／タグ参照／シンボル／プロジェクト設定」の開閉できる枝へ整理した。Project 名・画面数・参照タグ数・共有定義数を表示し、画面行の選択・右クリック、共有定義の管理と使用先確認は既存コマンドを使う。タグ参照の枝から既存の下部参照一覧を展開・再表示できる。Hub catalog を示すものではない。設定には従来の画面管理・画面／定義の設定を収め、Project全体の新しい設定項目は追加していない。

レイヤーには1行の検索欄、開閉できる現在画面の枝、図形種別のアイコンと共有定義の縮小表示を追加した。検索対象は従来の配置ラベル・配置ID・保存済みの静的テキスト・外部タグ名。検索中も重なり順を維持し、タブ切替で検索文字を保持する。Project読込時には検索を初期化する。検索で配置を隠しても選択・図面・未適用入力は変更しない。下の配置ほど前面で、従来のShiftによる複数選択・右クリックを共用する。

開閉ではフォームを破棄しない。閉じた設定内の不正入力を適用しようとしたときと、画面の右クリックから名前変更するときは、設定の枝を自動で開いて入力欄へ戻す。開閉と検索はProject・revision・Undoに記録せず、schemaは0.4.0を維持する。階層の操作は標準のdetails/summaryと通常のボタンで提供し、未完成のARIA treeを付与しない。

**今回の範囲はツリーの外観と既存操作の整理。** ユーザー作成グループ、配置名の保存、目のアイコンによる表示切替、ドラッグによる階層変更、ロック、ピン留め、浮動は未実装。配置名・グループと保存契約、グループ順と全体の重なり順の関係は次のモデル変更で具体化する。種別ごとの自動分類をユーザー作成グループに見せかけない。

実画面: [プロジェクト・ライト](../assets/frontend-ux/project-tree-light.png) / [ダーク](../assets/frontend-ux/project-tree-dark.png)、[レイヤー検索・ライト](../assets/frontend-ux/layer-tree-light.png) / [ダーク](../assets/frontend-ux/layer-tree-dark.png)。

検証: 型チェック（エラー・警告なし）、単体131件、E2E全159件、本番ビルドに成功。検索欄のスタイル調整後も型チェックと関連E2E11件・本番ビルドを再確認した。新規E2E3件では閉じた設定内の未適用／不正入力・再展開・名前変更、検索時の選択／入力／順序／右クリック／タブ状態、タグ参照一覧への接続、タグ名検索、テーマとプレビューを確認した。両テーマの実画面は `scripts/capture-sidebar-tree.mjs` で撮影し、整形・相対リンク・差分も確認した。

<a id="history-059"></a>

## プロパティ数値のEnter／フォーカス移動での確定（2026-10-19・同日後続）

試作レビューへのユーザー回答に沿い、単一図形の x / y / width / height と線幅を、Enterまたはフォーカス移動で1項目ずつ確定するよう変更した。数値欄は下線表示とし、有限の十進数・指数表記を受け付ける。空欄・途中入力・非数・モデルが拒否する値は原文とエラーを保持し、Escでその欄だけを最後の確定値へ戻す。Enter後のblurや同値で履歴を重複させない。1項目の確定と後続の図形操作は別のUndoになる。

Inspectorのフォームkeyを revision 依存から Project 読込世代・編集対象・配置IDへ変更した。入力保護にモデル値のbaseline更新と1欄だけの確定を加え、revision更新でも他欄のタグ・文字・不正入力を保持する。色・文字・タグ・参照先などの明示適用、適用／破棄／キャンセルと全フォームの事前検証は維持する。これは同じDOMを維持する入力管理の改善であり、浮動／ドッキングに必要なDOMから独立したdraft管理全体の完了ではない。

IME中のEnterでフォーム全体をsubmitせず、composition終了前のblurは保留する。入力開始時の読込世代・画面／定義・配置を捕捉し、古い対象へ遅れて発生したイベントで別Projectを変更しない。保存時にもフォーカス中の数値だけを確定し、他のdraftがあれば従来の確認を通す。

Astraとのイベント順序の確認で、Canvasのpointerdownはblurに先行し、preventDefaultでblurが来ない場合もあることを確認した。編集・対象切替・保存の入力保護の前処理で、フォーカス中の数値を同期確定し、モデル・baseline・Rendererのpropsを反映してからgeometryを読む。IME中はこの境界で編集開始を止め、他のdraftや不正数値は従来の保護へ渡す。キーボードのリサイズと頂点操作も、保護通過後にIDから最新geometryを取得する。

対象は単一選択の数値プロパティ。画面／定義のサイズ設定、複数選択の相対移動は引き続き明示適用。Project schemaは0.4.0のまま、Banto・認証・Hub・設備操作は変更していない。

実画面: [ライト](../assets/frontend-ux/numeric-properties-light.png) / [ダーク](../assets/frontend-ux/numeric-properties-dark.png)。未適用のタグを残したまま数値だけを確定した例。検証: `pnpm check`（エラー・警告なし）、単体131件、E2E 全156件、本番ビルドに成功した。新規の単体2件と E2E 10件で十進数の検証、Enter／blurの単独確定と重複防止、同値、Undo／Redo、タグと文字のdraft保持、不正入力とEsc、モデル拒否、対象切替・同IDの再読込、IME中のsubmit抑止と遅れたblur、Ctrl+S、Canvasのドラッグ・リサイズ前の確定とgeometry、他draft・不正入力・IMEがある場合の編集開始保護を確認した。新規E2Eは1920×1080、既存の小画面と両テーマの検証も成功した。従来の数値を未適用のまま残す想定だった入力保護テストは、明示適用を継続する色へfixtureを移し、数値1項目ごとのrevision／Undoを期待値に反映した。両テーマの実画面、変更ファイルの整形・差分・相対リンクを確認した。

<a id="history-060"></a>

## サイドチャットの操作試作レビュー（2026-10-19・同日後続）

ユーザー提供の `/workspace/scratch/scada-ux-prototype` を Astra がレビューし、[試作デザインの適用レビュー](../design/editor/prototype-design-review.md)へ記録した。現行 `2e3fde6` と設計書・ソースを照合し、外観は適用可能、全面置換は非推奨と評価。浮動／ドッキングの入力保持、多色・状態別 Symbol、回転・接続、実タグ・Host 接続を高コストまたは別工程として分けた。試作の自動確定・未適用タグの破棄・固定BOOLカタログ・移動禁止のピンを、そのまま本体契約として採用しない。

原本を変更せず `/tmp` のコピーで分割ソースと配布用 `standalone.html` を再検証し、双方で代表操作31項目成功・ブラウザ実行エラー0。ライト／ダーク・125%相当・タグ選択の原本画像をレビュー文書へ収録した。任意図面の重なり、大量データ、実機高倍率・タッチ、低性能GPUでのグラス性能は未検証。文書の整形・差分・画像参照・相対リンクを確認した。アプリ・Projectモデル・依存は変更していない。ユーザー回答により、左右固定を標準として浮動へ切替可能、数値入力はEnter／フォーカス移動で確定、フルHD以上・マウス中心を方針として確認した。数値即時確定はタグdraft・不正な別フィールドを保持し、既存の revision に伴うフォーム再作成、Undoの単位、Esc・IME・対象切替との統合が必要。これらの方針確認は試作全体の採用や本体実装の完了を示さない。

<a id="history-061"></a>

## 下部タグ参照パネルの高さ調整（2026-10-19・同日後続）

固定パネルの幅調整に続き、下部の「Project のタグ参照」を展開中、上端の境界で高さを調整できるようにした。1100px以上で中央の作業領域が500px以上あるときだけ提供する。標準240px、保存範囲160〜400px。表示時は作業領域の40%以内、かつキャンバス・状態表示に340px以上を残すよう上限を制限する。狭い配置では高さ指定と境界操作を解除し、既存の自然な配置へ戻す。保存した希望の高さは上書きせず、広げれば復元する。参照なし・折りたたみ・非表示・プレビューでは高さ指定や境界操作を出さない。

境界のドラッグ、上下キー8px／Shift併用32px、Home / End、Enter・ダブルクリックでの標準復元、Esc・pointer cancel・操作中の狭い配置への移行による取消に対応した。画面縮小直後はレイアウトの破棄と pointer up の順序が前後し得るため、ドラッグ確定時にも実際の画面幅と作業高を照合する。左右の境界にも同じ確定前チェックを適用した。横方向で使っている separator を水平境界にも拡張し、名前・操作先・現在値・上下限を提供する。「表示」と常設メニューにも「タグ参照パネルの高さを標準に戻す」を追加した。

確定した高さを Banto UI 設定 `scada.designer.reference-height` へ保存し、不正値は標準へ戻す。保存失敗でもセッション内の調整は継続できる。パネル内のスクロールで長い参照一覧を扱い、検索・開閉・未適用入力・選択・履歴はリサイズで変えない。Project の読み替えでは検索と開閉をリセットし、保存した高さだけを引き継ぐ。手動倍率では連続変更と取消・折りたたみでも設計座標の表示中心を保持する。全体表示では残りの領域へ合わせる。Project schema は0.4.0のままで、Hub catalog・実測値・設備操作・浮動／ドッキングは追加していない。

実画面: [ライト](../assets/frontend-ux/panel-height-light.png) / [ダーク](../assets/frontend-ux/panel-height-dark.png)。本リポジトリの明るい工程図へ表示タグを割り当てた撮影用データで、値は未接続のまま。検証: `pnpm check`（エラー・警告なし）、単体129件、E2E 全146件、本番ビルドに成功した。新規の単体2件と E2E 8件で保存値の検証、ドラッグ・キーボード・取消・標準復元、未適用入力と検索・履歴の保持、JSONへの非混入、再読込での復元、倍率25%／100%／400%の表示中心、両テーマと狭い配置、保存失敗、長い参照一覧のスクロールと使用箇所への移動を確認した。画面縮小直後のドラッグ取消は修正後に5回繰り返して成功し、全体検証でも成功した。Project 読み替え時の検索・開閉の初期化も既存テストで確認した。両テーマの実画面、変更ファイルの整形・差分・相対リンクを確認した。

<a id="history-062"></a>

## 固定パネルの幅調整と保存（2026-10-19・同日後続）

1100px以上の編集画面で、左パネルとプロパティの境界をドラッグして幅を調整できる。キーボードは左右キーで8px、Shift併用で32px、Home / Endで最小／最大、Enterまたはダブルクリックでそのパネルの標準幅へ戻す。「表示」と常設メニューの「パネルの幅を標準に戻す」で両方を復元する。フォーカス可能な separator に対象名・操作先・現在値・上下限を持たせる。

標準幅は左240px・右288px、保存できる範囲は左200〜400px・右240〜440px。表示幅はウィンドウに応じてさらに制限し、中央の編集領域を確保する。狭くなっても保存値は書き換えず、広げれば希望幅へ戻る。1100px未満では既存のレスポンシブ配置を使い、境界操作を隠す。非表示パネルと表示プレビューにも境界操作を出さない。

確定した幅だけを Banto の `uiSettings`（`scada.designer.panel-widths`）へ保存し、再起動時に復元する。不正な保存値は標準幅へ戻し、読込・保存失敗でもセッション中の編集を継続する。ドラッグ中の Esc・pointer cancel・狭い配置への移行は変更を取り消し、未確定の幅を保存しない。表示切替・テーマ・Project の切替と幅の設定を分ける。

リサイズではフォームを unmount せず、未適用入力・検索・図形選択・Project revision と履歴を変えない。手動倍率では連続した幅変更の間も元の設計座標の中心を保持し、終了時に表示領域のサイズ反映を待って確定する。全体表示では変更後の領域に合わせて倍率を再計算する。Project schema は0.4.0のまま。

これは固定配置の幅保存までの実装。パネル全体の配置保存、浮動／ドッキング、下部パネルの高さ調整、DOM に依存しない draft 管理への移行は後続。Banto の既存 UI 設定 API を使い、共有パッケージや認証の変更は不要だった。

実画面: [ライト](../assets/frontend-ux/panel-widths-light.png) / [ダーク](../assets/frontend-ux/panel-widths-dark.png)。検証: `pnpm check`（エラー・警告なし）、単体127件、E2E 全138件、本番ビルドに成功。新規の単体2件と E2E 9件で保存値の検証、ドラッグ・キーボード・取消、未適用入力と履歴の保持、JSONへの非混入、再読込での復元、手動倍率25%／100%／400%の表示中心、両テーマと狭い配置、保存失敗時の継続、ドラッグ中の狭い配置への移行を確認した。両テーマの実画面、変更ファイルの整形・差分・相対リンクも確認した。

<a id="history-063"></a>

## 画面背景色の保存と描画（2026-10-19・同日後続）

Project と最小 Runtime を `0.4.0` に更新し、各画面へ必須の `background`（`#RRGGBB`）を追加した。Rust / TypeScript が同じ JSON Schema で検証し、任意 CSS・透過色・欠落を拒否する。共有 Symbol 定義には背景属性を追加せず、配置先の画面が透ける。旧 `0.3.0` の自動移行は追加しない。既存の `0.1.0` 読込経路だけは、従来の背景 `#0b1220` を補って現行形式へ移す。

画面設定の「画面の背景色」で入力し、適用時に既存の更新コマンドで保存する。未適用入力の保護、内容比較による保存状態、Undo / Redo、画面複製、JSON 往復と表示プレビューに対応した。新規画面は白背景、既存のサンプルは従来の暗色を明示する。背景やアプリテーマを変えても既存図形の色・形・参照先は変えない。新規に追加する図形・文字・Symbol の初期色は配置先の背景に合わせ、既存配置へ遡って色を適用しない。

Renderer の固定 CSS 背景を画面背景の SVG 矩形へ変更し、Symbol 内の入れ子 SVG へ暗色が付く問題も解消した。グリッド・選択枠・操作ハンドルの色は Project の背景から決め、アプリのテーマで変えない。共有定義の編集用キャンバスは従来の暗色を使い、その色を配置へ持ち込まない。

明るい工程図の例は [process-light.project.json](../../examples/process-light.project.json)。本リポジトリの工程図サンプルから作り、同じ配置と ID を保って背景・図形色を明示的に設定した。外部リポジトリの画面・アセットは取り込んでいない。

実画面: [ライト](../assets/frontend-ux/screen-background-light.png) / [ダーク](../assets/frontend-ux/screen-background-dark.png)。検証: `pnpm check`（警告なし）、単体125件、本番ビルド、Rust の単体／SDK接続14件、Clippy（warnings拒否）と fmt に成功した。CLI で全5サンプルを検証済み。E2E 全体では126件が成功し、旧形式の背景補完と保存フィールドの期待値2件を更新後、開始時クリックのタイムアウト1件を含む3件を再実行して成功した（全129ケースの成功を確認）。新規4件では未適用入力の取消／適用／破棄、Undo / Redo、JSON往復、プレビュー、テーマ非依存、Symbol の透過、新規画面・新規配置の初期色、背景と形式の不正入力拒否、明るいサンプルと複製を確認した。共通契約に色・必須項目・旧Runtime拒否のケースを追加し、既存図形を再配色しないことも検証した。両テーマの実画面、変更ファイルの整形・差分・相対リンクを確認した。

<a id="history-064"></a>

## 共有定義の使用先一覧と配置への移動（2026-10-19・同日後続）

Symbol ライブラリの選択対象向けボタンと各行の操作メニューに「使用先を確認」を追加した。左パネル内に定義名・全配置数／画面数・画面名／配置順／座標を表示し、画面名・画面 ID・配置 ID・配置順で検索できる。検索欄は1行とし、未使用と検索結果なしを区別する。開閉と検索ではキャンバス・未適用入力・Project revision を変更しない。閉じると確認対象の定義行へ戻す。

一覧は現在の Project の直接参照から毎回算出し、保存された画面順・各画面内の重なり順で表示する。定義 ID の完全一致で参照を集め、同名の独立コピーを混ぜない。索引・検索・開閉状態を Project や Undo 履歴へ追加しない。図形削除・Undo / Redo・参照先変更に追従し、タブ切替では検索を保つ。同じ ID / revision の再読込でも一覧を閉じ、定義が消えた場合も閉じる。プレビューには出さない。

配置を選ぶと既存の適用／破棄／キャンセルを通し、対象画面を開いてその Symbol 配置を選ぶ。定義編集中からも通常画面へ戻れる。入力適用後に参照先が変わっていたら旧対象への移動を中止し、その旨を表示する。Project 読込世代・配置 ID・定義 ID を再検証し、表示待ちの間に対象が変わった場合も後からフォーカスを奪わない。

移動先の倍率とプロパティの表示状態を保ち、キャンバスへフォーカスする。定義編集からの復帰時は領域サイズの反映を待ち、現在の描画範囲から必要な分だけスクロールする。選択ハンドル用の余白を取り、対象が表示領域より大きい場合は左上側から表示する。移動自体は履歴に追加しない。フローティング・ドッキングやタグ catalog 接続は別工程。

実画面: [ライト](../assets/frontend-ux/symbol-usages-light.png) / [ダーク](../assets/frontend-ux/symbol-usages-dark.png)。検証: `pnpm check`（警告なし）、単体114件、E2E 全125件、本番ビルドに成功。新規の単体3件で画面順／重なり順・ID一致・非破壊の集計・独立コピーと削除を確認した。新規E2E5件では未適用入力を残した確認／検索、閉じた後のフォーカス、定義編集からの取消／適用、400%での配置表示、画面をまたぐ移動、削除と Undo、タブ切替時の検索保持、入力適用で参照先が変わった場合の中止、未使用表示、同じ Project の再読込、プレビューを確認した。両テーマの実画面、変更ファイルの整形・差分・相対リンクも確認した。

<a id="history-065"></a>

## プロジェクト共有定義行の右クリック操作（2026-10-19・同日後続）

Symbol ライブラリの選択欄を共有定義の行一覧へ変更し、定義名・配置数・選択中状態を表示した。通常クリックはライブラリ内の操作対象を選び、キャンバスや未適用入力を変更しない。各行の右クリック・操作ボタン・Shift+F10 / Context Menu キーから、全参照配置へ反映する定義編集・定義複製・現在の画面への配置・未使用定義の削除へ進める。右クリックだけではライブラリの選択対象も変えない。従来の選択対象向けボタンも同じコマンドへ接続する。

使用中の定義の削除、100定義での複製、定義編集中の Symbol 入れ子配置を無効化する。配置は表示中のキャンバスの中心を使い、複製は新しい定義を開く。既存配置の参照先は変えない。削除には対象名付きの確認を残し、別の未使用定義を削除してもキャンバスの図形選択を維持する。削除後のフォーカスは有効な選択行、定義がなくなれば作成ボタンへ戻す。

編集・配置・複製・削除は既存の入力保護を使い、確認後も Project の読込世代と定義の存在を照合する。配置先の画面が変わったり定義編集へ移った場合は保留中の配置を実行しない。Project / revision・編集対象・図形選択・ライブラリ選択・左パネル・モード・確認状態の変化で古いメニューを閉じる。プレビューにはライブラリを出さない。配置数は Project から算出し、使用先への移動 UI は後続。可動パネルやフォルダー／空白のメニューも未実装。

実画面: [ライト](../assets/frontend-ux/symbol-context-light.png) / [ダーク](../assets/frontend-ux/symbol-context-dark.png)。検証: `pnpm check`（警告なし）、単体111件、E2E 全120件、本番ビルドに成功。新規6件では開閉だけで無変更、入力確認の取消／適用／破棄、別の定義への操作、削除確認と選択／フォーカスの保持、参照先を変えない複製と JSON、パン・倍率変更後の表示中心への配置と Undo / Redo、使用中定義・入れ子・100定義の制約、同じ ID / revision の再読込、キーボード・操作ボタン、1280×720 の両テーマ、プレビューを確認した。実画面・整形・差分・相対リンクも確認した。

<a id="history-066"></a>

## プロジェクト画面行の右クリック操作（2026-10-19・同日後続）

プロジェクトの画面行に、開く・名前変更・複製・上下移動・削除のメニューを追加した。右クリックや Shift+F10 / Context Menu キー、行の操作ボタンから開ける。開くだけでは画面・図形選択・未適用入力・Project revision を変更しない。名前変更は対象画面を開いて既存の画面名入力へフォーカスし、適用ボタンで確定する。

各操作は対象の画面 ID を捕捉し、既存の適用／破棄／キャンセルと編集コマンドを使う。別画面の上下移動や削除では編集中の画面と図形選択を維持する。複製時は従来どおり新しい画面を開き、編集中の画面を削除したときだけ先頭へ戻る。削除は対象名付きの確認を継続し、最後の画面の削除、上端／下端の移動、100画面での複製を無効化する。

Project 読込世代・revision・編集対象・選択・左パネルの表示・モード・確認中状態の変化でメニューを閉じ、入力確認後にも読込世代と対象の存在を照合する。同じ ID / revision の再読込も旧メニューの対象として扱わない。プレビューでは画面切替だけを残し、編集メニューを表示しない。共有定義のプロジェクト行と可動パネルのメニューは後続。

実画面: [ライト](../assets/frontend-ux/screen-context-light.png) / [ダーク](../assets/frontend-ux/screen-context-dark.png)。検証: `pnpm check`（警告なし）、単体111件、本番ビルドに成功。E2E 全体では113件が成功し、上限確認用 fixture の UUID v7 形式を修正後、対象5件を再実行してすべて成功した（全114ケースの成功を確認）。右クリックで無変更、取消／適用／破棄、非アクティブ画面への操作、図形選択の保持、確認取消、Undo、名前欄へのフォーカス、キーボード、最後の画面・上下端・100画面の制約、同じ ID / revision の再読込、入力欄の標準右クリック、プレビューを検証した。両テーマの実画面、整形・差分・相対リンクも確認した。

<a id="history-067"></a>

## キャンバス・レイヤーの右クリック操作（2026-10-19・同日後続）

部品パレットに続き、キャンバスの図形・空白、レイヤーの配置行へコンテキストメニューを追加した。図形と配置行は同じ選択・共通ツールバーの複製／削除／重なり順／整列を使い、プロパティの再表示も提供する。単一選択の重なり順と複数選択の整列を区別する。Symbol には共有定義の編集と「定義を複製してこの配置に適用」を既存コマンドへ接続した。

選択済みの図形／配置行を右クリックしても複数選択を維持する。未選択なら、その図形へ移る前に既存の適用／破棄／キャンセルで入力を解決し、キャンセル時は選択と入力を変えない。解決を待つ間に Project のローカル世代や編集対象が変わればメニューを開かない。メニューを開くだけでは Project revision や履歴を作らず、右ボタンから移動・パンを開始しない。レイヤー行は ID をキーにして、順序変更後も行の identity を保つ。

空白を右クリックしても選択を解除しない。描画面内では基本図形・Text・線・配管をその位置へ挿入し、座標は viewport から設計座標へ変換する。スナップを有効にしたときはグリッドへ合わせ、Alt で一時解除する。描画面外の余白には挿入項目を出さない。キーボードと上部「キャンバスの操作」ボタンからの挿入は表示領域の中央を使う。配置先と座標は入力確認の前に捕捉し、未適用入力の解決後も別の位置へ変更しない。挿入1回は既存のコマンド1回として Undo / Redo できる。

Shift+F10 / Context Menu キー、レイヤーの操作ボタン、上部の名前付き操作ボタンを用意した。キャンバスのキーボード起点で選択があれば選択図形の操作、なければ空白の操作を開く。Esc で有効な起点へフォーカスを戻し、プロパティの再表示や定義編集は実行先へ移る。プレビューでは編集メニューを出さず、ブラウザ標準の右クリックを維持する。

既存 `ContextActions` に固定アンカーから開く入口を追加し、Banto Menu の Popup・キーボード・light dismiss を共用する。Banto の非同期 toggle が完了してから次の対象を開き、縦の画面端は app 側で収める。Project 読込世代・revision・編集対象・選択・左パネル表示・プロパティ表示・グリッド条件・入力確認状態等の変更で閉じ、実行時にも世代を照合する。連続した開く要求にも番号を付け、描画待ちが重なっても最後の要求だけを使う。任意の式・設備操作・保存レイヤーのロック等は追加していない。

実画面: [キャンバス・ライト](../assets/frontend-ux/selection-context-light.png) / [レイヤー・ダーク](../assets/frontend-ux/layer-context-dark.png)。プロジェクトの画面／共有定義行、可動パネルの右クリックは引き続き後続。認証・Project schema・Runtime の接続は変更していない。

検証: 単体111件と E2E 全体108件に成功。連続要求の世代管理を補強後、新規1件を含む関連12件を再実行して成功した。最終コードの `pnpm check`（警告なし）と本番ビルド、変更ファイルの整形・差分・相対リンクも確認した。検証範囲は複数選択、未適用入力の取消／適用、25 / 100 / 400% の座標変換・スナップ・Alt、キーボード／操作ボタン、フォーカス復帰、対象切替・連続要求、Symbol 固有操作、両テーマの画面端、プレビューの標準右クリック。

<a id="history-068"></a>

## ツールバー統合と薄いヘッダー（2026-10-19・同日後続）

ユーザー指定に従い、グリッド表示／スナップ／間隔、選択・パン、倍率／拡大縮小／全体表示、編集／表示プレビュー切替、保存状態を上部の共通ツールバーへ集約した。グリッド・選択／パン・全体表示は名称を持つアイコン、間隔と倍率はコンパクトな select とした。ツールバーはパネルとは独立し、プレビューでもモード切替と保存状態を表示する。プレビュー時のキャンバスは従来どおり全体表示で、編集用操作群を出さない。

アプリヘッダーは40pxの Project 名・常設メニュー・テーマアイコンに絞り、サブタイトルを削除した。テーマのアイコンは light / dark / system に応じた太陽・月・モニターで、Banto Menu から3モードを選ぶ。設定保存・OS 追従・保存失敗時のセッション内継続は既存の Banto API を使う。ネイティブ select を置いていた画面・検証・撮影スクリプトもアイコンメニューへ合わせた。

保存状態を左ペインからツールバーへ移し、パネルをすべて隠しても未書き出しの変更・未適用入力の件数を確認できる。最終書き出し要求の時刻は tooltip と accessible text に残す。「書き出し要求」はファイルへの永続保存を検証した意味へ変更しない。モード切替は既存の draft guard を通す。

`CanvasControls` は操作 UI、`CanvasWorkspace` は画面／共有定義ごとの倍率・パン・表示中心と座標変換を担当する。ツールバーから公開した操作へ委譲し、描画側の状態を通知して表示する。Project や履歴へ表示状態を追加しない。デスクトップでは中央を縦の flex 配置にし、ツール類を外した高さもキャンバスへ戻した。小画面ではツールのグループ単位で折り返し、横にはみ出さないようにする。編集ボタン群の左右／Home／End と、select 等の標準キー操作は分けて維持する。

実画面: [ライト](../assets/frontend-ux/compact-shell-light.png) / [ダーク](../assets/frontend-ux/compact-shell-dark.png)。共有基盤や Project schema、認証方針は変更していない。

検証: `pnpm check`（警告なし）、単体111件、E2E97件、本番ビルドに成功。ヘッダーの高さ・サブタイトル削除・各操作のツールバー内配置・グリッド／パン／倍率・モードと入力保護・パネル非表示中の保存状態・テーマのアイコンとキーボード・両テーマと390pxから1440pxの幅を確認した。変更ファイルの整形・差分・相対リンクも確認した。

<a id="history-069"></a>

## 部品パレットの右クリック操作（2026-10-19・同日後続）

右クリックの最初の対象として、左の部品カードと分類見出しへ操作メニューを追加した。部品カードのクリック／Enter・ドラッグ配置は維持する。右クリック、Shift+F10 / Context Menu キー、ホバー／フォーカスで現れる小さな操作ボタンから開く。タッチ端末では操作ボタンを常時表示する。メニューには対象名を表示し、組込シンボルと Project の共有定義を区別する。

基本図形・Text・組込シンボルは「現在の画面へ配置」「部品情報」を提供する。共有定義には、すべての参照配置へ影響することを明記した定義編集と、既存配置の参照先を変えない定義複製も追加した。複製は既存の上限と編集後の定義表示を使う。組込テンプレートの編集／削除や、部品カードに対する配置単位の独立コピーは出さない。定義内の Symbol 入れ子禁止も維持する。

メニューを開く／閉じる、部品情報を見るだけでは選択・Project revision・Undo・未適用入力を変更しない。配置は右クリックした左ペイン上の座標を使わず、既存コマンドを通じてキャンバスの表示中心へ追加する。配置・定義編集／複製は従来の適用／破棄／キャンセルへ戻し、履歴・JSON 保存を共用する。分類メニューでは単独または全分類を展開／折りたたみ、検索中は開閉を無効にして検索前の状態を維持する。

Banto v6.7.0 の Menu / MenuGroup / MenuItem / Modal を再利用する。アプリの薄い `ContextActions` adapter は起点ボタン・右クリック／キーの入口・フォーカス復帰・対象変更時の閉鎖を担当し、popup 配置・端の補正・上下移動・Home / End・Esc・外側クリックは Banto へ任せる。公開された trigger snippet のハンドラーを通常の操作ボタンから呼び、共有パッケージを変更／複製していない。部品情報の Modal へ移る場合は可視の起点へ先にフォーカスし、閉じた後も戻れるようにする。

Project 読込のローカル世代、revision、編集対象、選択、左タブ／表示状態、検索・表示形式の変更でメニューを閉じる。実行時にも開いた世代と現在の世代を照合し、古い対象に操作しない。同じ ID / revision の再読込も対象変更として扱う。検索入力等のブラウザ標準右クリックは抑止しない。表示プレビューでは部品パレット自体を出さない。

実画面: [組込部品・ライト](../assets/frontend-ux/palette-context-light.png) / [共有定義・ダーク](../assets/frontend-ux/palette-context-dark.png)。キャンバス・レイヤー行・プロジェクト行・可動パネルの右クリックは後続。この段階で全領域のコンテキストメニューが完成したとは扱わない。

検証: `pnpm check`（警告なし）、単体111件、E2E93件、本番ビルドに成功。メニューを開くだけで無変更、未適用入力とフォーカスの保持、25 / 100 / 400% の中央配置と Undo / Redo、分類の開閉／検索、共有定義の編集／複製、同じ ID / revision の再読込時の閉鎖、入力欄の標準右クリック、両テーマと小画面を確認した。変更ファイルの整形・差分・相対リンクも確認した。

<a id="history-070"></a>

## 共通編集操作のツールバー集約（2026-10-19・同日後続）

ユーザーの確認を受け、共通操作をプロパティから独立した `EditToolbar` へ移した。メニューバー直下の横幅全体に配置し、左右や下部の補助パネルを隠しても使える。履歴、選択／複製／削除、重なり順、整列の4グループにまとめ、アイコン・名称ツールチップ・accessible name と選択数を表示する。狭い画面ではグループ単位で折り返す。

単一選択では複製・削除・重なり順、複数選択では複製・削除・整列を有効にする。重なり順の複数選択への拡張や新しい編集コマンドは追加していない。編集メニューもツールバーと同じ操作定義・可否判定を参照し、履歴・未適用入力保護・共有定義編集の既存経路を使う。

プロパティは位置・サイズ・色・文字・Binding・Symbol 参照等の入力と適用を担当する。複数選択の数値移動フォーム、Symbol 固有の定義編集／独立コピーも残す。共通の複製・削除・整列・重なり順ボタンは重複配置しない。表示プレビューでは編集ツールバーを表示しない。

ツールバーは Tab の入口を1つにし、左右キー・Home / End で使用可能なボタン間を移動、Enter / Space で実行する。入力欄やメニューバーのキー操作へ干渉しない。実画面: [ライト](../assets/frontend-ux/edit-toolbar-light.png) / [ダーク](../assets/frontend-ux/edit-toolbar-dark.png)。

検証: `pnpm check`（警告なし）、単体111件、E2E83件、本番ビルドに成功。選択数による可否、補助パネル非表示中の操作、入力の取消／破棄、メニューとの共用、Undo、キーボード、両テーマと小画面を確認した。変更ファイルの整形・相対リンク・差分も確認した。

<a id="history-071"></a>

## 補助パネルの個別・一括表示切替（2026-10-19・同日後続）

固定配置の左パネル・プロパティ・タグ参照一覧を「表示」メニューと常設「メニュー」から個別に隠す／再表示できるようにした。左パネルには閉じるボタン、展開したタグ参照一覧には非表示ボタンを追加した。左パネルを隠した幅は中央へ戻し、プロパティだけ表示する組合せや左右とも非表示の配置にも対応する。下部は既存の Project 内タグ参照一覧で、正式なタグ管理・検証パネルや Hub catalog ではない。

「補助パネルをすべて隠す」は直前の3領域の表示状態を一時保存し、「補助パネルを元の表示に戻す」でその組合せへ戻す。初めから隠れていた領域を勝手に開かない。個別の表示切替（検証エラー等による自動再表示を含む）は一括非表示を終了し、その時点の表示状態を使う。個別操作ですべて隠した場合は「補助パネルをすべて表示」からも復帰できる。

DOM を維持するため、タブ・部品の検索／表示形式／分類の開閉・タグ参照の検索／展開・選択・未適用入力を保持する。パネル切替は draft 確認・Project revision・Undo を作らない。手動倍率の表示中心は既存の設計座標保持を共用し、全体表示は新しい幅へフィットする。非表示時は常設メニューへ、個別再表示時は対象パネルへフォーカスする。不正な画面設定は左パネルとプロジェクトタブを再表示して入力へ戻す。共有定義の編集も設定を確認できるよう左パネルを再表示する。

表示プレビューでは画面選択用の左パネルを表示し、編集用の表示切替は無効にする。編集へ戻ると編集 session の状態へ戻す。再起動時は3領域とも表示から始める。フローティング・再ドッキング・配置の永続保存・ドラフトの DOM からの独立は未実装。

実画面: [ライト](../assets/frontend-ux/panels-hidden-light.png) / [ダーク](../assets/frontend-ux/panels-hidden-dark.png)。撮影スクリプトに一括非表示・復帰を追加した。

検証: `pnpm check`（警告なし）、単体111件、E2E78件、本番ビルドに成功。個別操作ですべて隠した後の一括表示も関連 E2E の再実行で確認した。変更ファイルの整形・差分・相対リンクを確認した。

<a id="history-072"></a>

## プロパティの分離・表示切替（2026-10-19・同日後続）

段階 A のプロパティ領域を `InspectorPanel` へ分離し、固定配置で表示・非表示を切り替えられるようにした。見出しの閉じるボタンと「表示 → プロパティを隠す／表示」、常設「メニュー」の表示グループから操作する。隠した幅は中央へ戻し、再表示時は既存の単一選択・複数選択・Symbol／折れ線／Text Binding の入力と操作を使う。見出しと余白をコンパクトにし、Banto のテーマを共用する。

非表示は `hidden` で扱い、フォームと draft guard の登録を保持する。Project、選択、未適用入力、Undo、revision を変更しない。閉じた場合は常設メニューへフォーカスを戻す。隠れたフォームがネイティブ／モデル検証に失敗した場合は、プロパティを開いて修正できるようにする。タグの使用箇所から編集を開く場合も再表示して割付欄へフォーカスする。プレビューでは編集用パネルを表示しない。

手動倍率で開閉する前に表示中心を設計座標として捕捉し、レイアウト確定後に同じ位置へ戻す。用紙が表示領域より小さくても中心を保てるよう、対象ごとの一時的な仮想余白を用意する。倍率変更もこの余白を考慮し、全体表示では新しい領域へフィットする。図形の設計座標は変更しない。

表示状態は現在の編集 session に保持し、次回起動時は表示から始める。配置の明示保存・フローティング・再ドッキング・フォームの unmount / remount を越える draft store は B 段階に残る。今回の分離はこれらの完了を意味しない。

実画面: [表示](../assets/frontend-ux/inspector-visible-light.png) / [非表示で広げたキャンバス](../assets/frontend-ux/inspector-hidden-light.png)。検証は入力・選択・履歴の保持、常設メニューからの復元、不正入力とタグ参照からの再表示、25 / 100 / 400% の中心維持、両テーマと 1280×720 / 1440×900 を対象にする。

検証: `pnpm check`（警告なし）、単体111件、E2E70件、本番ビルド、変更ファイルの整形・差分チェックに成功。

<a id="history-073"></a>

## 部品パレットの密度・表示形式・ドラッグ配置（2026-10-19・同日後続）

ユーザーの Draw.io 参考画像に合わせ、部品をコンパクトなアイコンのグリッドに変更した。「アイコン一覧／名称一覧」を検索欄横の小さな切替で選べる。名称一覧は小さなアイコンと名前を1行に並べる。検索領域は1行の入力欄と切替のみとし、検索見出し・全体件数・操作説明の常設行を取り除いた。名称はタイトルと accessible name に残し、分類見出しの件数と横断検索・検索解除時の開閉復元は共通に使う。

表示形式は Banto の `uiSettings`（`scada.designer.palette-view`、`icons` / `names`）へ保存する。未設定・未知値はアイコン一覧、保存失敗時は現在のセッションで継続して通知する。切替で検索・開閉・未適用入力・選択・Project revision を変更しない。Project schema は `0.3.0` のまま。

どちらの表示形式からも、基本図形・組込 Symbol・Project の共有定義を工程図へドラッグして配置できる。クリック／Enter は従来どおり現在の表示領域中央へ配置する。ドロップは SVG の変換行列で設計座標へ戻し、部品の中心を指定する。スナップ有効時は中心をグリッドへ合わせ、Alt で一時解除する。画面の外側へのドロップは受け付けず、中心の丸めも画面寸法内に収める。配置予定の中心はマーカーで示す。ドロップ1回は既存の追加コマンド1回に対応し、Undo / Redo・共有定義の identity・JSON 保存を共用する。

ドラッグの部品情報は編集 session に保持し、DataTransfer は不透明な token のみを渡す。対象の画面／共有定義、Project 読込世代、編集 mode を検証し、対象変更・ドラッグ取消・プレビュー・外部からの未知データでは追加しない。未適用入力がある場合は、配置先と設計座標を捕捉したうえで既存の適用／破棄／キャンセルへ戻す。共有定義内で入れ子 Symbol を配置しない制約も維持する。

実画面: [アイコン一覧・ライト](../assets/frontend-ux/palette-icons-light.png) / [名称一覧・ダーク](../assets/frontend-ux/palette-names-dark.png)。撮影スクリプトは両表示形式を再現する。新規 E2E は表示形式の保存・検索・入力保持、25 / 100 / 400% とパン後の native drag、組込／共有 Symbol の JSON 往復、スナップと Alt、取消・古い対象・プレビュー、未適用入力の確認を扱う。

検証: `pnpm check`（警告なし）、単体109件、E2E63件、本番ビルド、変更ファイルの整形・差分チェックに成功。

<a id="history-074"></a>

## 左3タブと部品分類の実装（2026-10-19）

段階 A の続きとして、左ペインを「プロジェクト／レイヤー／部品」に分離した。プロジェクトは画面・共有 Symbol の管理、レイヤーは現在の画面／定義の配置一覧、部品は検索と配置を担当する。レイヤーは既存の重なり順と選択の一覧で、永続レイヤー・グループ・ロックを追加したものではない。JSON 読込・保存と書出し状態はタブ外に残す。

各パネルの DOM とフォーム登録を維持し、`hidden` によって表示を切り替える。タブ切替では draft guard の確認を出さず、未適用入力・選択・倍率・部品検索・分類の開閉を保持し、Project revision や Undo を変更しない。各パネルは独立してスクロールする。左右／Home／End はタブのフォーカス移動、Enter／Space は選択確定。プレビューではプロジェクトのみ表示し、編集用タブは無効にする。共有定義を開くとプロジェクト側の設定を表示する。

隠れた画面設定の適用も既存コマンドへ戻す。ネイティブ検証に失敗した場合は該当パネルを表示してから不正な入力へフォーカスし、モデル検証の失敗も画面設定を再表示する。タブ切替だけで入力を破棄・自動適用しない。これは固定配置の切替であり、フォームを unmount / remount するドッキング用の draft store が完成した意味ではない。

部品は「基本図形／シンボル／オブジェクト（監視部品）」に分類し、Text は第3分類へ一度だけ掲載する。分類は複数展開でき、閉じた分類も横断検索する。検索中は一致分類を一時展開し、見出しの開閉は固定してその理由を提示する。検索解除で検索前の開閉状態へ戻す。共有定義内での入れ子 Symbol 禁止は維持し、未実装の監視部品は追加していない。

検証: `pnpm check`（警告なし）、単体109件、本番ビルドに成功。E2E は新規6件と既存49件を確認し、旧来の図形一覧への直接アクセス2か所をタブ操作へ更新後、関連2ファイルの10件を再実行して成功した。新規検証はキーボード操作、隠れた入力の保持・適用・不正時の復帰、閉じた分類の検索・復元、両テーマと 1280×720 / 1440×900 を扱う。

実画面: [部品・ライト](../assets/frontend-ux/sidebar-parts-light.png) / [レイヤー・ダーク](../assets/frontend-ux/sidebar-layers-dark.png)。撮影スクリプトも新しいタブ操作とテーマ指定に対応した。可動パネル・保存配置、画面一覧の新しい中央 UI、Project 背景の変更、プロパティ領域の独立化と外枠全体の整理は引き続き後続とする。

<a id="history-075"></a>

## Designer メニューバーの実装（2026-10-18・統合設計採用後）

段階 A の最初の実装として、ファイル／編集／表示／挿入／ツール／ヘルプの6分類を追加した。既存の JSON 読込・書出し、サンプル、Undo / Redo、選択・複製・削除、基本図形・組込 Symbol、テーマ、グリッド／スナップへ接続する。未実装の操作・接続・パネル配置は項目に追加していない。プレビューでは編集・挿入を無効にし、操作は既存コマンドと draft guard を通す。

常設「メニュー」の表示グループからメニューバーを隠す／復元できる。非表示ではその行を取り除き、作業領域へ高さを戻す。フォームを unmount せず、選択・未適用入力・Project revision を変更しない。表示設定は Banto の `uiSettings`（`scada.designer.menubar`）に保存し、失敗時はセッション内で継続して通知する。レイアウト全体の保存やドッキングは未実装。

Banto v6.7.0 の Menu / MenuItem が popup 配置・上下移動・Home / End・Esc・外側クリックを担当し、Designer 側は左右キーの分類移動と roving tabindex を追加した。固定版 Menu では初期フォーカスの処理が visibility 反映より先に走るため、popup の初回描画後にフォーカスを補う薄い adapter を置いた。共有パッケージは変更・複製していない。将来の Banto 更新時にこの補正の必要性を再確認する。

受入検証はメニューのキーボード移動、非表示・復元・再読込、未適用入力を伴う Undo と取消、プレビューでの編集禁止、両テーマと 1280×720 / 1440×900。左3タブ・分類アコーディオン・外枠全体の整理は段階 A の残りとして継続する。

実画面: [ライト](../assets/frontend-ux/menubar-light.png) / [ダーク](../assets/frontend-ux/menubar-dark.png)。工程図サンプルと既存のプロパティを使った撮影であり、設計コンセプトの完成形ではない。

検証: `pnpm check`（警告なし）、`pnpm test`（109件）、`pnpm exec playwright test --workers=2`（49件）、`pnpm build`、変更ファイルの Prettier / 差分チェックに成功。

<a id="history-076"></a>

## 開発画面・監視部品・外部連携の統合（2026-10-18・同日後続）

サイドチャットで検討した内容を [SCADA 開発アプリの統合設計](../design/scada-integrated-design.md) に整理し、2026-10-18 のユーザー確認により今後の設計・実装の基準設計書として採用した。既存の UI 改訂、上流の Equipment / Action / Alarm / History / Project 契約、現行の `0.3.0` と照合し、実装済み・要望／提案・後続機能を区別する。

追加内容は、ライト／ダーク／OS 連動を前提とする開発画面5種類の生成コンセプト、部品パレットの監視ウィジェット分類、アラーム／イベント一覧・トレンド・カメラ、外部 API／プログラム呼出の設定、設備テンプレート・一括編集・検証・模擬試験・復旧・配布管理。生成画像は実装やライブ接続の証拠とは扱わない。

実装段階は既存を維持する。固定 shell A、可動パネル B、fixture によるタグ選択 C、共有 SDK／Host の実接続 D を分離する。Equipment / Faceplate・基本 Action・package は Core v1 の構想、S9b（scada-server core + host 1）は Core v1 の server 基盤とし、その上に Alarm / Historical Trend / 常時 Event・Action を v1.1 で追加する。追加 host は上流 S12b の段階に従い、HTTP / Program は後続 Extension。イベント一覧の保存契約とカメラの提供版は未決とする。

カメラは保存済み上流文書にある `banto-rtsp` を再利用候補にするが、SCADA 組込み・配布・実機検証の完了を意味しない。履歴は ChronoGazer と共有する SCADA server 側、HH/H/L/LL のしきい値警報も上流 §11.2 の新しい決定に従い SCADA 側で判定する。Hub の責務や SDK の状態機械を複製しない。

ユーザー確認による RTSP 映像表示の先行実績を記録する。案件名・非公開リポジトリの識別情報・非公開資料は収録せず、公開共通層と SCADA の接続条件を根拠に具体化する。先行実績をこのリポジトリの機能実装済みという意味に読み替えない。

今回の更新は設計文書と画像のみ。認証延期、MES 後続、リリース前の互換性方針、industrial への戻し方を維持する。追加提案をすべて直近の必須実装へ変更したものではない。

<a id="history-077"></a>

## Designer UI の改訂提案（2026-10-18・同日後続）

ユーザーのサイドチャット案を Astra とレビューし、[Designer UI 改訂提案](../design/editor/designer-ui-revision.md) を追加した。明るいデスクトップ型の専用 shell、左3タブ、部品アコーディオン、同一画面内の浮動／再ドッキングと配置保存、専用タグ選択ツリー、6分類のメニューバーを採用候補として具体化する。既存の [UX 設計](../design/editor/frontend-ux-design.md) も整合させた。

追加要望として、プロパティも可動・表示切替の対象とし、非表示時は中央へ幅を戻す。補助パネルの一括非表示／直前配置への復帰では、選択・倍率・未適用入力を保持する案を記録した。

右クリックメニューも追加提案として整理した。 左パネルの画面・共有定義・レイヤー・部品・分類見出しも個別に設計し、開くだけでは画面切替や配置を行わない。対象別の項目、複数選択と未適用入力の保持、キーボード経路、入力欄の標準メニュー、プレビューでの編集不可を受入条件に含める。

今回の変更は設計文書のみ。Banto 基盤を維持し、外観を標準管理画面に固定しない。可動パネルを独立した段階 B とし、従来の固定配置先行から入力状態の分離を経て進める。別 OS ウィンドウ、白い Project 背景、回転・多色・設備操作は別のモデル／Host工程とする。共有基盤の具体的不足が確定するまでは新規 Issue を増やさず、SDK は既存 industrial #682 を参照する。

<a id="history-078"></a>

## 機能優先とリリース前の形式変更（2026-10-18・初期方針）

ユーザー確認: 大枠の画面配置は UX 設計の方向で進め、細部の調整は後から行う。サイド / 下部パネルのフローティングとドッキングは後続とする。まず固定の操作領域をコンポーネントとして分離し、部品検索・配置とズーム / パン、タグ割付と値・状態表示を優先する。初期方針ではドッキングライブラリや任意配置レイアウトの保存を先行させないとした。同日の改訂提案で、その完成形と独立した実装段階を追加した。

リリース前の Project ファイルは後方互換性を保証しない。必要な破壊的モデル変更を優先し、旧形式の読込・自動変換・migration の実装を必須条件にしない。以下に残る過去の移行対応は実装履歴であり、今後の互換性保証ではない。現行形式のバージョンを識別できること、Rust / TypeScript とサンプル・共通検証が一致すること、無効なデータで編集中の Project を壊さないことは維持する。正式リリースへ向けた互換性ポリシーは、モデルが固まった段階で別途決定する。

直近は UI の責務分離と基本編集操作の改善、その後に Hub の読み取り Binding を進める。細かな装飾や可動パネルを、その前提にはしない。認証は industrial の修正完了後、MES は後続とする既存方針を維持する。

<a id="history-080"></a>

## 最初の実装時点の機能（2026-10-18・履歴）

この節は初期実装の記録。現在の対応範囲・schema・未実装事項は冒頭の「現在の実装状況」を参照する。

- 共通 JSON Schema による Project の検証。UUID v7、未知フィールド拒否、サイズ・図形・色の検証。
- ID の Project 内一意性、画面内 `order` 一意性の確認。
- Rust CLI でサンプルを検証し、ライブラリで JSON の読込・シリアライズを往復。
- ブラウザで静的 SVG 表示、画面切替、JSON ダウンロード・ファイル読込。不正な読込は元の Project を保持。
- Rust と TypeScript が同じサンプル・不正データのケースを使用。ブラウザ E2E で保存・再読込も確認。

図形の追加・選択・ドラッグ移動・座標 / サイズ / 色 / 文字列の編集・削除に対応しました。変更は frontend の共通編集コマンドを通し、コピー上で検証した後に反映します。ID を保持し、成功した操作ごとに revision を増やします。ブラウザ E2E で、編集・ドラッグ・保存・再読込後の表示一致を検証します。表示プレビューは編集用の枠や操作を外して同じ描画部品を使います。

Editor / Runtime の正式な起動時 mode や Rust 側の権限境界はまだ実装していません。PLC 書込みや式評価、アクション実行への経路もありません。ダウンロードは現在の Project の JSON 保存です。revision は編集時に増加し、内容を変えずにダウンロードするときは増加させません。contentHash、外部変更の競合判定、正式 package の設計は後続です。初期 JSON 0.1.0 から 0.2.0 への読込移行には対応しました。

<a id="history-081"></a>

## 最小工程図の実装（2026-10-18）

- 線・配管は共通の `polyline`。頂点は object-local の design unit とし、全体の位置、頂点列、線幅、色、終点の矢印を編集できる。選択枠は負の頂点座標、線幅・矢印の外形を含める。回転は未対応。頂点の直接ドラッグには後続の「グリッド / スナップ・頂点編集」で対応した。
- ポンプ・バルブは Project の `symbols` 内の共有定義を指す `symbol` インスタンスとして配置する。ポンプ等を専用 ObjectType に増やさず、定義の viewport と基本図形を使って描画する。定義は UUID v7 を持ち、インスタンスは別の UUID v7 を持つ。インスタンスの表示サイズと色を変更しても定義や他の配置は変えない。
- 最初の Symbol ライブラリはこのリポジトリで独自に作成。Project に定義ごと保存するので、別のファイルへ保存・読込しても表示に外部ファイルを要求しない。同じ SymbolId は同じ定義を参照し、既存の定義をライブラリの内容で勝手に上書きしない。
- JSON schema / アプリバージョンを 0.2.0 に更新。旧 0.1.0 は旧 schema で先に検証し、形状・ID・revision を変えずに新形式へ移す。画面と Symbol 内の ID の衝突、定義内の order 重複、参照切れ、退化した線、未対応の入れ子 Symbol を検証する。Rust / TypeScript は共通の不正データケースを実行する。
- 「工程図サンプルを開く」と examples/process.project.json を追加。槽・配管・ポンプ・バルブの静的表示を、ブラウザで編集・保存・再読込して再現する。実データや設備への接続ではない。

Symbol 定義の編集・複製 / 取り込みの競合解決、Equipment / Tag Binding、配管の接続判定、端点の自動追従は後続。認証連携は引き続き industrial の修正完了後とする。

<a id="history-082"></a>

## 編集履歴・配置操作（2026-10-18）

元に戻す / やり直すを最大 50 操作で実装。Project の内容は JSON snapshot で保持し、Svelte の可変状態を履歴と共有しない。新規編集で redo を消し、Project / サンプルの読み込みで全履歴をリセットする。失敗した編集や内容の変わらない操作は履歴・revision を進めない。Undo / Redo の復元時も revision は増やし、保存世代を過去へ巻き戻さない。表示プレビューでの履歴操作は拒否する。

配置インスタンスの複製、最前面 / 最背面 / 1 段の移動に対応した。複製は新しい UUID v7 と位置の offset を持ち、Symbol 定義は共有、配管の頂点列は独立する。これは Symbol 定義そのものを deep clone する機能ではない。重なり順は同一画面の明示的な order を再採番し、ID を保持する。

ブラウザで複製・Undo / Redo・重なり順・JSON 往復を検証する。キーボード操作は編集時のみに限定し、input / textarea / select / contenteditable や IME 入力中には適用しない。グループ化、Symbol 定義の複製、履歴の永続化は未実装。schema 0.2.0 のデータ形式は変更していない。

<a id="history-083"></a>

## 複数選択と整列（2026-10-18）

Shift + クリックによる選択の追加 / 解除、一覧からの単一選択、全選択・選択解除に対応。選択は編集 UI の一時状態であり、Project には保存しない。画面・Project・表示 mode の切替で選択を解除する。選択済み図形をドラッグした場合は他の選択を維持し、画面の拡大率を考慮した同一 delta でまとめて移動する。

複数配置の移動・複製・削除と、選択外枠に対する 6 方向の整列を共通の編集コマンドへ追加した。全てをコピー上で検証してから反映し、1 回の操作で revision と履歴を 1 つ進める。空の選択、重複 ID、参照切れ、非有限の移動量は拒否する。一部の図形だけを変更する状態を作らない。内容が変わらない操作は履歴を進めない。

複製は選択元の明示的な order 順を維持して前面へ追加し、新しい UUID v7 を発行する。Symbol 定義を共有し、頂点配列等の配置データは独立させる。整列は Symbol の表示領域と配管の選択枠（負の local 座標、線幅・矢印を含む）を用い、非選択の図形と Symbol 定義は変更しない。schema 0.2.0 の保存形式は変更していない。

ブラウザで Shift 選択、グループ移動、整列、複製・削除の Undo / Redo と JSON 往復を確認する。永続グループ、範囲選択、均等配置、複数図形の一括サイズ変更は未実装。認証連携は引き続き保留する。

<a id="history-084"></a>

## グリッド / スナップ・頂点編集（2026-10-18）

編集時のグリッド表示とスナップを独立した UI 設定として追加。初期値は無効、間隔は 5 / 10 / 20 / 50 design unit とする。Project の意味論や座標の保存精度を固定するための schema 属性ではなく、保存されない編集補助である。

全体ドラッグは、つかんだ配置の原点を基準として画面のグリッドに吸着する。複数選択では 1 つの delta を全体に適用し、相対位置を保つ。単一選択の polyline に頂点ハンドルを表示し、画面上で snap した値を object-local 座標に変換して既存の points へ保存する。負の local 座標やグリッドからずれた配置原点も扱う。方向キーで頂点を移動でき、snap 時は操作した軸の次のグリッド線へ進める。

ドラッグ途中の状態は Renderer にだけ保持し、pointer up で 1 コマンドとして検証・確定する。Esc / pointer cancel では状態を破棄し、revision と履歴を変えない。Alt を押してドラッグすると snap を一時解除する。完全につぶれた矢印線等もドラッグ途中は描画を維持し、確定時の検証で拒否する。表示プレビューには編集補助を表示しない。

旧来の数値・テキスト編集や整列の値は自動で snap しない。schema 0.2.0 は変更していない。機器との接続・端点の追従・自動配管は未実装。認証連携は引き続き保留する。

<a id="history-085"></a>

## 参考画面から整理した対象（2026-10-18）

ユーザー提供の塗装ラインの参考画面を、作成したい画面の種類・情報量・操作の参考とする。色、固定レイアウト、工程名や機器番号を製品仕様として固定しない。目標は、これらの画面を Project として作る汎用エディタと、その Project を実行するランタイムである。

優先するのは設備監視の画面を作る基盤:

- 工程フロー図: 配管、ダクト、槽、搬送経路、流れの方向、設備の接続を表現する。
- 再利用できる設備シンボル: ポンプ、ファン、バルブ、ダンパー、ヒーター、ロボット等。設備ごとの値・状態を割り付け、定義を複数箇所で使う。
- 動的表示: 数値・単位・桁数、実測値 / 設定値、運転 / 停止 / 異常、色・表示条件、通信断や値の Quality を扱う。
- 画面構成: 複数画面、階層ナビゲーション、状態カード、設備一覧、詳細パネル / Faceplate、機器を選んだときの画面遷移を定義する。
- 編集操作: 部品配置、選択・移動・リサイズ、整列・グループ化、プロパティ編集、タグ割付、保存とプレビューを段階的に用意する。

画像にはプロセス図と一覧・カード・グラフが組み合わされている。工程図は SVG を基本とし、表や入力・グラフ等の widget を組み合わせられる境界を設計する。全ての widget の描画方式を SVG に固定するかどうかは未決とする。

参考画面のトレンド・Alarm は引き続き v1.1。設備監視の基盤を先に作り、履歴・警報エンジンの実装を今回の参考画像だけで前倒ししない。電力集計や保全管理も、集計・記録・業務処理が必要な部分は後続とする。

MES 寄りの生産計画、マスタ編集、生産・検査実績、トレーサビリティ、作業指示、在席ワーク管理、稼働ガント等は後回しとする。工程名や位置を表示する共通の描画部品と、ワーク追跡・業務データを管理する機能を分ける。

最初の代表画面は、前処理のような「槽・配管・ポンプ・計測値」を含む小さな工程図を候補とする。これを部品として配置・編集・保存し、同じ Project をランタイムで再現できることを先に検証する。初期の模擬値は実機の状態と区別して表示し、その後 Hub の値に接続する。この候補は実装済み機能やユーザー指定の確定レイアウトではない。

<a id="history-086"></a>

## Banto への統合（2026-10-18）

ユーザー指定により Banto をアプリ基盤とする。industrial と同じ `v6.7.0`（`1ffe507da973ca5103ede93b5ca438cda7c28d4e`）の `@banto/admin-core` / `@banto/theme` / `@banto/ui` を git サブディレクトリ依存として導入した。lockfile に解決コミットを保存し、上流の画面をコピーせず公開 API で組み込む。

`initBanto` の通知とローカル UI 設定を利用し、見出し・プロパティカード・状態表示・通知を共有部品へ移行した。テーマ切替・復元・OS 追従を検証する。上流の ADR-0007 に従い、ソース配布の `.svelte.ts` を含むパッケージは Vite の `optimizeDeps.exclude` に指定する。クラウドの pnpm データ・キャッシュ用ディレクトリは `/workspace` 配下に明示する。

現在の起動対象はローカルファイル編集に限定する。ログインプロバイダは認証済みセッションを発行せず、`resolve` は常に `none` とする。Banto の空のメモリ DataProvider は起動基盤の登録のみで、Project の保存先ではない。Banto のバックエンド・アカウント管理・Tauri の接続は後続とし、サーバー接続失敗をログイン不要な運転状態に読み替えない。

[運用・ログイン方針](../design/runtime/access-policy.md) に、開発・初期設定中のログイン省略、運用開始時のユーザー管理、再起動後の匿名閲覧を記録した。これは正式な運用モードの実装ではない。

<a id="history-087"></a>

## 複数画面の管理（2026-10-18）

空画面の追加、名前・viewport サイズの変更、画面全体の複製・削除を編集コマンドへ追加。既存の schema 0.2.0 の screens 配列を使い、保存形式は変更しない。画面数は 1〜100、空白だけの名前を拒否し、サイズ変更で図形の座標・サイズを変換しない。複製時は画面と配置の UUID v7 を再発行して配管等のデータを独立させる。Symbol 定義は共有し、画面削除時も定義を自動削除しない。

各変更を 1 操作として履歴に記録し、追加・複製後は新しい画面を選ぶ。削除には確認を表示し、最後の画面の削除は禁止する。削除や履歴操作で現在の画面がなくなった場合は先頭へ戻す。画面切替時に Renderer を作り直して、進行中のドラッグ状態を別画面へ持ち越さない。選択状態や起動画面は保存せず、JSON 読込時は先頭画面を表示する。

契約テストとブラウザで画面管理、履歴の復元、画面ごとの図形と共有定義の JSON 往復を検証する。画面順の変更、画面遷移 Action、起動画面の指定は後続。認証は引き続き延期する。

<a id="history-088"></a>

## 配置サイズの直接変更（2026-10-18）

単一選択した Rectangle / Ellipse / Text / Symbol の四隅と各辺にリサイズハンドルを追加。SVG の画面変換を逆変換して design 座標で処理し、対辺を固定する。変更する辺だけを画面グリッドに吸着し、Alt で吸着を解除できる。幅・高さの最小値は 1 unit、反転は行わない。方向キー操作と Shift による移動量の切替にも対応。

ドラッグ中の表示は Renderer 内の一時状態とし、pointer up で既存の update コマンドを通して座標・サイズをまとめて確定する。Esc / pointer cancel では破棄する。失敗・無変更は履歴と revision を増やさない。Symbol 定義・他インスタンスは変更せず、縦横比を保った viewport 内表示を維持する。Text は従来の描画仕様どおり高さに応じて文字サイズも変え、幅による自動折返しは行わない。schema 0.2.0 の変更はない。

契約テストで全 8 方向、対辺の固定、吸着、最小値を確認し、ブラウザで取消・Alt 解除・キーボード・Undo / Redo・JSON 往復・Symbol の共有維持を検証する。複数配置の一括リサイズ、縦横比固定、回転は後続。認証は引き続き延期する。

<a id="history-089"></a>

## Symbol ライブラリ・定義編集（2026-10-18）

Project 内の Symbol 定義を作成・編集・複製・削除し、現在の画面へ配置できる。定義の編集対象を明示して既存の図形編集コマンドを再利用し、全 Project をコピー上で検証する。履歴は通常画面と定義で共通の 50 操作とし、Undo / Redo も revision を増やす。定義の編集を終了しても変更は保持し、ファイルへの永続化は JSON 保存で行う。

既存の schema 0.2.0 に合わせ、定義は最大 100、内部図形は 1 つ以上。新規定義は Rectangle 1 つを初期配置する。定義へ追加する図形の初期サイズは表示領域に収める。入れ子は禁止し、画面から参照される定義は削除できない。配置数を編集 UI に示し、形状を分岐するときは定義複製を使う。複製は定義・内部図形の ID を全て再発行し、既存配置の参照先を変えない。

変更は全画面の参照配置へ反映するが、配置の位置・サイズ・色は変えない。配置描画は従来の単色仕様を保ち、定義内の色を優先しない。別定義への差替え、外部定義の取り込みは後続。認証は引き続き延期する。契約テストと E2E で共有・独立複製・参照保護・履歴・JSON 往復を検証する。

<a id="history-090"></a>

## 編集ワークスペース（2026-10-18）

幅 1100px 以上の編集表示は左の Project / 部品ライブラリ、中央のキャンバス、右のプロパティの 3 列とする。個別のスクロール領域を設け、左右の設定操作がキャンバスの位置を変えないようにした。中間サイズは 2 列、小画面は縦積みとし、表示プレビューでは右パネルを非表示にする。Symbol 定義のキャンバスは viewport の高さに合わせて大きさを抑える。頂点・リサイズハンドルとグリッド線の表示サイズは SVG の拡大率から補正し、小さな定義を大きく表示しても編集用表示が形状を隠さないようにする。これは編集 UI の配置で、Project のデータ形式には影響しない。

デスクトップでのキャンバス保持、小画面での横方向のはみ出し防止をブラウザで確認する。scripts/capture-ui.mjs は静的工程図の編集・Symbol 編集・表示プレビューを UI 操作で撮影する。生成画像は Git 管理外の成果物とし、ems-apps からの画像取り込みや合成は行わない。

<a id="history-091"></a>

## フロントエンド UX 設計（2026-10-18）

ユーザー提示の SCADA Designer 画面を参考に、Astra に UX 設計を依頼した。[フロントエンド UX 設計](../design/editor/frontend-ux-design.md) に、現状と提案を区別した画面構成・操作フロー・段階的な受入基準を記録する。Project ツリーと Symbol パレット、キャンバス、Inspector、必要時に開くタグ / 診断ドックを中心とする。画像は現状の実画面と未実装の構成ワイヤーフレームを同梱する。

この区切りでは設計文書のみを追加し、アプリ・Project schema・上流参照スナップショットを変更しない。認証の延期、Hub 経由の接続、MES 後回し、ems-apps の画面・コード・アセットを取り込まない制約を維持する。

<a id="history-092"></a>

## 部品検索とパレットの分離（2026-10-18）

PartPalette / SymbolLibrary / SymbolThumbnail を独立コンポーネントに分け、配置操作と共有定義の管理を分離した。パレットは NFKC 正規化した日本語・英語キーワードで基本図形・標準 Symbol・Project 内の定義を検索し、サムネイルから既存コマンドで配置する。定義編集中は基本図形だけを出し、入れ子を作る入口を表示しない。検索は一時的な UI 状態で revision と履歴を変えない。

Banto の色・フォーカストークンと既存の描画部品を使い、外部リポジトリの画面や画像は取り込まない。Project schema は変更していない。ブラウザで検索・配置・共有・履歴・キーボード入力の分離を確認する。フローティングとドッキングは引き続き後続とする。

<a id="history-093"></a>

## キャンバスのズーム・パン（2026-10-18）

CanvasWorkspace を描画・入力と Project 編集の間へ追加し、表示用の倍率・スクロールを画面 / Symbol 定義ごとに保持する。初期は全体表示、手動倍率は 25〜400%、100% は 1 design unit = 1 CSS px。大きい設計領域の全体表示は 25% 未満を許す。表示変換は Project の座標を変えず、Renderer の逆変換と既存の編集コマンドをそのまま使う。

ズーム時に viewport 中央の design 座標を保ち、端ではスクロール可能範囲へ制限する。パンツール・Space 併用・中ボタンに対応し、Esc / pointer cancel で戻せる。表示確認は全体表示、編集へ戻ると以前の状態を復元する。JSON / サンプル読込で表示状態をリセットし、履歴・revision・書出しデータへ入れない。表示領域はキーボードでもスクロールできるフォーカス先を持つ。

追加コマンドへ任意の中心座標を渡せるようにし、ブラウザからは見えている領域の中央へ新規配置する。図形の外枠を基準に位置を決め、Symbol は定義を共有し、追加全体を 1 操作で確定する。schema は変更していない。

単体テストで fit と中心座標の保持、領域の制限、不正値の拒否を確認する。ブラウザでは 25 / 100 / 400% の移動・サイズ・頂点編集、パン取消、画面別復元、JSON の表示状態非混入と再読込を検証する。ルーラー・範囲選択・表示状態の永続化は未実装。

<a id="history-094"></a>

## 保存状態と未適用入力の保護（2026-10-18）

適用済みの Project は読み込み / ダウンロード要求時の内容と比較する。revision と UI 状態は比較から除き、Undo / Redo で基準内容へ戻れば変更表示も戻す。初期サンプルも比較基準にするが、ファイルに保存済みとは表示しない。書き出し失敗では基準を更新せず、成功時も実ファイルの保存完了ではなく要求時刻を表示する。

画面・共有定義と図形・複数移動フォームの未適用入力を追跡し、対象切替・編集・履歴・モード変更・書き出し前に適用 / 破棄 / キャンセルを選べる。複数フォームは HTML 制約とコピー上の編集コマンドを全件検証してから適用する。不正値では入力と対象を保持し、先行フォームの部分適用を防ぐ。履歴は成功したフォームごとの操作を維持する。キャンバス操作の途中に確認した場合、解決後にジェスチャーを再実行する。

ファイルは先に読み込み・検証し、その後に入力の解決と Project 置換確認を行う。置換確認から書き出しても自動で置き換えない。ページ離脱の確認は補助であり、自動保存・再起動復旧は未実装。schema は変更していない。単体テストで内容比較、ブラウザで複数フォーム・検証失敗・Undo・書き出し失敗・置換取消・ショートカット・離脱確認を検証する。

<a id="history-095"></a>

## 読み取りタグ割り当ての基礎（2026-10-18）

上流 §8.4 / §9 と SDK の外部名・Quality 契約を確認し、画面 Text の `shape.binding.externalName` を導入した。共有定義内の直接 Binding は拒否し、Equipment slot 導入前に共有定義へ現場固有の参照を混入させない。割り当ての変更・解除は既存の編集コマンド・履歴・未適用入力保護を使う。同じタグを複数の Text に表示でき、複製・JSON 往復で参照を保持する。

Project と最小 Runtime のバージョンを `0.3.0` に更新し、共通 schema・Rust / TS・サンプルと検証を揃えた。旧 `0.2.0` の自動移行は追加しない。既存の `0.1.0` 読込経路は移行先を `0.3.0` に更新しただけで、互換性保証は行わない。

現在は Hub 未接続を明記し、割り当て済み Text を `-- · 未接続` と表示する。将来の host が SDK の値を渡すための表示専用 DTO と SVG 描画経路を用意し、Good の有限数だけを数値表示、Stale / Bad / 未解決 / 無効値は状態付きの欠測表示にする。値・接続状態は Project と履歴へ保存しない。実際の接続や SDK 状態機械・式評価の複製は作っていない。

詳細は [タグ Binding](../design/equipment/tag-binding.md)。次は固定コミットの SDK の公開 API と host の接続方法を確認し、catalog の存在・型照合と購読、切断・再接続・再解決を実装する。認証は industrial 側の変更完了まで延期を継続する。

<a id="history-096"></a>

## Project 内タグ参照一覧（2026-10-18）

タグ割り当てがある場合だけ、編集キャンバス下に折りたたみの参照一覧を表示する。全画面の直接 Binding を外部名の完全一致で集約し、各使用箇所への移動と、外部名・画面名・静的テキストの検索を実装した。検索にだけ文字幅・大文字小文字の正規化を使い、Binding の同一性は変更しない。

使用箇所への移動は未適用入力の保護を通し、画面と Text を選んで割り当て欄へフォーカスする。共有定義からも通常画面へ戻れる。一覧は Project から算出して Undo / Redo に追従し、索引や検索・開閉状態を JSON / 履歴に含めない。Project 置換で検索をリセットする。Hub の Tag Browser、存在・型照合、値取得とは区別し、未接続と表示する。

<a id="history-097"></a>

## SDK の読み取り投影境界（2026-10-18）

`crates/scada-runtime` を追加し、`banto-tagclient` を参照元の `c4a61bc08ddf6d03fa56974bf1fcad08d12cbb5a` に固定した。検証済み Project の Text 参照を外部名で集約し、SDK の Live current と同じ世代の catalog を表示用 DTO へ投影する。値・品質・型・source・世代が成立しない場合は正常値として公開せず、非 Live 状態は旧値を消す。値の provenance と Project の対応情報を保持するが、Project JSON は変更しない。

実 SDK を loopback のモック Hub へ接続し、初回値・WS 更新・Bad 化・切断時の値消去・shutdown を検証した。一方、SDK の worker は未解決名が 1 件あると全要求の current を止め、public state は対応 catalog を同じ更新で取得できないことも再現した。

Astra の設計レビューにより、SCADA 側で要求の絞り込みやタグごとの handle を管理する恒久回避策は作らず、共有契約の拡張を [industrial #682](https://github.com/tyaro/banto-industrial/issues/682) に起票した。正式 Host は SDK の部分解決と同世代 metadata 公開を先行させる。今回の完了範囲は adapter と実 SDK のプロトコル検証であり、ブラウザのライブ接続・正式 Runtime mode・認証の実装ではない。[詳細](../design/runtime/runtime-sdk.md)。

<a id="history-098"></a>

## 保存される画面順の並べ替え（2026-10-18）

画面管理の「画面を上へ / 下へ」で `screens` 配列の順番を変更できる。移動時は画面と図形の ID・内容、選択対象、共有定義を保持し、1 操作として履歴に記録する。先頭 / 末尾での移動は履歴・revision を増やさない。未適用入力は既存の適用 / 破棄 / キャンセルを通す。

並び順は JSON に保存し、読込時は従来どおり先頭の画面を表示する。配列先頭と別の起動画面指定や画面遷移 Action を追加したものではない。schema は変更せず、単体とブラウザで対象保持・Undo / Redo・JSON 往復・読込先頭を検証する。

<a id="history-099"></a>

## Symbol 配置の参照先変更と独立コピー（2026-10-18）

画面上の Symbol 配置の参照先を Inspector で変更し、既存の適用・未適用入力保護を通して確定できる。配置 ID・位置・サイズ・色・order は維持し、他の配置や定義を書き換えない。表示サイズに対する定義 viewport の描画は既存の `xMidYMid meet` を使う。

「定義を複製してこの配置に適用」は、定義と内部図形を新しい UUID v7 へ deep clone し、選択配置の参照先だけを複製定義へ変更する。全体を 1 回の履歴操作にし、成功時は複製定義の編集へ進む。複製定義の形状編集は元の共有定義や他の配置へ波及しない。

schema 0.3.0 は変更しない。未存在の定義・Symbol 以外の配置・定義内の入れ子・表示プレビューからの変更を拒否し、失敗時は元の Project を保持する。単体とブラウザで参照先変更・原子的 Undo / Redo・別画面への非波及・JSON 往復を検証する。

<a id="history-104"></a>

## 次の共有Symbol工程（2026-10-19）

[静的な配色の仕様](../design/graphics/symbol-color-design.md)へAstraレビューを反映し、0.9.0で配置ごとの単色／定義色を実装した（[記録](#symbol-color-progress)）。新規は単色を既定とし、定義色のSymbolへ共通色を適用する際は、明示チェック付きでモードと色を一括変更する。状態別表示・Binding・slotは後続に残す。

<a id="history-105"></a>

## 次の図形スタイル工程（2026-10-19）

Astraの読取専用レビューに従い、[矩形・楕円の塗りと枠線](../design/graphics/shape-paint-design.md)を次の工程にした。必須paint・共通色の適用規則・本体寸法と描画外形・Symbol viewportの維持を具体化し、0.10.0で実装した（[記録](#shape-paint-progress)）。状態別表示・回転・幾何グループを含めない。

<a id="history-106"></a>

## 次の枠線スタイル工程（2026-10-19）

Astraレビューを[矩形・楕円の枠線一括編集](../design/editor/selection-outline-design.md)へ反映した。既存の枠線の部分変更と新設を分け、混在時の明示指定・共通値の集計対象・矛盾指定の拒否を具体化し、実装した（[記録](#selection-outline-progress)）。Project 0.10.0のpaintを使い、schemaは変更していない。

## 2026-10-20: 原本付きclipboard試験の非同期書込待ち

`46b21f6`の[CI](https://github.com/tyaro/temp-scada/actions/runs/39401269250)でE2E第2分割が失敗した。診断artifactでは画像fit試験のコピー成功後に貼付配置が増えず、Ctrl＋C直後のCtrl＋Vが原本の非同期書込中に発生していた。画像fitと埋込clipboard試験は「コピーしました」の完了状態を確認してから貼り付け・読取へ進める。固定sleepや自動retryを追加せず、既存の切取・所有者保護を維持する。関連8ブラウザと全体整形が成功した。

## 隙間均等化後のツールバーCI修正

`e60d80b`の[CI](https://github.com/tyaro/temp-scada/actions/runs/39409515458)はfrontend・Rust・E2E3区画が成功し、1区画の既存ツールバー試験が失敗した。End／Homeから左への循環で最後の操作を中心等間隔と固定していたため。新たな最後の操作「隙間を垂直方向に均等化」へ期待を更新し、狭い幅での可視性も追加する。無効項目のスキップ・編集入力へのHome非干渉・操作実行の検証は維持する。判定や待機時間を緩めない。

## 作図操作の画面案内を現行範囲へ更新

埋込Viewの追加ダイアログに残っていた「Viewを含むコピーは未対応」を、依存画面・共有定義・原本を含めるclipboard v4の対応へ更新した。機器の関連付けを含むコピー・入れ子・埋込内操作の制約は維持する。操作ガイドの中心等間隔はグループを含む「単位」で数える表記とし、配列複製の組数・Undo・参照共用も案内する。モデル・操作の変更はない。

## 配列追加後の保存状態によるtoolbar折返しを修正

`797327d`の[CI](https://github.com/tyaro/temp-scada/actions/runs/39411678090)はfrontend・Rust・新しい配列試験を含むE2E2区画が成功したが、既存数値2件と範囲選択1件が失敗した。Astraがtraceで、dirtyの長い保存状態による2段化と、blur確定で1段へ戻る位置移動を特定。配列ボタン1個の追加で折返し境界を超えていた。クリック中の対象移動・古いhandle位置・viewport変更による範囲取消という実操作上の問題で、取消保護や待機を緩めず直す。

保存状態を固定幅220px、高さ38px（badge24px＋常設dirty行14px）へ変更した。長い表示は省略し、全文DOMとtitle・読み上げ通知を維持する。新回帰は修正前1840pxで37→59.9375pxに変化して両テーマ失敗し、修正後は両テーマの10幅（1920〜650px）でdirty／確定時の高さ不変、最後の650pxで保存後の高さ不変を確認した。既存数値・範囲・toolbarと合わせた18件が2workersで成功。型エラー／警告0・buildも成功。

## プロパティ単体の浮動配置（2026-10-20・日本時間）

[初回設計](../design/editor/inspector-floating-design.md)に従い、同じフォームDOMのCSS配置で右固定／浮動、移動・resize、表示切替と明示保存を接続した。上部境界のResizeObserver再計測、左上固定の右下resize、操作途中の上位層再確認はAstraレビューを反映した。Project0.31.0・Rust契約・Undoは変更しない。左／下部・任意ドッキングは後続。

検証: TS全1027件（新規配置model6件）、新規11件を含む関連ブラウザ46件が2並列で成功。型チェックはエラー／警告なし、本番ビルド成功。全ブラウザのローカル再実行ではない。入力DOM・複数draft・不正値・通常blur・IME・取消・保存失敗・旧slot・破損設定・狭い画面・上位Menu・手動倍率／中心を確認し、両テーマの実画面を保存した。既存のbundleサイズ警告は継続する。

## 複数配置の不透明度（2026-10-20・日本時間）

[設計](../design/graphics/selection-opacity-design.md)に従い、既存opacityを原子的に一括設定するコマンドと明示適用フォームを追加した。mixed表示・0%・非表示件数、ロックとグループの全体拒否、Symbol定義色・paint・Image原本／crop・埋込先の保持、Undo／no-opへ接続した。Project0.31.0とRust保存契約は維持する。

検証: 新規6件を含む関連TS76件、型チェック（エラー／警告なし）、本番ビルドが成功。ブラウザは既存色・浮動17件と不透明度5件を確認した。最初の不透明度試験は複数フォーム時に直接適用するという誤った期待1件を既存の確認契約へ修正し、5件の再実行ですべて成功した。全ブラウザのローカル再実行ではない。両テーマの適用後実画面を保存した。

## 複数配置の幅・高さの統一（2026-10-20・日本時間）

[具体設計](../design/editor/selection-size-design.md)に従い、各配置の中心・角度を維持してローカル枠寸法を明示統一する。AstraのUXレビューで選択順による暗黙基準を避け、ドメインレビューで全候補準備・参照保持・一括拒否を確認した。非有限範囲と桁落ちによる中心喪失も拒否する。

検証: 新規7件を含む関連TS45件、型チェック（エラー／警告なし）、本番ビルド成功。新規5件と既存の色・不透明度を合わせたブラウザ16件が2並列で成功。定義所有者の最初の単体試験は、矩形等を持たないfixtureの選択誤りを修正した。全ブラウザのローカル再実行ではない。両テーマの実画面を保存した。Project0.31.0・Rust保存契約は維持する。

## Textだけの一括文字書式（2026-10-20・日本時間）

[設計](../design/graphics/selection-text-style-design.md)に従い、既存TextStyleの部分patchを複数のTextへ原子的に適用する。対象世代・完全な選択snapshot、複数フォームとIMEの保護、適用後の入力解除、同値no-opとUndo一回へ接続した。本文・参照・幾何・bool色は保持し、混在・lock・groupは全体拒否する。

検証: 新規5件を含む関連TS15件、型チェック（エラー／警告なし）、本番ビルド成功。新規5件と既存のサイズ・1行Textを合わせたブラウザ19件が2並列で成功し、定義選択を機器情報とslotの混在へ強化した最終条件1件も再実行して成功した。全ブラウザのローカル再実行ではない。両テーマの実画面を保存し、Project0.31.0・Rust契約は維持した。

## 静的複数行Textの計算基盤（2026-10-20・日本時間）

[具体設計](../design/graphics/multiline-text-design.md)へAstraのUX・数理レビューを反映し、区切り正規化、幅用省略と可視行の実ink計算をpure helperへ追加した。先頭／末尾空行、横縦同時省略、最終「…」で実高さが変わる場合、grapheme、極小枠、文字列metricsの一回内cacheを確認した。新規10件を含む関連TS14件・型チェック（エラー／警告なし）が成功。Project0.31.0と既存一行描画・UIは維持し、保存契約と画面接続を次に進める。

## 浮動プロパティのresize通知とpointerupの競合修正（2026-10-20・日本時間）

`873af9e`の[CI失敗](https://github.com/tyaro/temp-scada/actions/runs/39420563834)をtraceで調べ、画面サイズ変更直後にresize通知よりpointerupが先行すると、取消されず移動位置が確定することを確認した。通知の到着を抑止した再現試験を追加し、修正前に同じ座標差分で失敗することを確認した。開始時のnative window寸法を操作捕捉ごとに照合するよう修正した。

検証: 型チェック（エラー／警告なし）・本番ビルド成功。関連21件の初回は20成功・長い保存復元1件がローカル2並列実行で30秒の全体制限へ到達。同一コードでその試験と保存失敗・capture取消・新規再現の4件を単独再実行し、すべて成功した。timeout延長やretryは追加しない。後続の純粋な計算基盤`1b04755`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39421224788)成功だが、旧UIの通知競合は今回の再現試験で固定した。

## 旧開発計画に残っていた実施記録（2026-10-21整理）

以下は移動時点の原文。本文の「次は」「停止」「確認待ち」は当時の指示・検証状態を示す。現在の進捗は[実装状況](../project/implementation-status.md)、今後の判断は[開発計画](../project/development-plan.md)を参照する。

<a id="plan-note-01"></a>

## 状態色の初期工程の完了（2026-10-20）

bool Textに続き、共有矩形／楕円の単色塗り・Polyline／矢印への状態色追従と参照保護を実装した。読取状態一覧を残し、色だけに状態判定を依存させない。[初期の提供範囲](../design/equipment/state-color-following.md)を現在の実装とする。次は実catalog／Host接続の上流契約を再確認し、機器context付き共通画面・Faceplateへ進む。任意式・数値範囲・複数条件の状態規則は別途設計する。

<a id="plan-note-02"></a>

## 機器の読取詳細の初期実装（2026-10-20）

共有SDK #682の対応を待つ間、保存形式を増やさない[機器の読取詳細](../design/equipment/equipment-read-details.md)を先行する。機器の全採用slotを宣言順に表示し、既存画面小窓と同じstack・合計4件上限を共用する。正式Faceplateモデル・共通画面・遠隔操作は未導入。選択Symbolからの明示起動と、draft解決後の対象機器の再確認も実装した。実catalog／Hostは上流の最新契約確認後に接続する。

<a id="plan-note-03"></a>

## 任意の機器種別の編集（2026-10-20）

既存EquipmentCommandに対応する[機器種別編集UI](../design/equipment/equipment-type-editing.md)を接続した。種別名と任意のbool／number slotを一件単位で編集し、採用保護を維持する。機器割付との切替と構造draftを先に整え、新しいテンプレートや状態評価モデルは導入していない。続けて台帳の検索と20件ページ表示を実装した。使用先確認と実catalog／Hostの上流契約の確認を継続する。

<a id="plan-note-04"></a>

## 機器の読取確認と図面の往復（2026-10-20）

読取詳細から全画面の機器使用先へ移動する入口を追加した。既存の使用先選択を共用し、非表示・ロックを維持し、幾何グループは一単位の選択とする。機器台帳検索の`adc1b08`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39387797784)成功。正式Faceplate・型付き共通画面・実catalog／Hostは引き続き後続とする。

<a id="plan-note-05"></a>

## 元機器から別機器を登録（2026-10-20）

Astraレビューの推薦に沿い、現行保存契約のまま独立した機器を作る入口を追加した。元種別・採用slotを引き継ぎ、外部名をnullへ戻して既存createコマンドで一括登録する。図形の複製は従来通り同じ機器を参照する。正式設備テンプレート・図面からの機器化・実catalog／Hostは後続。[詳細](../design/equipment/equipment-register-design.md)。

<a id="plan-note-06"></a>

## 関連付け候補の保存設定確認（2026-10-20）

Astraレビューの次候補として、Symbolが実際に使うslotと機器の保存設定を確認する読取表示を追加した。未適用の両選択候補へ追従し、hidden・未使用宣言とcatalog未確認を区別する。[範囲と実画面](../design/equipment/symbol-equipment-check.md)。実catalog／Hostのindustrial #682は2026-10-20に再確認してOPEN、更新は2026-10-18のまま。共有購読のライフサイクルを独自実装せず、上流対応待ちを維持する。

<a id="plan-note-07"></a>

## 図面と機器台帳の設定の往復（2026-10-20）

図面から関連機器の台帳へ移る明示的な入口を追加した。機器設定を選択配置のプロパティへ複製せず、既存台帳の編集へ集約する。読取詳細とは目的を分け、未適用入力と遅延focusの世代保護を維持する。[範囲](../design/equipment/equipment-symbol-association.md)。図面からの機器化・正式テンプレート・Faceplateは後続とする。

<a id="plan-note-08"></a>

## 機器操作のcontext入口（2026-10-20）

右クリックの既存選択メニューへ、単一Symbolからの台帳設定・読取詳細の入口を追加した。プロパティを隠した編集とレイヤーのキーボードメニューにも対応し、既存draft・対象再取得を共用する。共通操作をプロパティへ重複実装せず、メニュー生成の責務を維持する。

<a id="plan-note-09"></a>

## 配置画像の表示方式（2026-10-20）

計画に残っていたcover／stretchを[配置Imageの独立設定](../design/images/image-fit-design.md)として追加する。保存とminRuntimeVersionを0.28.0へ揃え、crop後の範囲を中央meet／slice／noneで枠へ写す。原本・配置枠・crop・回転・opacityを維持し、既存の原本付きpackage／clipboardを共用する。背景crop・ドラッグcrop・Symbol内画像は後続。機器context／Hostの上流待ちとは独立した工程とする。

<a id="plan-note-10"></a>

## 背景画像の数値crop（2026-10-20）

[背景cropの独立設定](../design/images/background-image-crop-design.md)を0.29.0へ追加する。切出し数値の意味検証と描画を配置Imageと共用し、背景のoriginalは切出し元画素サイズの中央配置とする。同hashの保持・別hashの解除・decode中のcrop／原本変更の永続失効を具体化した。配置Image・通常選択・clipboardは変更しない。ドラッグcrop・Symbol内画像・埋込Viewのclipboardは引き続き後続。

<a id="plan-note-11"></a>

## 埋込Viewのclipboardの後続実装（2026-10-20）

[clipboard v4](../design/images/screen-view-clipboard-design.md)を追加した。参照画面の共有とsnapshot import、必要Symbol／原本の閉包、ID再発行、同一編集世代の現行再利用、失敗時と切取の原子性を既存経路へ接続する。1段の埋込制約・機器関連付けを含むコピー拒否は維持し、正式Runtimeや機器context付き共通画面とは分離する。

<a id="plan-note-12"></a>

## 標準の選択modifierの補完（2026-10-20）

Windows標準操作の補完として、Ctrl／Command＋クリックをキャンバス・レイヤーの追加／解除へ接続した。範囲選択の追加にも対応し、Shift操作・グループ単位・draft保護・Undoを維持する。関連ブラウザ14件で確認した。

<a id="plan-note-13"></a>

## 2色放射グラデーションの後続実装（2026-10-20）

[2色放射gradient](../design/graphics/radial-gradient-design.md)を0.30.0へ追加した。正規化中心／半径・両端のRGBとα・種類別draftを共有描画へ接続し、線形とpatternの既存操作を維持する。多点stop・独立焦点・図上ハンドル・枠線gradientは引き続き後続。

<a id="plan-note-14"></a>

## レイヤーフォルダーの整理操作

同じ親内での一つ上・下への手動順変更を追加した。既存のorderを交換し、図面の重なり順や所属を変更しない。右クリックとShift＋F10、検索中と端の無効状態、未適用入力・Undoを確認する。位置指定ドラッグはこの工程と分ける。

<a id="plan-note-15"></a>

## 機器metadata表示の先行工程

[機器情報Text](../design/equipment/equipment-property-design.md)をProject0.31.0へ追加する。詳細提案§16.2／§17 C段階のうち、保存済み機器名・コード・種別名だけを共有Symbolへ投影する。定義例示・未関連状態・排他とコピー制約を明記し、現在Projectの台帳を表示元とする。正式Faceplate、機器context付きView、実catalog／Hostは引き続き後続。直前のフォルダー順変更`db4906b`は[全CI](https://github.com/tyaro/temp-scada/actions/runs/39406247823)成功。

<a id="plan-note-16"></a>

## 隙間の均等化

追加提案§4の寸法・配置補助から、[水平／垂直の隙間均等化](../design/editor/gap-arrangement-design.md)を先行する。Astraの推薦に沿い、中心等間隔を維持し、中心順・同中心は描画順、両端固定・負隙間拒否・グループ単位と明記する。既存の未適用入力・ロック・一回のUndoを共用し、新保存モデルは導入しない。

<a id="plan-note-17"></a>

## 配列複製の先行工程

[配列複製](../design/editor/array-copy-design.md)は追加提案§4の寸法・配置補助から、行列と有限ピッチの範囲で実装する。元を含む2〜100組、負ピッチ、追加数表示、owner上限、完全グループと一回のUndoを定義した。名称の連番や機器登録を暗黙に行わず、既存参照を共用する。正式テンプレート・機器context付き画面は後続。

<a id="plan-note-18"></a>

## 直近の保存区切り

Project0.32.0の[静的Text明示改行](../design/graphics/multiline-text-design.md)を保存し、`e0bddca`の全体CI39427769080が成功した。浮動操作・幾何を共通化した`9e7e5b0`も全体CI39428835461が成功。その上で[左作業パネル全体の浮動化](../design/editor/sidebar-floating-design.md)と左右の前面化・独立配置保存を接続した。この区切りの保存後はユーザー指示により一旦停止する。新しい機能には着手しない。

<a id="plan-note-19"></a>

## Bantoパネル基盤との比較評価（2026-10-21）

[ソース比較とブラウザ実験](../reviews/banto-dock-comparison.md)を記録した。`@banto/dock-svelte`の配置木・分割・タブを土台に、汎用の入力保護を既存`@banto/forms`へ集約し、パネルの生存期間と連携させる案を推奨する。SCADAにはProject固有の検証・適用・Undoを残す。現在のDockHostへの単純置換では未適用入力が失われる経路を確認したため、共通契約の受入を先行する。評価後にBanto [#432](https://github.com/tyaro/banto/issues/432)・[#433](https://github.com/tyaro/banto/issues/433)・[#434](https://github.com/tyaro/banto/issues/434)を起票し、[再現fixture](../reviews/banto-dock-fixture/README.md)と既存テストを引き渡した。依存更新・アプリ移行は未実施。

<a id="plan-note-20"></a>

## Bantoへの追加還元（2026-10-21）

[共通機能の引渡し一覧](../reviews/banto-contribution-handoff.md)に従い、操作／ショートカット[#435](https://github.com/tyaro/banto/issues/435)、非同期要求と一時資源[#436](https://github.com/tyaro/banto/issues/436)、UI設定の保存状態[#437](https://github.com/tyaro/banto/issues/437)、ブラウザ画像取込[#438](https://github.com/tyaro/banto/issues/438)を起票した。実装・回帰テストの固定リンクと受入候補を渡し、上流自身のテストへ抽出する。メニュー#427はPR#430で修正済み。固定依存更新・局所adapter撤去・共通化実装は未実施。

<a id="plan-note-21"></a>

## I1：画像cropの比率固定（2026-10-21）

[SCADA単体開発計画](../project/upstream-independent-plan.md)のI0／I1a／I1bを実施した。[操作仕様と実画面](../design/images/image-crop-aspect-design.md)に、自由／現在比率の固定・原本境界・数値連動・不正入力・IME・保存とUndoを記録した。Project・SDK・Banto共通基盤は変更していない。実装コミット`316a12c`の[全体CI39457887476](https://github.com/tyaro/temp-scada/actions/runs/39457887476)が成功し、I1を完了した。次はI2aの兄弟内並び順の仕様・ドメイン。今回の区切りでは着手していない。

<a id="plan-note-22"></a>

## I2：レイヤーの兄弟内挿入（2026-10-21）

[仕様・実装・実画面](../design/editor/layer-relative-order-design.md)に従い、同じ親・同じ種類の行の前後へ挿入する。フォルダー順は配置を変えず、配置はグループ単位で描画順を変更する。検索・ロック・対象snapshot・入力確認を検証し、フォルダー中央の所属変更は維持した。ローカル検証の資産競合と再確認も記録した。上流依存・Project0.32.0は不変。実装`e53a304`の[全体CI39462449843](https://github.com/tyaro/temp-scada/actions/runs/39462449843)が成功した。

<a id="plan-note-23"></a>

## I3：静的Textの折返し（2026-10-21）

[I3の実装仕様](../design/graphics/static-text-wrap-design.md)に従い、Project0.33.0で静的本文の折返しを保存・編集・共通描画へ接続した。TS／Rust／schema／現行サンプル・拒否する旧形式を揃え、Banto／Industrial依存は不変。全TS1097件とRust・CLI・関連ブラウザの結果、同時実行時の時間上限超過と分離した再確認を同文書へ記録した。実装`858225d`の[全体CI39466367294](https://github.com/tyaro/temp-scada/actions/runs/39466367294)が成功した。I3を完了した。次工程はI4の詳細化。

<a id="plan-note-24"></a>

## I4：単色塗り・枠線α一括編集（2026-10-21）

[採用仕様と実画面](../design/graphics/selection-paint-alpha-design.md)に従い、矩形・楕円の既存単色塗り／枠線だけを対象に実装した。Text・線・Symbol等やgradient／pattern別αへは広げない。全TS1104件、新規ブラウザ4件、既存回帰27件、型・buildが成功した。Project・Banto・Industrialの契約は変更しない。修正`bf187f6`を含む[全体CI39535689050](https://github.com/tyaro/temp-scada/actions/runs/39535689050)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。I4を完了した。I5は条件を揃えた計測から判断する。

<a id="plan-note-25"></a>

## I5初回：混在図面の計測・読込改善（2026-10-21）

[結果と再現手順](../performance/mixed-editor-quality.md)に、100／500／1000配置の本番ブラウザ計測、SVG変換を含む文字寸法一致、保存と資源寿命を記録した。文字計測probeだけを隔離し、1000配置の再読込中央値を約37.7→17.8秒へ短縮した。実装`8a7cf21`の[全体CI39540132164](https://github.com/tyaro/temp-scada/actions/runs/39540132164)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。初回の区切りを完了した。I5bはキー移動・Undoのドメイン処理／Svelte更新／レイアウトの内訳を計測する。残る遅延を隠さず、差分Undo・大域cache・検証省略を先行導入しない。SDK・認証・正式Runtimeへは拡張していない。

### I5b進捗：履歴復元の重複検証（2026-10-21）

[内訳・再現手順](../performance/mixed-editor-quality.md)に沿い、Nodeの混在fixture計測と本番ブラウザのキー別CDP記録を追加した。履歴復元候補をserialize経由で二重検証する経路だけを減らし、入口検証・revision上限・独立コピー・現在状態のsnapshot検証を保持する。Nodeの1000配置Undo中央値は60.4→42.6ms。本番3規模で保存・原本・文字投影・URL解放、単体1107件・関連ブラウザ9件・型・build・整形が成功した。変更後も1000配置のUndo約655ms・移動約697msで、ブラウザ全体の応答改善完了とは扱わない。実装`27f10b9`の[全体CI39545209042](https://github.com/tyaro/temp-scada/actions/runs/39545209042)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。差分Undo・大域cache・上流依存の変更はない。

I5bの次の区切りは残るScriptDurationのサンプリングprofile。Nodeとブラウザ時間を差し引かず、Svelte更新・canonical比較・snapshotの実call stackから限定改善を選ぶ。

### I5c進捗：Project snapshotの監視境界（2026-10-21）

[profile・通常計測・交互比較](../performance/mixed-editor-quality.md)を根拠に、AppのProjectと確認待ちreplacementだけを`$state.raw`へ変更した。command・history・adoptで検証済みの独立候補を作りルート更新する契約を維持する。深い監視の費用を減らし、通常runの1000配置の移動中央値は約697→497ms、Undo約655→410msだった。一方、再読込には大きなばらつきがあり、通常runの増加を交互比較で一貫して再現したとは判断しない。読込非劣化や十分な大図面性能の保証ではない。保存・原本・文字投影・URL解放、単体1107件・関連ブラウザ17件・型・buildが成功した。実装`fa595d0`の[全体CI39548196580](https://github.com/tyaro/temp-scada/actions/runs/39548196580)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。検証・履歴・保存モデル・上流SDKの契約は変更しない。

### I5d進捗：単一行Text計測の切分けと候補評価（2026-10-21）

[診断・寸法比較・通常benchmark・A/B/B/A](../performance/mixed-editor-quality.md)を保存した。残る図面側の単一行計測2,400回を隔離へ移す候補は400 Textの表示一致を満たしたが、交互比較の再読込平均は基準約18.4秒／候補約21.9秒で、改善を確認できなかった。一律置換は採用せず、アプリのTextPrimitiveは基準へ戻した。診断runnerと単一行fitの両テーマ288条件比較試験、再生できる候補patchを資産として残す。候補では関連ブラウザ35件・単体1107件・型・buildと保存／原本／資源解放が成功した。最終差分`94078be`の[全体CI39553076790](https://github.com/tyaro/temp-scada/actions/runs/39553076790)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。現行の保存契約・上流依存は不変で、I5dは評価の区切り。次はstyle／layout局所化の別候補を設計し、cacheや計測省略は先行しない。

<a id="plan-note-26"></a>

## 次工程I6（2026-10-21）

I5eのstyle tree分離候補は実測で読込短縮を確認できず未採用。[評価記録](../performance/mixed-editor-quality.md)を残し、性能の限定改善・候補評価は一区切りとした。次は[参照名一括置換](../design/equipment/text-reference-replacement-design.md)を純粋計算／commandとUIに分けて進める。統合設計§9の具体化であり、I6aの基盤は実装・全体CI成功。I6bの差分確認UIも実装・ローカル検証済みで、全体CI確認待ち。実Hub・Equipment／Symbol slot・認証の延期は維持する。

<a id="i6-completion"></a>

## I6：タグ参照名の差分確認・一括置換の完了（2026-10-21）

I6aの`f783428`とI6bの`0bd2559`を保存。[I6aのCI39558083032](https://github.com/tyaro/temp-scada/actions/runs/39558083032)・[I6bのCI39559236819](https://github.com/tyaro/temp-scada/actions/runs/39559236819)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。ローカルでは全単体1121件、新規6件＋既存7件のブラウザ計13件、型・build・整形、両テーマの実画面を確認した。保存契約はProject0.33.0のまま。対象・除外・操作は[採用設計](../design/equipment/text-reference-replacement-design.md)に記録する。

<a id="independent-records"></a>

## 単体開発I0〜I6の実施記録（移動時点）

2026-10-21整理。以下は当時の原文で、確認待ち・次工程の記述を現在の状態と混同しない。I6bの最終結果は[完了記録](#i6-completion)を参照。

<a id="independent-note-01"></a>

## I0／I1の実装記録（2026-10-21）

基準`05c7ba7`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39454570139)成功と、既存crop計算11件の成功を確認して着手した。[比率固定の仕様・実画面](../design/images/image-crop-aspect-design.md)に沿い、I1aの純粋計算とI1bの配置／背景UIを実装した。比率はフォーム内の補助状態で、Project0.32.0・SDK・原本bytesは不変。関連単体72件、操作ブラウザ13件、再起動試験の強化後の1件再確認、既存crop／背景18件、型・build・整形が成功した。実装コミット`316a12c`の[全体CI39457887476](https://github.com/tyaro/temp-scada/actions/runs/39457887476)も成功し、I1を完了した。

I1の保存後、継続指示によりI2を実装した。下記を現在の進捗とする。

<a id="independent-note-02"></a>

## I2の実装記録（2026-10-21）

[兄弟内挿入](../design/editor/layer-relative-order-design.md)の計算・内部command・挿入線・入力確認と構造snapshotを接続した。新規と既存のローカル検証、両テーマ実画面を記録した。Project形式・上流依存は不変。実装`e53a304`の[全体CI39462449843](https://github.com/tyaro/temp-scada/actions/runs/39462449843)が成功した。[I3の詳細仕様](../design/graphics/static-text-wrap-design.md)に沿い、静的Textの折返しへ進む。

<a id="independent-note-03"></a>

## I3の実装記録（2026-10-21）

[I3の仕様・受入・実画面](../design/graphics/static-text-wrap-design.md)に従い、Project0.33.0のwrap属性と、語境界／書記素での折返し・単独フォーム・共通描画を実装した。Banto／Industrialの固定依存は更新していない。ローカルで全TS1097件、Rust51件・Clippy・CLI4サンプル、関連ブラウザの新規4件・既存26件の確認と負荷を分けた再実行を記録した。実装`858225d`の[全体CI39466367294](https://github.com/tyaro/temp-scada/actions/runs/39466367294)が成功した。I3a／I3bを完了した。次はI4の対象paint・混在・拒否規則の詳細化。

<a id="independent-note-04"></a>

## I4の実装記録（2026-10-21）

[単色塗り・枠線のα一括編集](../design/graphics/selection-paint-alpha-design.md)に対象と原子的拒否規則を定め、矩形・楕円の既存paintへ接続した。塗り／枠線を独立に指定し、空欄保持・混在表示・省略alphaのno-op・Undo・入力保護を確認する。Text・Polyline・Symbolとgradient／pattern別αは後続。Project0.33.0・上流SDKは維持する。全TS1104件、新規ブラウザ4件、既存回帰27件、型・本番buildが成功した。両テーマの実画面も仕様へ保存した。修正`bf187f6`を含む[全体CI39535689050](https://github.com/tyaro/temp-scada/actions/runs/39535689050)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。I4を完了した。次はI5の実測条件を整理する。

<a id="independent-note-05"></a>

## I5：混在図面の計測（2026-10-21）

[条件・再現方法と判断](../performance/mixed-editor-quality.md)に従い、公開サンプル＋自作PNGの100／500／1000配置を本番buildのChromiumで計測する。読込、キー移動、Undo、50履歴、保存、画像URL解放を分け、実案件での保証とは区別する。遅延が再現した箇所だけを比較し、検証・Undo・画像原本の保持は変えない。

I5の初回結果: [生JSON・比較表・実画面](../performance/mixed-editor-quality.md)を保存した。100／500／1000配置の再読込中央値は約1.55→0.94秒／11.53→6.40秒／37.70→17.84秒。SVG文字計測の一時領域と座標変換だけを限定改善し、保存・原本・文字投影・URL解放を確認した。実装`8a7cf21`の[全体CI39540132164](https://github.com/tyaro/temp-scada/actions/runs/39540132164)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。初回の区切りを完了する。次のI5bはキー移動・Undoのドメイン／Svelte／レイアウトの内訳計測とし、この結果だけで差分Undoや大域cacheへ置き換えない。

<a id="independent-note-06"></a>

### I5b進捗：履歴復元の重複検証（2026-10-21）

[内訳・再現手順](../performance/mixed-editor-quality.md)に沿い、Nodeの混在fixture計測と本番ブラウザのキー別CDP記録を追加した。履歴復元候補をserialize経由で二重検証する経路だけを減らし、入口検証・revision上限・独立コピー・現在状態のsnapshot検証を保持する。Nodeの1000配置Undo中央値は60.4→42.6ms。本番3規模で保存・原本・文字投影・URL解放、単体1107件・関連ブラウザ9件・型・build・整形が成功した。変更後も1000配置のUndo約655ms・移動約697msで、ブラウザ全体の応答改善完了とは扱わない。実装`27f10b9`の[全体CI39545209042](https://github.com/tyaro/temp-scada/actions/runs/39545209042)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。差分Undo・大域cache・上流依存の変更はない。

I5bの次の区切りは残るScriptDurationのサンプリングprofile。Nodeとブラウザ時間を差し引かず、Svelte更新・canonical比較・snapshotの実call stackから限定改善を選ぶ。

<a id="independent-note-07"></a>

### I5c進捗：Project snapshotの監視境界（2026-10-21）

[profile・通常計測・交互比較](../performance/mixed-editor-quality.md)を根拠に、AppのProjectと確認待ちreplacementだけを`$state.raw`へ変更した。command・history・adoptで検証済みの独立候補を作りルート更新する契約を維持する。深い監視の費用を減らし、通常runの1000配置の移動中央値は約697→497ms、Undo約655→410msだった。一方、再読込には大きなばらつきがあり、通常runの増加を交互比較で一貫して再現したとは判断しない。読込非劣化や十分な大図面性能の保証ではない。保存・原本・文字投影・URL解放、単体1107件・関連ブラウザ17件・型・buildが成功した。実装`fa595d0`の[全体CI39548196580](https://github.com/tyaro/temp-scada/actions/runs/39548196580)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。検証・履歴・保存モデル・上流SDKの契約は変更しない。

<a id="independent-note-08"></a>

### I5d進捗：単一行Text計測の切分けと候補評価（2026-10-21）

[診断・寸法比較・通常benchmark・A/B/B/A](../performance/mixed-editor-quality.md)を保存した。残る図面側の単一行計測2,400回を隔離へ移す候補は400 Textの表示一致を満たしたが、交互比較の再読込平均は基準約18.4秒／候補約21.9秒で、改善を確認できなかった。一律置換は採用せず、アプリのTextPrimitiveは基準へ戻した。診断runnerと単一行fitの両テーマ288条件比較試験、再生できる候補patchを資産として残す。候補では関連ブラウザ35件・単体1107件・型・buildと保存／原本／資源解放が成功した。最終差分`94078be`の[全体CI39553076790](https://github.com/tyaro/temp-scada/actions/runs/39553076790)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。現行の保存契約・上流依存は不変で、I5dは評価の区切り。次はstyle／layout局所化の別候補を設計し、cacheや計測省略は先行しない。

<a id="independent-note-09"></a>

### I5e：style tree分離候補の評価（2026-10-21）

[寸法試験・交互比較・再現資産](../performance/mixed-editor-quality.md)を保存した。候補は30種類の文字関連ブラウザ条件を通過したが、1000配置再読込の交互比較平均は基準約21.5秒／候補約23.6秒で短縮を確認できず、採用しなかった。実行時コードは不変。最終基準でも寸法5件・単体1107件・通常buildが成功した。実装差分`f8bbdc9`の[全体CI39555810579](https://github.com/tyaro/temp-scada/actions/runs/39555810579)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。I5の限定改善・候補評価はここで一区切りとし、遅延は既知課題として残す。

<a id="independent-note-10"></a>

## I6：次の上流非依存機能

Astraのレビューと統合設計§9に基づき、[参照名一括置換の設計](../design/equipment/text-reference-replacement-design.md)を追加した。**I6a／I6b実装済み。I6aは全体CI成功、I6bはCI確認待ち**。全画面の直接数値TextのexternalNameを完全一致で置換し、差分確認・原子適用・Undo・入力保護を接続する。I6a（対象・差分・command）→I6b（既存参照一覧UI・受入）の順。Equipment／Symbol slotや実Hubのrenameは含めない。保存形式・上流SDK・認証方針は変えない。

<a id="independent-note-11"></a>

### I6aの進捗（2026-10-21）

[詳細仕様・受入](../design/equipment/text-reference-replacement-design.md)に沿って、全画面の完全一致で対象／差分／既存名使用先／拒否理由を算出する純粋処理とProject commandを追加した。候補上の全体検証・全件適用・1回のUndoを既存入口へ接続。snapshotの内容・revision・Project ID照合で古い差分を拒否する。追加単体14件・全単体1121件・型チェック成功。I6aは基盤の区切りであり、画面から利用できる置換機能の完成ではない。

次はI6b。既存のタグ参照一覧から置換フォームと全画面の差分確認へ接続し、workspace世代／画面切替／draft／IME・取消・検索独立・保存往復と両テーマの実画面を検証する。I6b完了までは機能提供済みと記載しない。保存形式・Banto／Industrial SDK・認証延期の方針は維持する。

I6aのローカル回帰検証では、既存タグ参照・割付・履歴のブラウザ7件、本番build、全体整形も成功した。新規置換UIの試験ではなく、既存機能の回帰確認として記録する。

<a id="independent-note-12"></a>

### I6bの進捗（2026-10-21）

タグ参照一覧へ置換フォーム・全画面の差分・明示適用・取消を接続した。[仕様と両テーマの実画面](../design/equipment/text-reference-replacement-design.md)を保存。追加ブラウザ6件・既存参照一覧2件、全単体1121件、型（エラー・警告0）・build成功。旧差分の拒否はドメインsnapshotに加え、UIのProject・workspace／画面／mode／定義の変更でも保護する。既存draft guardを使い、置換を自動適用せず明示確認を維持する。

I6aの`f783428`は[全体CI39558083032](https://github.com/tyaro/temp-scada/actions/runs/39558083032)成功。I6bは実装・ローカル検証済みで、Push後の全体CI成功確認を残す。I5工程表も限定改善・候補評価までの完了と残る遅延を明記し、初回計測だけの状態から更新した。次の機能範囲はI6全体CIの結果を確認してから選ぶ。

I6bの既存タグ割付・履歴の追加回帰5件も成功した（新規6件＋既存7件、計13件の異なるブラウザケース）。画面撮影用の両テーマ2件再実行も成功。

<a id="status-validation-archive"></a>

## 実装状況に残っていたR5〜幾何グループ期の検証記録

以下は当時の件数・測定結果。現在の検証は実装状況の「検証の範囲」を参照する。

R5a〜R5fで編集コマンド型・分類とProject／Symbol／Screen／Folder／Image／Objectのhandlerを分離した。最新のR5fは型チェック（エラー／警告なし）、TS全637件、全ブラウザ509件、Rust30件・Clippy・CLIサンプル3件、本番ビルド・全体整形が成功。全ブラウザは専用サーバー・2並列の一度の実行ですべて通過した。分類漏れ・誤分類と、分類後のhandler未実装を型エラーで検出することも一時変更で確認した。未知runtimeコマンドをProject／履歴を保って拒否する契約テスト1件を追加した。各区切りの詳細は[R5の記録](../engineering/maintenance-refactoring-plan.md#r5a-command-types)を参照する。最終差分のCIも成功し、R0〜R5の構造整理を完了した。[R6の性能計測と候補コピーの限定改善](../performance/editor-performance.md)を追加した。同じparserによる入力拒否を維持して重複を減らし、TS641件・関連ブラウザ30件・型・build・全体整形が成功。5,000配置の編集中央値は同環境の計測で約251→197ms、履歴付きは約311→250ms。小規模では揺れがあり、ブラウザ応答時間の保証や履歴のメモリ最適化完了を示すものではない。R6と次工程設計`9b19048`までの[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39341399005)も成功した。

全体CIは幾何グループのDesigner接続を含む`fdea3df`まで[成功を確認済み](https://github.com/tyaro/temp-scada/actions/runs/39348714448)。全ブラウザ521件と型・TS単体676件・ビルド・整形・Rust31件・Clippy・CLIサンプル検証を通過した。R4のローカル4並列での496件成功／13件失敗と、同一コードでの単独再確認13件成功、既存サーバーでの途中停止は[R4eの記録](../engineering/maintenance-refactoring-plan.md#r4e-actions)に保持する。

保存契約・画面配置・Undo単位は維持した。R4dの両テーマ・2画面幅の比較画像8枚は移動前後でpixel完全一致。R4eとR5a〜R5fは画面markup／CSSに変更なし。既存のJS bundle 500kB警告は継続する。

過去のプレビューfit測定の失敗と、テスト側のレイアウト待機修正は[R0の記録](../engineering/maintenance-refactoring-plan.md#refactoring-progress)を参照する。

<a id="status-independent-archive"></a>

## 実装状況のI1〜I5初期検証記録

以下は移動時点の原文。現在の完了段階は単体開発計画の工程表を参照する。

<a id="status-note-01"></a>

## 上流変更中のI1：cropの比率固定

[仕様・実画面](../design/images/image-crop-aspect-design.md)に従い、配置／背景の「縦横比を固定」と数値・ハンドルの連動を追加した。固定だけではProject・dirty・Undoを変えず、不正な文字列・1画素未満・IME・取消を保護する。比率はフォーム内だけに保持し、Project0.32.0・原本・SDK依存は不変。型エラー／警告なし・関連TS72件・操作ブラウザ13件と強化した再起動試験1件の再確認・既存crop18件・本番build・整形が成功した。実装コミット`316a12c`の[全体CI39457887476](https://github.com/tyaro/temp-scada/actions/runs/39457887476)も成功した。

<a id="status-note-02"></a>

## 上流変更中のI2：レイヤーの兄弟内挿入

[仕様・実画面](../design/editor/layer-relative-order-design.md)に従い、フォルダーの上下端・配置行の上下半分で前後挿入する。所属と描画順のモデルを分け、完全な一つのグループを維持する。単体67件・新規ブラウザ6件と強化後の確認・既存回帰のtrace保存競合の切り分けと再確認、型／buildを記録した。Project形式・SDK依存は不変。実装`e53a304`の[全体CI39462449843](https://github.com/tyaro/temp-scada/actions/runs/39462449843)が成功した。

<a id="status-note-03"></a>

## 上流変更中のI3：静的Textの折返し

[仕様・サンプル・実画面](../design/graphics/static-text-wrap-design.md)に沿い、TextStyleのwrap（未指定／none／word）と、原文を変えない計測付き折返しをProject0.33.0へ追加した。明示改行・空行・空白・書記素を保持し、動的表示は従来の一行を維持する。全TS1097件・Rust51件・Clippy・CLI4サンプル、新規ブラウザ4件と既存回帰26件の検証・時間上限超過の分離再確認を記録した。上流SDK・認証・正式Runtimeは変更していない。実装`858225d`の[全体CI39466367294](https://github.com/tyaro/temp-scada/actions/runs/39466367294)が成功した。I3a／I3bを完了した。

<a id="status-note-04"></a>

## 上流変更中のI4：単色塗り・枠線α一括編集

[仕様と実画面](../design/graphics/selection-paint-alpha-design.md)に沿い、矩形・楕円の既存単色塗り／枠線を独立に変更する一括フォームを追加した。混在・空欄保持・適用不可理由・全件検査・同値no-op・Undoと入力保護を確認した。全TS1104件、新規ブラウザ4件、既存回帰27件、型・buildが成功。Project0.33.0・上流依存は不変。修正`bf187f6`を含む[全体CI39535689050](https://github.com/tyaro/temp-scada/actions/runs/39535689050)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。I4を完了した。

<a id="status-note-05"></a>

## I5初回：混在図面の品質計測と読込の限定改善

[再現条件・比較表・実画面](../performance/mixed-editor-quality.md)に、画像・共有Symbol・折返しTextを含む100／500／1000配置の結果を記録した。SVG文字計測のprobeを一時領域へ隔離し、fontとSVG変換を維持する。1000配置の再読込中央値は約37.7→17.8秒。文字投影、保存内容、PNG原本と資源解放を確認した。全TS1104件・関連ブラウザ18件・型・build・整形が成功し、実装`8a7cf21`の[全体CI39540132164](https://github.com/tyaro/temp-scada/actions/runs/39540132164)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。Project0.33.0・上流依存は不変。キー操作・Undoの負荷は別の内訳計測へ進む。実案件やWindowsでの性能保証ではない。

<a id="status-note-06"></a>

### I5b進捗：履歴復元の重複検証（2026-10-21）

[内訳・再現手順](../performance/mixed-editor-quality.md)に沿い、Nodeの混在fixture計測と本番ブラウザのキー別CDP記録を追加した。履歴復元候補をserialize経由で二重検証する経路だけを減らし、入口検証・revision上限・独立コピー・現在状態のsnapshot検証を保持する。Nodeの1000配置Undo中央値は60.4→42.6ms。本番3規模で保存・原本・文字投影・URL解放、単体1107件・関連ブラウザ9件・型・build・整形が成功した。変更後も1000配置のUndo約655ms・移動約697msで、ブラウザ全体の応答改善完了とは扱わない。実装`27f10b9`の[全体CI39545209042](https://github.com/tyaro/temp-scada/actions/runs/39545209042)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。差分Undo・大域cache・上流依存の変更はない。

I5bの次の区切りは残るScriptDurationのサンプリングprofile。Nodeとブラウザ時間を差し引かず、Svelte更新・canonical比較・snapshotの実call stackから限定改善を選ぶ。

<a id="status-note-07"></a>

### I5c進捗：Project snapshotの監視境界（2026-10-21）

[profile・通常計測・交互比較](../performance/mixed-editor-quality.md)を根拠に、AppのProjectと確認待ちreplacementだけを`$state.raw`へ変更した。command・history・adoptで検証済みの独立候補を作りルート更新する契約を維持する。深い監視の費用を減らし、通常runの1000配置の移動中央値は約697→497ms、Undo約655→410msだった。一方、再読込には大きなばらつきがあり、通常runの増加を交互比較で一貫して再現したとは判断しない。読込非劣化や十分な大図面性能の保証ではない。保存・原本・文字投影・URL解放、単体1107件・関連ブラウザ17件・型・buildが成功した。実装`fa595d0`の[全体CI39548196580](https://github.com/tyaro/temp-scada/actions/runs/39548196580)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。検証・履歴・保存モデル・上流SDKの契約は変更しない。

<a id="status-note-08"></a>

### I5d進捗：単一行Text計測の切分けと候補評価（2026-10-21）

[診断・寸法比較・通常benchmark・A/B/B/A](../performance/mixed-editor-quality.md)を保存した。残る図面側の単一行計測2,400回を隔離へ移す候補は400 Textの表示一致を満たしたが、交互比較の再読込平均は基準約18.4秒／候補約21.9秒で、改善を確認できなかった。一律置換は採用せず、アプリのTextPrimitiveは基準へ戻した。診断runnerと単一行fitの両テーマ288条件比較試験、再生できる候補patchを資産として残す。候補では関連ブラウザ35件・単体1107件・型・buildと保存／原本／資源解放が成功した。最終差分`94078be`の[全体CI39553076790](https://github.com/tyaro/temp-scada/actions/runs/39553076790)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。現行の保存契約・上流依存は不変で、I5dは評価の区切り。次はstyle／layout局所化の別候補を設計し、cacheや計測省略は先行しない。

## I7a：Symbol内画像へ向けた資産参照の先行基盤（2026-10-21）

[段階設計](../design/images/symbol-image-design.md)に従い、TS／Rustの全所有者の画像参照集計と、clipboardの到達したSymbol内の依存収集を追加した。schema0.33.0・Symbol内画像の公開拒否・描画・配色・paste再配線は変更していない。追加TS8件、全TS1129件・Rust52件・Clippy・CLI3サンプル・関連ブラウザ12件・型・build・整形がローカル成功。新しい画面機能の完成とは扱わず、公開に必要な保存・貼付・描画・作成UIを後続へ分けた。全体CIはPush後の確認待ち。

## I7b：Symbol内画像の保存・表示・原本付きコピー（2026-10-21）

Project0.34.0のschema・TS／Rust・現行サンプルを揃え、Symbol内Imageを受理し、未配置定義の原本保持と実取込する定義の画像ID再配線を接続した。[採用範囲・実画面・原本同梱サンプル](../design/images/symbol-image-design.md)を保存。子の順序・原色・親の合成後opacity／colorAlphaを維持し、各描画入口・thumbnailへ画像Mapを渡した。定義内への取込・画像編集UIはI7cへ分離し、未対応の操作は無効化した。

TS全1137件＋追加再利用ケースを含む関連9件（計1138ケース）、Rust全53件、型・Clippy・CLI4サンプル・build・整形、ブラウザ新規6件＋既存24件をローカル確認。既存24件の初回1件timeoutと、併走終了後の同一コードでの単独成功も仕様に記録した。I7aの`2cbc930`は全体CI39563806934成功、I7bの全体CIはPush後の確認待ち。新旧形式のmigrationは追加していない。

## I7c：Symbol定義内の画像取込・編集（2026-10-21）

定義編集でも画像のファイル配置・OS貼付・原本付きコピー／切取／貼付・fit／crop・差替えを使えるようにした。背景専用の拒否とSymbol入れ子等の制限は維持し、既存controllerの所有者ID／generation／epoch、フォームの対象照合・draft／IME・Undoと原本Storeを共用する。[仕様・実画面・受入記録](../design/images/symbol-image-design.md#i7c定義内の取込編集ui2026-10-21)。

TS全1,142件、ブラウザ新規6件＋既存40件（計46ケース）、型エラー／警告0、本番build・整形・リンク確認が成功。遅延処理のtest mock復元と旧拒否期待の修正は仕様の検証記録に残した。保存版0.34.0・Rust／schema・固定依存は維持。I7bの`969a0c4`は[全体CI39568399640](https://github.com/tyaro/temp-scada/actions/runs/39568399640)で全job成功、今回の全体CIはPush後に確認する。

## I8a：接続口・配管追従の初回設計と幾何基盤（2026-10-21）

[I8の段階設計](../design/editor/connection-follow-design.md)を追加し、同一画面のSymbol配置枠5anchor、Polyline両端の同時更新とpivot補正、中間点・自由端点のworld座標保持を純粋関数へ分離した。Astraレビューで大座標の丸めによる保持誤差を指摘され、全頂点の事後照合・精度不足拒否を追加した。再レビューの必須修正なし。

新規21ケースを含むTS全1,163件、型エラー／警告0、本番build・整形・文書リンク、既存回転操作の関連ブラウザ13件が成功。保存版0.34.0・Rust／schema・UIは変更しておらず、接続操作の提供完了ではない。I8bの保存・参照整合性／全編集／clipboard、I8cの操作UIを後続へ分ける。I7cの`313b806`は全体CI39570702994成功。今回の全体CIはPush後の確認待ち。

## I8b：接続の保存・編集追従・複製とclipboard（2026-10-21）

Project0.35.0へ進め、同一画面のSymbol配置枠を参照するPolyline接続をTS／Rust／schema・現行サンプルへ追加した。保存pointsを補修せず検証し、候補finishとdrag途中で同じ幾何を解決する。削除／cutの参照保護・配管lock・group制限、片端の明示接続／解除command、各複製とclipboardの集合内再配線・集合外detachを追加。[仕様・サンプル・検証](../design/editor/connection-follow-design.md)。接続作成UIはI8cに残した。

Astra指摘の角度計算の順序を揃え、大座標の共通ケースでserde_json既定読込の1ULP損失も再現した。同じ数値を保つ`float_roundtrip` featureを既存依存で有効にして受入・Rustの保存往復を確認。許容誤差・座標上限・SDK revは変更していない。

TS全1,201件・Rust全54件・型エラー／警告0・Clippy／rustfmt・CLI5サンプル・build・整形・リンク、ブラウザ新規4件＋既存47件（計51ケース）がローカル成功。共通25保存ケース・依存画面を含む13command／copyケースを確認。I8aの`3894f4c`は全体CI39572973873成功、今回の全体CIはPush後の確認待ち。0.34.0からの自動移行は追加しない。

## I8c：配管の接続・解除UI（2026-10-21）

Inspectorに始点／終点のSymbol配置・anchorを明示適用するフォームを追加した。接続中状態・非表示候補・lock／group／候補なしの理由を示し、Symbol側には接続中の配管・端点を表示する。候補と状態には配置順を併記し、表示名ではなく配置IDを保存する。[仕様・実画面](../design/editor/connection-follow-design.md#i8cinspectorでの接続解除2026-10-21)。

Astraの指摘を反映し、IME状態をcommand構築の事前検証まで伝達することで、他のdirtyフォームだけ先に適用されることを防いだ。TS全1,207件（新規フォーム6件）・型エラー／警告0・build・整形・リンク、新規ブラウザ7件と既存の接続／数値入力／回転27件が成功。新しい試験の初回欄名誤指定と修正は設計書に記録した。I8bの`7faff97`は全体CI39576110879成功。保存版0.35.0・Rust／schema・上流依存は変更しない。全体CIはPush後に確認する。

I8cの`eef69fd`は[全体CI39578127673](https://github.com/tyaro/temp-scada/actions/runs/39578127673)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。I8a〜cの採用した初回範囲を完了とし、マウス吸着・任意port・routingと上流依存の保留項目は残す。

## I5f／I5g：現行大図面の再計測と保持履歴の資産索引（2026-10-21）

I8後のProject0.35.0を再計測し、画像Mapの再生成抑制候補は、移動／Undoの改善を示さず基準へ戻した。patch・比較configと生JSONを残す。次にCPU診断で反復parseの費用を確認し、Appインスタンス専用・現在保持するpast／futureだけのsnapshot→資産hash索引を追加した。[測定・採否・限界](../performance/mixed-editor-quality.md#history-asset-index)。

1,000配置の交互比較で50履歴移動中央値は約414→350ms、別の通常runは478→348ms。短履歴移動と再読込は交互比較で悪化しており、全般改善・読込非劣化は主張しない。50履歴を事前投入した9操作のCPU samplingで、資産集計inclusiveは移動925→29ms、Undo1007→33ms。GC後ヒープの差は約4.4KB。全3規模で保存Project・PNG原本・URLと一時DOMの解放、1,000配置の文字投影一致を確認した。検証・JSON snapshot・Undo単位・Storeのpin／lease・上流依存は不変。

Astraの安全性／採用レビューは必須修正なし。TS全1,214件、型エラー／警告0、関連ブラウザ40件、本番build・整形・リンクが成功した。実原本のRedo破棄と50履歴上限・同一package再読込のURL更新を新規回帰で確認。I5fの候補sourceとbuildの再生一致も確認した。実装`01d5df0`は[全体CI39589758815](https://github.com/tyaro/temp-scada/actions/runs/39589758815)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。

## Bantoへの追加還元候補の整理（2026-10-21）

[還元候補と採用境界](../reviews/banto-contribution-candidates.md)を追加。上流main `ac571ebf`のdraft／TreeView公開APIを照合し、複数フォームの事前検証・画像寿命回帰・既存TreeViewへの追加要件・性能診断recipeを優先順に分けた。#432〜#438のClosedとdraft／画像Storeのmergeを当初引渡し記録へ追記した。現在の独自ツリーと、上流に既存の`@banto/tree-svelte`を区別する。

文書整形・ローカルリンク・差分の確認のみ。追加Issue／追補の投稿・Banto依存更新・アプリの移行やテスト再実行は行っていない。

## 保存・参照検証・編集履歴の横断調査（2026-10-21）

[Hub／ChronoGazerとの比較](../reviews/cross-app-document-history-research.md)を追加。Industrial `46c283d8`とBanto `ac571ebf`の公開ソース・試験を静的確認し、取込計画・ローカル編集履歴・参照診断を共通化候補へ再分類した。Hubの削除取消は送信前の遅延取消、ChronoGazerのbackupは既存Bantoサービスであり、SCADAのsnapshot Undoとの契約差を記録した。原子的file保存はSCADAの実装済み資産ではない。

文書整形・ローカルリンク・固定参照先の存在・差分を確認。上流テスト再実行・アプリ実装・Issue投稿・依存更新は行っていない。

## 横断共通化の親Issue起票（2026-10-21）

Industrial [#762](https://github.com/tyaro/banto-industrial/issues/762)を起票。汎用処理はBanto、tag／構成／runtimeの契約はIndustrial、schemaと固有操作は各アプリとする方針を記載し、SCADAの履歴・資産索引・package検査・ブラウザ回帰の固定版リンクを引き渡した。最小fixtureによる比較後にBantoの個別案件へ分ける。既存Issue一覧を確認し、Bantoの#432／#435／#436／#438を関連付けた。

Issue本文を作成結果と照合し、文書整形・リンク・差分を確認。アプリ実装・依存更新は行っていない。

## I5h：大図面の読込診断（2026-10-21）

[読込・再読込の計測](../performance/mixed-editor-quality.md#load-diagnostics-i5h)を追加。通常100／500／1,000配置と別CPU採取を行い、driverのラベル検索負荷と、アプリの文字寸法・font ready取得を切り分けた。driver検索を絞っただけでは全体短縮を確認できず、アプリ改善は未採用。JSON検証の省略やcacheは導入しない。

7runで文字投影・4画像原本のSHA／bytes、再読込時の旧URL解放と一時host解放、pageerrorなしを確認。runner2本の構文・整形、source map既知fixture、文書リンク・差分を確認した。raw report・CPU集計・source／buildのSHAを保存。アプリ／Rust／schema／依存は変更せず、全体試験の再実行や性能改善完了とは扱わない。

## 正常pause後の計画適用（H5c2b、2026-11-03）

PR #47／#48をworkへ統合（6c26ea6）し、統合後の全体CI成功を確認した。[Astra主設計](../design/runtime/historian-recording-supervisor.md)のc2bとして、正常join済みHostでの一回mapping/apply、元run/操作token照合、共有writer枠、成功recordの有限保持、native失敗後の回復要求を追加した。通常成功pathでHostを作り直さず、mappingとapplyを別commitとして保持する。単一supervisor／fresh SDK解決の調整・製品接続はc2c以降である。

新規runtime単体12件・mockHub統合3件を含むRust workspace487件、Clippy／rustfmt、既存H1／desired契約のChromium8件、全体Prettier・文書リンクが成功した。native既存試験でactual FULL／rollback拒否を回帰し、Hostでは制御workerによるI/O・応答喪失・panic・latecancelと所有保持を確認した。Astra最終レビューに必須修正はない。全体CIはwork向けReady for Review PRで確認する。

## 単一supervisorの候補検査・明示停止・適用（H5c2c1、2026-11-03）

PR #49をworkへ統合（2f10622）し、Astra主設計の[H5c2c1](../design/runtime/historian-recording-supervisor.md)を実装した。初期化時の同store/reader所有を構造で保ち、一つの検査workerがrecordingと並行する。元run/sessionとowned intentを保存し、候補成功後も自動停止せず、明示pause/join後に同じ要求をc2bへ一度だけ渡す。fresh解決・回復snapshotの統合はc2c2へ分けた。

新規runtime単体15件・mockHub統合3件を含むRust workspace505件、Clippy／rustfmt、既存H1／desired契約のChromium8件、全体Prettier・文書リンクが成功した。Astraの最終read-onlyレビューに必須修正はない。元control・2lease・取消安全性・reader障害時の停止回収、Replay/errorでの録画継続、自然完了、候補の一回実行、caller-confirmed再録画とraw/minmaxを確認した。全体CIはwork向けReady for Review PRで確認する。

## 同snapshotの復旧診断と明示再開（H5c2c2、2026-11-03）

PR #50をworkへ統合（de1363c）し、Astra主設計の[c2c2](../design/runtime/historian-recording-supervisor.md)を実装した。plan/activation/recoveryを一つのread snapshotで照会し、既存reader一枠のinspectionと、caller提供coherent SDK解決に固定した明示resumeを追加した。診断で異常latchを解除せず、旧sessionやpinを再装着しない。複合照会の768行上限は、異なる8member群・32 originsで256行不足を再現した上で採用した。

新規native7件・SDK解決4件・runtime単体10件・mockHub統合3件を含むRust workspace529件、既存H1／desired契約のChromium8件、全体Prettier・変更文書のローカルリンク768件を確認した。Clippyの未使用import／mutを除去し、warnings拒否とrustfmtも成功した。Astraの最終レビューに必須修正はない。caller提供snapshotの値を記録せず、新SDK ownerからの新値だけを保存する。全体CIはwork向けReady for Review PRで確認する。

## Project記録計画の段階設計（H5d、2026-11-03）

PR #51をworkへ統合（565fc44）し、Astra主設計の[H5d詳細設計](../design/runtime/historian-recording-project.md)を採用した。Projectの単一optional desired保存、原子的なローカル編集、管理状態読取、明示管理操作をd1〜d4へ分ける。Project保存・applied・RunningとUI／recorderの寿命を分離し、Undoや別Projectによるimmutable版競合を隠さない。

今回は設計文書だけで、Project0.36.0・DB7・H1・SDK／Banto・依存・通常Appを変更していない。次はd1でProject0.37.0とTS／Rust／schema／サンプルの保存契約を揃える。

文書整形・変更文書のローカルリンクと差分を確認した。Astra最終レビューのd4範囲表記を揃え、初回は既存runの明示applyまで、再開とinitialIdle bootstrapは後続とした。コード変更を含まないためローカルの全体試験は再実行せず、Ready for Review PRの全体CIを確認する。

## Project記録希望設定の保存（H5d1、2026-11-03）

PR #52をworkへ統合（7384f31）し、[Astra設計](../design/runtime/historian-recording-project.md)のd1を実装した。Project0.37.0へoptional単一recordingPlanとH5a共通検証を導入し、TS／Rust／schema／サンプル／packageと既存legacy変換出力の版を揃えた。未設定・null・disabledを区別し、タグ名・member順を保持する。図形編集ではdesired版を変えず、部分clipboardには設定を同伴させない。

独立139ケースとProject16ケースを共通受入へ追加した。画像同梱サンプルはmanifest版・checksumだけを更新し、他entry bytesを保持した。編集UI・管理service・Historian運転への接続はd2以降で、DB7／H1／固定SDK・Banto依存を維持する。

Rust workspace531件（新規2）、TS1,934件（新規156）、関連Chromium25件（新規3）、型検査0error／0warning・build・Clippy／rustfmtが成功した。Astraの最終実装レビューに重大な指摘はない。全体Prettier・文書リンクを確認し、Ready for Review PRの全体CIを確認する。

## 記録希望設定の編集（H5d2、2026-11-03）

PR #53をworkへ統合（ccffa46）し、Astraの[H5d2](../design/runtime/historian-recording-project.md)に沿って単一記録希望設定の編集Modalと原子的なsave/removeを実装した。同じ計画IDの意味変更だけに増版を要求し、表示順だけの変更や完全no-op、Undoでの旧desired版復元を区別する。元全文とProject owner/requestの照合で古い編集を拒否し、raw数値・無操作の外部名・未保存入力を保持する。

今回もProject0.37.0／DB7／H1／固定SDK・Banto・依存を維持する。保存・無効化・除去を実運転へ接続せず、次はd3の管理表示契約を詳細化する。

TS全1,961件（新規27）・型検査0error／0warning・build、関連Chromium31件（新規7）が成功した。Astra最終実装レビューに必須修正はない。既存Rust実装・schemaは変更せず、全体CIで回帰する。

追加のfocus試験で保存後の復帰漏れを検出し、Modalの論理資格と保持view一枠を分離してBantoの開閉遷移を通すよう修正した。新規7件を再受入し、sidebarのopenerへの復帰も確認した。Astraの修正レビューにも必須所見はない。

## 記録管理状態の読取契約設計（H5d3、2026-11-03）

PR #54をworkへ統合（d003e90）し、Astra主設計の[H5d3詳細契約](../design/runtime/historian-recording-management.md)を採用した。Project対象宣言・DBの同snapshot状態・別時点のHost／SDK観測、要求照合・有限なJSON予算・エラーと非同期所有を分離する。まず共通検証とfixture、その後controller／管理表示を実装する。

今回は設計文書のみで、Project0.37.0／DB7／H1／固定SDK・Banto・依存・通常Appを変更していない。管理操作はd4以降、実接続・製品transport／認証の保留を維持する。

Astra主設計とrootのnative照合で、旧版activationのterminal/commit順、初期snapshotの全null、Project版の下限を修正した。7文書の最終整合レビューに必須所見はない。整形・変更文書リンクと差分を確認した。コード変更のない設計区切りのためローカル全体試験は再実行せず、Ready for Review PRの全体CIを確認する。
