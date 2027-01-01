# 現在の実装状況

## 画面のひな形（#536）

[設計](../design/editor/screen-template.md)の T1a（保存の形・展開・検査）と T1b（運転表示・読取りへの組込み）まで。画面の任意の欄 `template`（文字の引数の宣言と、表の行）を保存でき、Rust（`Project::from_json`）と TypeScript（`parseProject`・`expandProject`）が同じ展開の結果を作る。Rust の読取りのタグの一覧と書込みの照合は展開後の画面を使う。見本は [examples/screen-template.project.json](../../examples/screen-template.project.json)。ひな形に置いた機器（機器を指す Symbol 配置・表のセルの `equipmentSlot`）は、行の `equipment` でその行の機器に替わる（T2）。すべての行の対応か、`sharedEquipment` での共通の明示が無い機器、行どうしで重なる機器があると Project を読み込まない（行のページの書込みが代表の機器へ向かないようにする境界）。展開後の画面が 100 枚を超えるときは、行を複製する前に拒否する。

運転表示（Designer から開くもの・デスクトップの Runtime・ブラウザ運転端末・埋め込み）は、表の行ごとのページを出し、画面切替ボタンで移れる。読取りの値は、展開後のタグの名前で host と照らす。ブラウザ検証は `e2e/screen-template.spec.ts`（3 行で 3 ページ、1 行足すと 4 ページ）。実 Hub の値での表示と、デスクトップの Runtime・ブラウザ運転端末の実機は未確認。

Designer では、画面の右クリックの「ひな形にする」「普通の画面に戻す」と、キャンバスの下の「ひな形の表」で編集できる（T1c）。引数の追加・名前の変更・削除、行の追加・複製・並べ替え・削除、値と訳の入力は、すべて取り消しの対象の編集コマンド。画面切替ボタンの行き先・運転表示の枠・画面の埋め込みでは、ひな形の代わりに行のページを選ぶ。使われている行・画面の削除は、使用先を示して断る。ブラウザ検証は `e2e/screen-template-edit.spec.ts`。

キャンバスの上の「表示する行」か、画面の一覧でひな形の下に並ぶページを選ぶと、キャンバスと表示プレビューがその行の値を出す（既定は `{名前}` のまま）。編集の対象は常にひな形。タグ・文言・画面名の入力欄の下に、その行での結果と書き間違いを出す。

ひな形の表では、行ごとの機器を列で選び、全ページで共通の機器を指定できる（T2）。行を足す・複製するときは、行の機器を選んでから足す。

ひな形の表は CSV に書き出し、取り込める（T3）。取り込みは `id` の合う行を変え、`id` の無い行を足し、行は消さない。確定の前に、足す行・変わる行の数と問題を示す。

外部のアプリは、ひな形をページに置き換えた画面の一覧を、`scada-model screens` か埋め込みの `onScreens` で読める（T3）。

「タグ参照」のパネルは、ひな形の値を埋めた後のタグ名を Hub のタグ一覧と照合し、一覧に無い・型が合わない名前を、ページと部品を添えて示す（T3）。普通の画面の部品も対象。

「表示する行」で行を選び、部品を選んで「選んだ部品をこのページで隠す」を押すと、そのページだけから部品を取り除く（T4）。隠した部品はタグも読まない。一覧から出し直せる。

ひな形の画面切替ボタンは、行き先に「次のページ」「前のページ」（表の隣の行）を選べる（T4）。

ひな形のページと普通の画面を並べる部品[画面の一覧](../design/graphics/page-list.md)を、Designer で追加・設定できる（T4）。

## 警報の定義の CSV（#480 の追記）

作業タブ「警報の定義」から、警報の定義を CSV に書き出し、取り込める（[設計](../design/runtime/alarm-csv.md)）。取り込みの前に、足す・変わる警報と欄の前後の値を示し、誤りは行番号と理由で示して何も取り込まない。CSV に無い警報は残す。区分（エリア・工程など）と一覧・履歴の絞り込みは、Project の保存の形と警報サーバーへの送り方まで実装した（[設計](../design/runtime/alarm-labels.md) L3）。作業タブ「警報の定義」の「種別・表・区分」で項目を作り、警報の詳細で選べる。警報の定義の一覧はこの 2 つで絞れ、CSV にも列が付く。ACK 不要（無音）の種別は、最新の警報の帯と件数に出さないようにできる（ブラウザの運転端末の画面の帯も同じ）。アラーム一覧の窓では、作った表がタブになり、種別と区分で絞れる。見えていない未確認の警報は件数を出し、押すとすべて見られる。種別・表・区分の名前には訳を付けられ、一覧は運転の言語で出す（区分の値は訳さない）。画面に置く「今出ている警報」と「警報の履歴」の一覧も、出す表を 1 つ選べる（ブラウザの運転端末も同じ。種別が分からなければ、分けずに全部を出して知らせる）。対応する警報サーバーは banto-industrial `v0.3.0-alpha.12` からで、本物では確認していない。

## 工程図の埋め込みと搬送区画（#606・#608）

同じ HTTPS オリジンの登録済みブラウザ端末で、個人ログイン後に工程図を表示できる。搬送区画の先行実装では、[150 区画の Project](../../examples/conveyor.project.json) と合成の在席・積載・状態配列を使い、着荷の入れ替わりで選択を解除する。実 Hub の入力名、配列の型、採取と積載の識別項目は LEAPS 側との確認待ち。使用方法は [LEAPS 連携設計](../design/runtime/leaps-operator-embed.md) に記載。

## 確定履歴の日別転記（industrial #1209）

`scada-host` の任意 feature `committed-day` を有効にした呼出元は、`RecordingRuntime::stage_committed_day` に保存先、正本 ID、セッション、日付と UTC オフセット、対応表版、所有者世代を指定できる。対象は指定セッションの固定メンバー全員。正本を読み取り専用で開き、一つの SQLite トランザクションで確定上限と転記・照合に必要なデータを取得する。転記は正規化された観測・欠測行を、期待値は開始時のメンバーと確定時のペイロードを使う。日をまたぐ欠測は日界で切り、系列ごとに展開する。

未公開の新規ディレクトリに指定日の 001 を作り、実績行・付随記録・検索対象ファイルの照合と再読が成功した場合に限り、そのディレクトリを返す。失敗時に残った領域は再利用しない。この段階は固定 UTC オフセットでのセッション単位の照合までで、全系列の coverage は保守的に不明とする。通常の Host 起動はこの機能を使用しない。

同じ feature の Host API `seal_committed_day` は、指定日の全区間を対象計画の終了済みセッションが連続して覆い、各系列の周期区間に観測または明示欠測がある場合に日を締める。終了前、時刻不明、セッションの重複や空白、保持処理と交差する日は保留する。準備後に変更された正本は WAL の読取断面で再照合する。同じ Host の Recorder はその間も稼働中のセッションへ追記できる。公開・再開の最終確認では所有者の切替ロックの下で短く書込みを予約し、再照合中の保持処理・外部変更・所有者交代があれば保留する。正本から実開始時刻と翌日0時で切った終了時刻をセッション順に取得し、当日の採取予定が0件のメンバーも保持する。セッション開始時の適用記録と対応表を照合し、計画版・対応表版が変わる境界で区間を分ける。境界時刻の観測は後続区間に属する。単一区間では `verify_sealed_day_with_windows` が返す `DaySeal`、確定上限、順序付き対応表と列構成の形式版、公開ディレクトリを日別の `published.json` で一緒に切り替える。複数区間では版ごとの列構成で `parts/part-00000000` 以降に転記し、全区間の独立期待値を `verify_sealed_parts` で照合してから日単位で公開する。再開時は単一区間の `reopen_sealed_day_with_windows`、複数区間の `reopen_sealed_parts` で正本と公開時の列構成を再照合する。`published_committed_day` は現在の所有者と計画を指定して、同じ日を SQLite 正本から再構成する。配置・ストア・計画・対応表と日界を含む全件が公開ファイルに一致し、世代内の記録が公開ポインタと一致した場合、その日の公開先を保護する読取リースと再開位置を返す。再開直前にも正本・公開ポインタ・ディスク上の所有者世代を確認する。所有者の交代後と、DaySeal のない旧形式からの移行時には再度日締めが必要。

記録の書込エラーで停止した worker は、同じ記録時計で停止後の時刻を確認する。join 時に SQLite 正本へ保存できた場合、日締めは確定連番・時刻・所有権終了と直後のセッションの開始を照合する。停止後の時刻が対象日より前で、次の記録が日界までに再開していれば、その日の通常の全件照合へ進む。停止当日、時計の逆行、証拠を保存できなかった場合や旧版の中断は保留する。[記録停止からの復旧試験](../performance/host-committed-day-load.md)

明示の日締めは `committed-days/writer.lock` を取得してから正本を読み、公開切替の完了まで保持する。同じ置き場で別の日を締める場合も、競合した書き手は待機せずに戻る。強制終了で OS が排他を解いた後は、従来の公開ポインタから再開できる。作成中や公開に至らなかった世代は残す。

### 公開世代の読取と整理

`seal_committed_day` と `published_committed_day` は公開世代の `GenerationLease` を返す。呼出元は最後の読取が終わるまでリースを保持して `path()` を使う。同じ世代を複数プロセスから同時に読める。プロセスの終了時は OS がリースを解放する。

自動日締めを設定したデスクトップは起動時とその後1時間ごとに、設定した Project・計画・ストア・時差・初日の範囲で派生ファイルを点検する。公開を切り替えた後、直前まで公開していた世代と退役時刻を記録する。整理時に同じプロセスの単調時計で確認した経過時間を保存する。退役時刻からの壁時計の差と、確認済みの経過時間がともに24時間に達した世代を削除対象とする。停止中や別プロセスへの引き継ぎ中の時間は加算せず、再起動後は保存済みの経過時間から計測を続ける。現公開と直前の正常公開は保持し、両方の公開記録と日別ファイルのハッシュを確認してから整理する。読取中、書き手と競合中、退役時刻不明、旧形式で照合材料が足りない場合は保留する。日別ファイル以外の未知の内容も残す。

削除対象の世代と退役記録を保存し、世代ディレクトリを整理用の名前へ変更してから、既知のファイルを個別に削除する。途中終了後は退役記録と削除の記録が一致する場合に限り続ける。SQLite 正本・公開ポインタ・再開位置は整理の対象外。

### 日締めの自動実行

デスクトップを Cargo feature `committed-day` 付きでビルドし、起動時の環境変数 `SCADA_COMMITTED_DAY_SCHEDULE` に次の形式の JSON を設定すると有効になる。ID は対象 Project と適用する記録計画の ID に置き換える。

```json
{
  "projectId": "project-1",
  "planId": "plan-1",
  "firstDay": "20261201",
  "utcOffsetMinutes": 540
}
```

`firstDay` は最初に点検する現地日、時差は固定で −840〜840 分。未設定時は自動処理を起動せず、不正な設定は起動ログに記録する。記録の開始・所有者の設定には従来の操作を使う。対象の所有者・計画が揃うまで日締めは保留する。

起動時は初日から昨日まで順に点検し、稼働中は現地の日界を過ぎた日を追加する。公開済みなら正本と照合する。未公開で締められる日は所有者を再確認して公開する。証拠不足、競合、旧所有者の公開、正本不一致は日付と理由をログに残し、他の日の点検を続ける。対象Projectの所有者・計画が未準備なら走査位置を維持し、1分後に準備状況を確認する。書き手ロック・SQLite のロック競合は1分後、それ以外の保留は24時間後から再点検し、保留日の再試行は全体で毎分1件に制限する。翌日の収集中に正本が更新された場合は、公開・再開の直前に対象日の証拠とセッション区間を再照合する。既存公開の差し替えが必要な場合は原因を確認して明示の日締めを使う。再起動時は公開ポインタから再照合する。終了要求後は新しい日の処理を止め、進行中の点検を待って記録を停止する。

## ブラウザ運転端末の値配信（#610）

ブラウザは登録済みセッションで SSE の全量と差分を取得する。既定の採取周期は 200 ms。server プロセスの環境変数 `SCADA_BROWSER_SAMPLE_MS` で 50〜5000 ms の範囲に設定できる。購読の初回失敗・切断・8 秒間イベント未受信の場合には、既存の 5 秒ポーリングを利用する。両経路とも取得に失敗すると工程図と操作を閉じ、端末の照合をやり直す。実 Hub・別端末での負荷と遅延の計測は未実施。

[#607 の多言語対応](../design/runtime/project-localization.md) の L1 の初回実装では、運転表示の共通バーと全画面ボタンを日英辞書で切り替えられる。画面・機器の小窓を開く選択画面も、検索欄、候補がない場合の案内、操作ボタンを選択言語で表示する。初期表示は日本語。Editor の運転表示確認は一時的な言語選択とし、Project の原文は変更しない。Project 0.38.0 では画面設定で画面名の訳を編集でき、運転表示は選択言語の訳を使い、省略時は原文を表示する。旧 0.37.0 と対応する 0.1.0 の初回保存は別名保存になる。Text と面図形の静的な文言、機器・機器種別の表示名にも訳を入力でき、運転表示で切り替えられる。画面の Text・図形内の文字・機器種別の状態表では、値・ビットに対応する各行と「該当なし」の訳を編集できる。運転表示は選択言語の訳がある行だけ文言を切り替える。Text・図形内の文字・表のタグ結合セル・機器種別の bool スロットでは、true／false の訳を別々に編集・保存できる。運転表示は各値に対応する訳を使い、省略時は原文を表示する。タグ値・機器コードは翻訳の対象外。運転画面で選んだ言語は端末の標準として保存し、次に開いたときに戻す（デスクトップは PC の利用者ごと、ブラウザは接続先と登録端末ごと。埋め込みでは保存しない）。ログイン中の利用者は、保存先を「自分用に保存」にすると個人の言語を保存できる。共通認証の利用者は本体に保存し、デスクトップとブラウザ運転端末のどの端末でも同じ言語になる。個別アカウントはその PC に保存する。警報の名前とメッセージの訳も入力でき、適用すると「現在」の一覧と帯に出る（[設計](../design/runtime/alarm-translation.md)。履歴は原文）。デスクトップの Runtime の上端は、Hub・読取・server・札・自動・記録・書込み・認証の状態と、起動時の案内を選んだ言語で出す。上端の警報の状態と、運転表示の警報の帯・小札・数値の色に添える状態の文も選んだ言語で出す（帯と小札はブラウザ運転端末も）。運転表示と Runtime から開いたアラーム一覧の窓も、見出し・操作・状態・案内・結果を選んだ言語で出す。上端から開くほかの窓の中、ブラウザ端末の警報のページは日本語のまま。

Project の保存時の版を `scada-model manifest` で JSON と画像同梱パッケージから照会できる。0.37.0 と 0.1.0 の Project は `scada-model convert` で 0.38.0 の別ファイルへ移せ、変わったところの一覧が出る。正式リリースの互換開始版は 0.38.0。[互換方針と CLI の契約](../design/editor/project-compatibility.md)。

警報定義で [ACK の要否、ブザー停止での自動 ACK、自動復旧](../design/runtime/alarm-stage3-design.md#6-ack-とブザー停止) を選べる。消音時の自動 ACK は既定で無効。Runtime と Editor の一覧・画面ボタンで同じ設定を使う。

2026-12-13 I8ap で上流の端末別許可から変更。共通認証に参加した Runtime はサーバー機と有効な登録クライアント全台で、未ログインでも端末名を残して 1 回で ACK できる。[I8aq](i8-service-acceptance.md) で新版の VM と MSI-A13 の双方向の個別消音、復帰後の未ログイン ACK、端末名の履歴照合に合格。[ブラウザ運転端末](../design/runtime/access-policy.md) は本体 Editor のログイン方式の保存と HTTPS の [登録画面と端末セッション](../design/runtime/scada-server-terminal-connection.md#6-ブラウザの端末の違い) を実装。既定は個人ログインで、承認済みブラウザのログインなし全運転操作も選べる。ブラウザで共通認証による個人ログイン、権限表示、Hub の接続状態と警報サーバーの現在警報の閲覧まで実装。本体 Runtime の工程図と Faceplate を ReadOnly でも閲覧できる。機器操作と警報 ACK は別々に認可する。操作可能な場合は Faceplate からの単体操作・設定値変更と機器操作履歴の照会、ACK 可能な場合は監視一覧からの個別 ACK に対応。ACK 履歴は ReadOnly でも参照できる。運用向け TLS 配備と実環境でのブラウザ受入は未完了。編集は対象外。

ループバック HTTPS の Chromium 試験で、Editor とログインなしの登録ブラウザから本体の機器操作処理を通し、設定値変更・範囲外拒否を検証。操作 DB を開き直して利用者・端末名と結果を照合し、成功行の要求 ID と模擬 Hub の送信内容を突き合わせる。警報 ACK は模擬警報サーバーの受信内容まで確認。警報履歴の永続化と実機の鳴動はこの試験に含まない。[実行手順](../engineering/code-map.md)

[I8g の結合試験](i8-acceptance.md) は `scripts/i8-acceptance/run.ps1` で模擬 PLC から共有端末の ACK と履歴までを検証する。2026-12-12 にループバックで合格。I8h は別 PC の試験端末から Wi-Fi 経由で登録・運用ログイン・個人 ACK・履歴の照合まで合格した。I8i・I8j では通信断中の ACK を一覧で無効にし、端末再購読、警報サーバー再起動、Hub 通信復旧を隔離環境で確認した。I8k では実 WebView2 の共有端末と試験サーバーを同一 PC に立て、個人 ACK・履歴・自動再接続を確認した。I8l では一時 DB で定義の適用・競合・引き継ぎを検証した。I8m では切断時に失効した確認者名を消し、別端末のログアウトとの独立性とブザーの停止・再鳴動表示を確認した。I8n では同一 Project の警報帯・小札、共有端末と内蔵クライアントの配信一致を確認し、一覧を開き直したときに閉じていた間の履歴を取得するよう修正した。Runtime の暫定 Engine 用の定義通知も監視元に合わせた。I8o は同一 PC の内蔵・共有の両 WebView2 で発報、ブザー停止の独立性、復帰、個人 ACK と履歴を確認した。I8p では MSI-A13 の内蔵画面と KT-J4125 の共有画面を Wi-Fi 経由で接続し、同じ試験が正常終了した。同一 PC で、I8q はトレイ格納中の配信、復元、終了後の共有端末の監視不能表示を確認した。I8r は 2 つの Editor で同じ版から別々に保存し、適用が競合しても先に適用した定義が残ることを確認した。I8s で Windows の終了順序を修正し、確認後に出ていた WebView2 のエラー 1412 は 3 回の再試験で再現しなかった。I8t では同じ Project のまま Hub または警報サーバーの接続が替わったとき、旧履歴の応答を破棄して先頭から照会し直す。I8u は警報サーバー 2 台の切替、旧 ACK・適用の拒否、キーの失効・再発行と手動 ACK に合格した。I8v は共有 Runtime と Editor でログと画面の認証情報を検査し、通信断中の資格破棄を確認した。I8w は内蔵・共有 Runtime で通信断中の切替保留と復旧後の再確認に合格した。I8x では MSI-A13 で通知領域からの復元と試験ブザーの実音を立会いで確認した。I8y は参加設定の指紋・資格の対応とアプリ資格の漏えい検出を隔離試験に追加した。I8z は MSI-A13 で Windows 一時資格の登録・読出し・削除と ACK に合格。I8aa は同じ対話ユーザーの別プロセスで再起動後の運用ログインと資格削除後の拒否を確認した。[I8ab](i8-acceptance.md#i8ab-分離したコンソールでの疎通) は分離した Hub・警報サーバーの応答と SCADA の未発行キー拒否を確認した。[I8ac](i8-hub-preflight.md) で Hub の既定領域の読み取り確認と新規導入前の検査を追加した。I8ad では試験用 VM を起動し、ゲスト向けの配備前検査を追加した。[I8ae](i8-service-acceptance.md#i8ae-ゲストの配備前確認) ではゲストの旧 SCADA プロファイルを退避し、配備前検査に合格した。[I8af](i8-service-acceptance.md#i8af-release-版の作成と-vm-への転送) は通常版 SCADA、管理 UI を含む Hub、昇格ヘルパーと警報サーバーを VM に転送し、アクセス権と全 9 件の SHA-256 を確認した。I8ag は VM の Hub を手動起動のサービスとして登録し、停止状態とアクセス権を確認した。[I8ah](i8-service-acceptance.md#i8ah-ゲストの-hub-初期設定と警報サービス登録) は VM で初期管理者、既定 TLS、発行元を作成し、Hub の起動・ロックダウンと公開情報の一致を確認した。警報サービスは登録時点で停止中。[I8ai](i8-service-acceptance.md#i8ai-試験-vm-の共通認証と個人-ack) は試験 VM 専用の共通認証参加・個人 ACK の手順とプログラムを追加した。[I8aj](i8-service-acceptance.md#i8aj-試験-vm-の結果) で VM の警報サービスを起動し、共通認証参加、保存したキーの再読込、定義適用、発報、個人 ACK、履歴照合、端末失効後の拒否まで合格した。[I8ak](i8-service-acceptance.md#i8ak-通常版-runtime-の埋め込み画面) は通常版で定義の引き継ぎ、組み込みの発報表示・消音・復帰と未登録 ACK の拒否を確認した。I8al で共通認証中の組み込み画面に ACK できる端末を案内するよう修正した。[I8am](i8-service-acceptance.md#i8am-通常版の登録済み共有端末) では I8al 修正前の通常版 2 台で、復帰後に接続した共有端末から個人 ACK、両画面への反映、サーバー履歴の個人 ID・登録端末名の照合まで合格した。I8ao で両端末の同時発報表示・復帰と個人 ID なしの閲覧者 ACK を確認し、一時許可を復元した。I8an で Editor の個人 ACK を管理者と同じ条件に変更し、権限のない運用利用者には ACK の確認者入力を出さないようにした。

2026-12-12 の I8 で [共通認証による ACK](../design/runtime/access-policy.md) を登録端末向けに追加した。I8d では Editor のサーバー状態から公開設定を作成・再編集し、オフラインで検証できる。I8e は参加設定のある内蔵サーバーで機器操作と記録管理の運用ログインを Hub に接続した。I8f で登録済み共有端末の運用ログインとサーバーでの書込み権限の再照合を追加した。上流は banto-industrial のローカル版 e1db6098。実機未受入・キー未配備。ローカル編集はログイン不要。

状態: **現行実装の要約**。2026-11-07（日本時間）、Project 0.37.0。Banto基盤のローカル工程図エディタと読取表示確認を提供する。**Core v1全体・正式Runtime・SCADA serverは未完成**。

この文書を現在状況の入口とする。[統合設計](../design/scada-integrated-design.md)は目標仕様、[開発計画](development-plan.md)は今後の工程、[実装履歴](../history/implementation-history.md)は過去の仕様・検証。[リファクタリング計画](../engineering/maintenance-refactoring-plan.md)の構造整理は機能追加と分離して進める。

提供済みの履歴機能は[H4b2 通常App検索](#通常appの履歴検索workspaceh4b22026-11-02)と[H4c3 保存Trend検索](#保存trendからの明示履歴検索h4c32026-11-02)を参照。[H4c1〜3](../design/runtime/historian-trend-definition.md)の独立定義契約、Project 0.36.0保存・参照配置、namespace照合付きの単一workspace検索を提供する。実source adapterと画面内常時グラフは後続である。 PR #41はマージ済みで、[修正後CI](https://github.com/tyaro/temp-scada/actions/runs/41464223430)全7ジョブ成功。[H5 記録計画管理](../design/runtime/historian-recording-plan.md)の設計PR #42はマージ済み。H5aの独立desired JSON契約とRust／TS共通検証を実装し、139 fixtureを受け入れた。H5aはPR #43でマージ済み（PR／push CI全7ジョブ成功）。H5b1として永続applied台帳・mapping登録・CASと再送結果の照会を実装した。H5b2のnative activation／session原子bindingはPR #46でworkへ統合済み。H5c1で適用済み計画からRecorder／Hostの専用開始まで接続した。PR #47／#48をworkへ統合し、H5c2aの停止前検査に続いてH5c2bの正常pause後の管理turnを追加した。PR #49もworkへ統合し、c2c1で単一supervisorの停止前検査・明示pause/join・同一候補の一回適用を追加した。c2c1はPR #50でworkへ統合済み。c2c2で同snapshot診断とcaller提供SDK snapshotに束縛した明示resumeを追加した。c2c2もPR #51でworkへ統合済み。[H5d詳細設計](../design/runtime/historian-recording-project.md)を採用し、設計PR #52はworkへ統合済み。d1でProject0.37.0の任意記録希望設定を保存・読込できる。d1はPR #53でworkへ統合済み。d2で編集・除去とUndo／Redoを追加した。d2もPR #54でworkへ統合済み。[d3の管理表示契約](../design/runtime/historian-recording-management.md)を採用した。d3aの共通DTO／JSON検証／比較を実装した。d3bで任意注入service・有限controller・通常Appの管理状態読取表示を追加した。d3bもPR #57でworkへ統合済み。[d4の明示操作詳細](../design/runtime/historian-recording-operations.md)を採用し、d4aの純粋契約・共通検証を実装した。d4bの外部owner・任意注入操作serviceと通常App表示も実装した。c1の独立receipt読取も実装した。c2の共有native ownerもRustで実装した。c3の同owner内結果照会もRustへ実装した。製品接続は下記の実Hub・S7接続計画で進める。

GitHub Pages のデモ（2026-11-18）: ブラウザだけで動くデモの土台（トップページ・模擬値の読取／警報／履歴・Pages 向けビルドと配信）と、題材 1「排水処理設備」を提供する。値は模擬値で、実設備・Hub・PLC には接続しない。題材 2（搬送）・題材 3（プレス工場の生産進捗）は後続。[GitHub Pages のデモ](../guides/demo-pages.md)を参照。2026-11-24 に、筋書きを版つきの JSON にし、TypeScript と Rust の評価部（`apps/banto-scada/src/scenario/`・`crates/scada-scenario`）と共通の試験ケースを足した（Issue #389、[筋書きの形](../design/runtime/scenario-format.md)）。上流（banto-industrial）への移設と npm・crate としての公開は未着手。

最新の作図改善の区切り: I0〜I4の作図改善と[I6の参照名一括置換](../design/equipment/text-reference-replacement-design.md)は提供済み・全体CI成功。I5は現行版を再計測し、I5f候補を見送り、I5gで保持履歴の資産hash再抽出を限定削減した（全体CI成功）。大図面の読込・キー操作遅延は残る。[工程表と保留条件](upstream-independent-plan.md)を次の判断に使う。

I7は[Symbol内画像の段階設計](../design/images/symbol-image-design.md)に従い、I7aは全体CI成功。I7bのProject0.34.0の保存・読込・共通表示・Symbol配置の原本付きコピーも全体CI成功。I7cとして定義内への画像取込・貼付・差替え・crop／fitを完了・CI成功。

Runtime mode（2026-11-19、[設計](../design/runtime/runtime-mode-design.md) §9）: O0a（host の mode・窓・capability・`runtime_*`・単一起動）と O0b-1（webview の入口）を実装した。`--runtime <Project>` の窓は `runtime.html` で、起動時の Project の運転表示と上端（Hub の状態・ログイン・警報の定義の適用状態・2 つ目の起動の知らせ）だけを出し、Editor の画面・キー操作の経路を持たない。読めない Project はファイル名と理由だけを出す。IPC を模した `e2e/runtime-mode.spec.ts` で確認した（O0b-1 の実装時点では Tauri の実窓での受入は未確認）。O0b-2a（2026-11-19）: 上端に警報の状態の入口（アラーム一覧の窓を開く）と「履歴トレンド」の入口を足し、運転表示のアラーム一覧・ブザー停止・トレンド部品からも同じ窓を開く。警報の購読は Editor と共通の controller、端末設定の窓は音の取り込みを出さず（`alarm_sound_import`・`alarm_apply` を呼ばない）、履歴は `runtime_history_context` を使う。O0b-2b（2026-11-19）: 上端に記録の状態（`runtime_recording_context` と `recording_status` の照会だけ。クリックで再照会。開始・再開・停止・計画の変更は Editor 専用の案 A のままで、記録していないときは「Runtime の運転中は記録されません。記録は Editor で開始します」）を出し、未ログインでは「記録: ログインが必要」とする。（2026-11-24 に Banto v8.0.0 に合わせて `auth_setup` と「最初の管理者を作成」を撤去した。管理者のアカウントはユーザー管理で作り、運用への移行は Editor で行う。）これで O0b（O0b-1・2a・2b）を終えた。設計 §9 の実機の受入は 2026-11-20 に release ビルドで終えた（[記録](real-hub-o0-runtime-acceptance.md)、#346〜#349。`auth_setup` は認証の再開時に同記録§6.2で行う）。

段階3の操作 O1a（2026-11-19、[設計](../design/runtime/operation-stage3-design.md) §3）: 機器種別の slot に任意の `write`（見出し、1〜4 個のボタン、number slot だけの数値の入力の範囲）を足した。値の型は slot の型で決まり（bool は真偽値、number は数、state は 0〜2147483647 の整数）、上下限の順とボタンの値の重複は Rust・TS の意味検証で断る（共通ケース `examples/operation-cases.json`）。機器種別の保存は `write` を残し、slot の型の変更で外す。O1b（2026-11-19）: 機器種別の各 slot に「操作を定義する」（見出し、ボタンの見出しと書く値、number slot の数値の入力の範囲）を足し、問題はその場と保存時に場所つきで出す。割付の一覧表に「書込みタグの一覧」（操作を定義した slot に割り付けた外部名。コピーと CSV、未割付の件数）を足し、Hub 登録用 CSV の `writable` を操作を定義した slot の名前で `true` にした。書込みの経路（host）は O2 以降で、まだ書けない。

計器の小窓 #311（2026-12-04、[設計](../design/runtime/instrument-faceplate.md)）: F1a（number slot の `scale`・`write.input.step` の保存・検査・編集）と F1b-1（機器の小窓の上段に `scale` を持つ slot の縦の棒を 4 本まで。塗り・欠測・範囲外は液位の `levelFromSlot`、値の桁は `scale.decimals`。Editor の模擬値も同じ）を実装した。F1b-2 は下の段落。F2a（計器の値の Symbol とサンプル）は下の段落。F2b・F4a は下の段落。F3（slot の `label`・`description`・`faceplate`）は 2026-12-05 に実装済み。F4b（小窓の 1 列の盤面）は 2026-12-05 に実装（下の段落）。F5a（チューニングの窓の 2 列）・F5b（表のセルからの書込み）は 2026-12-05 に実装（下の段落）。F6a（トレンドの列の「この窓で収集」）・F6b（記録のペン）・F6c（縦軸・収集中一覧）は 2026-12-05 に実装（下の段落）。F6d1（CSV 出力）は 2026-12-06 に実装（下の段落）。罫線間隔は 2026-12-06 に実装（下の段落）。F6d2（履歴の窓で開く）は 2026-12-06 に見送り（チューニングの窓はリアルタイムのトレンドで足りる、オーナー判断）。

O2a（2026-11-19）: banto-industrial を `v0.3.0-alpha.2`（`c0ac5206`。#1201・#1202 の書込み契約を含む）へ上げた（lock は banto-industrial の 2 件だけ）。書込みの API はまだ使わない。catalog の表示の行（`CatalogRow`・`catalog-view.schema.json`）に `writable` を足した。上流の確認で、`data_type` の語彙は 10 語（真偽値は `bit`）、Hub の版の文字列では #1201 の有無を確かめられないと分かった（[設計](../design/runtime/operation-stage3-design.md) §4.2・§11-8）。

O2b-1（2026-11-19）: host に実行記録 `operations.db`（端末のデータフォルダーの直下、要求 1 件を 1 行）を足した。行は送る前に `pending` で書き、§5 の区分（`ok`・`refused`・`not_sent`・`stopped`・`failed`・`uncertain`）で 1 回だけ確定する。tagclient の誤りの種別から区分への対応表、起動時に前のプロセスの `pending` を `uncertain`（`interrupted`）に直すこと、端末で送信中を 1 つにする予約（`busy`）、結果を記録できなかった行を `unrecorded` として出し次に書けたときに書き直すこと（再送はしない）を持つ。まだ `operation_write` も Tauri の command も無く、Hub へは書かない。

履歴の常時表示 L1（2026-11-26、[設計](../design/runtime/historian-live-trend.md) §1.3・§1.4）: host の `history_context` が HistoryContext v3 を返し、系列ごとに記録中の対応（`live`: segment・値の型・単位・周期）か `liveUnavailable: "recorderStopped"`（計画が disabled・未 activation・記録の停止）を出す。v1／v2 は schema から外し、デモ・試験も v3 に揃えた。画面側は受けて持つだけで、ライブの描画（L2〜L4）は未実装。

履歴の常時表示 L2（2026-11-27、[設計](../design/runtime/historian-live-trend.md) §3.2）: host が Recorder の commit した tick を、購読した系列だけ tick ごとの batch（`sessionId`・`sequence`・`firstSequence`・`seriesId`・`segmentId`・`tMs`＝`sampleTimeMs`・`value`。品質が悪い・無値は null、bool は 0／1）で `scada:live-trend` として配送する。配送は Recorder の tick を待たせず（上限 64 件の待ち行列、溢れは途切れの印）、`clockEpoch` の変化・記録の session の終わりと切替（停止・タグの作り直しや Hub の差替えによる pin の不一致での停止を含む）で途切れの印を送る。購読と違う計画・revision の記録が始まると、旧い購読に `contextChanged` を 1 回送る（画面は context を取り直して購読し直す）。commit が失敗した tick は配送せず、Recorder が止まるので session の終わりの途切れになる。開始・停止の command は `history_live_start`（Editor）・`runtime_history_live_start`（Runtime）・`history_live_stop`。画面側（L3・L4）は未実装で、TS の型もまだない。

履歴の常時表示 L3a（2026-12-02、同 §2.1・§2.2・§1.3）: 画面側の純粋な部品の前半。`lib/history/live-buffer.ts` が部品の `liveAppend` を包み、系列あたり 80,000 件の上限（超えたら 90% までまとめて落とし、`liveFrom` は残った最初の値）と、各件の記録の `sequence`・`sessionId`・`firstSequence` を持つ（§3.3 の確定の判定のため）。`live-plan.ts` が保存トレンドを HistoryWorkspace と同じ解決に通してからペンごとのライブの対応を引く（namespace 違い・系列の欠けでは何も要求しない）。`live-demand.ts` の `LiveDemand` が配置の上限 4（待ちは到着順、動いている配置は追い出さない）・系列の上限 8（需要の順、超えた分は履歴だけ）・30 秒の猶予・解除の確認までの数え方・context の変化での退役を持つ。L3b（2026-12-02、同 §2.3・§2.4）: `live-scheduler.ts` の `LiveQueryScheduler` が常時表示の問い合わせを 1 件ずつ出す（配置ごとに通常の読み直し 1 件と境界の署名ごとに 1 件、round robin、同じ配置では境界を先、`notBefore` の前は飛ばして期限で起きる、HistoryWorkspace の検索の間は新しく出さない、取り消した照会も settle まで枠を持ち遅れた結果は捨てる）。`RefetchLimiter` が通常の読み直しを配置ごとに 10 秒に 1 回・1 分に 6 回までにする。呼び手の `signal` で 1 件を取り下げられる。L3c（2026-12-02、同 §3.3）: `live-confirm.ts` が H1 の `watermark` とペンの `liveFrom` の件の `sequence` で確定を判定し（(1) 同じ session で `committedThrough ≥ s - 1`、(2) `s` が session の最初、確定した終わりは `min(liveFrom, toMs)`、それ以外は何も確定しない）、`planRefill` が表示窓全体の読み直し（窓の外の穴は追わない、回数は `RefetchLimiter`）、`replaceHistory` が置き換えの後に古い境界の結果を捨て、`fetchUntilConfirmed` が境界の読み直しを 10 秒おき・6 回まで確定を待つ（待つ間は実行枠を持たない）。L3 はこれで揃い、画面への接続（L4）はまだない。L4a（2026-12-02、同 §3.2・§3.4）: 常時配送の画面側の受け口。`native/live-trend.ts` が `scada:live-trend` の payload（`kind` は batch／break／contextChanged）を検証し、開始・停止と listen を包む。ペン ID は `livePenId(seriesId, segmentId)`（JSON 配列）で、履歴側は `keyBySegment` で同じ鍵にできる（既定は従来のまま）。L4b（2026-12-02、同 §2.1〜§2.4・§3.1〜§3.5）: 常時表示の制御部。`lib/history/live-trend-controller.ts` の `LiveTrendController` が、需要・購読（1 つ。開始・停止は 1 件ずつ、開始の返事より先に届いた新しい購読の件も受ける）・系列ごとのライブ・配置ごとの履歴（購読の後に初回の minmax、watermark で確定を判定し、穴は窓ごと読み直す）・境界の読み直し（計画から外れたら signal で取り下げ）をつなぎ、配置ごとの表示の状態（`hybridData` の出力に bool の段線を当てたもの・ペン・理由）を毎秒と受信ごと（1 秒に 4 回まで）作る。`$state.raw` の包みは `live-trend-state.svelte.ts`。L4c（2026-12-02、同 §3.5・§4）: Runtime の主画面のトレンドの配置が常時表示になった。`TrendPainting` が配置ごとの表示を `TrendChart` で描き（bool は段線、segment ごとのペン）、見出しに記録停止・系列の上限・記録周期が窓より長い・ライブ／履歴の失敗・raw の注記を出す。定義が解決できない配置と 5 つ目以降の配置は静的カードに理由を出し、context が無いときとブラウザ（デモ）は従来の静的カードのまま。「履歴を開く」は図の上でも動く。HistoryWorkspace の検索の間は常時表示の問い合わせを出さない。Playwright（`e2e/live-trend.spec.ts`）で、線が右へ伸びる・境界がつながる・切断で切れて穴埋めされる・commit 前の読取（`unknownCoverage`／`pendingFlush`、watermark null）が初回と境界の両方で commit 後に埋まる・新しい segment のペン・記録停止と対応なしの理由・5 配置・両テーマ・bool の段線・`contextChanged` での context の取り直しを確かめた。L5a（2026-12-02、同 §2.1）: 運転表示の枠（ヘッダー／フッター）・画面の小窓・埋め込みの画面の中のトレンドも常時表示になり、配置の鍵は領域と埋め込みの経路を含む（主画面の鍵は L4 のまま）。同時に現れた配置は主画面 → 枠 → 埋め込み → 小窓の順に上限 4 の枠へ入る。画面の切替で需要が出入りする（e2e で確認）。運転表示には画面の小窓を開く手段がまだ無い（小窓は機器だけ）ので、小窓の中の配置は配線だけで e2e では試していない。Runtime で画面の小窓を開けるようにするときは、小窓の中の埋め込みでも動作中・待機中の両方から対象の履歴を開けることを §2.2 の受入に含める（いまは運転表示の主画面・枠の埋め込みだけが履歴を開ける）。表示条件（タグの値で隠す）はまだ機能が無いので対象外。L5b（2026-12-02、同 §3.5）: デスクトップの Editor の運転表示でもトレンドが常時表示になった（context は `history_context`、開始は表示中の Project を送る `history_live_start`）。運転表示を開くたびに context を取り直し（閉じている間に記録が始まった・止まった場合を拾う）、取り直した context が届いてから需要を出す。運転表示を閉じる・Project が変わると需要・購読・問い合わせを退役する。編集キャンバス・プレビュー・ブラウザ（デモ）は静的カードのまま。L5 はこれで揃い、実機での CPU と GC の計測（§2.2、L6）は未実施。

計器の小窓 F1b-2（#311、2026-12-04、[仕様](../design/runtime/instrument-faceplate.md)「モードの強調」「増減」）: 操作の行で、ボタンを持つ bool・state slot の今の Good の値と一致するボタンを選択中（塗り・`aria-pressed`）にし、`write.input.step` を持つ入力に ▲▼ を足した。増減は `scale.decimals` 桁の整数で計算して範囲の端で止め、入力欄を変えるだけ（書くのは今までどおり「設定」→ 確認 →「実行」）。増減で作った値が host の入力の検査を通ることを共通ケース（`examples/operation-input-cases.json` の `steps`）で確かめる。

SIM の表示（2026-12-05 オーナー決定）: SCADA は模擬（Hub の値の出どころ `simulation`・`derived_simulation`）を特別扱いしない。画面の「SIM」の札・「SIM · 」の前置き・状態一覧の「SIM n件」・液位の薄塗り／破線枠を外し、値は通常の値として出す（模擬かどうかは Hub の責任）。Editor の模擬の操作（`operation-simulation.ts`）、履歴・トレンドの「SIM除外」（記録側の概念）、書込みの判定（host の `operation_write/condition.rs`）は変えていない。

計器の小窓 F2a（#311、2026-12-04、[仕様](../design/runtime/instrument-faceplate.md)「計器の値の Symbol」）: サンプル `examples/instrument-faceplate.project.json`（ファイルメニューの「計器のサンプルを開く」）を足した。機器種別 PID 調節計（`pv`・`sv`・`mv` の `scale`、`sv`・`mv` の `write.input.step`、`mode` の `write.buttons`）・入力指示・アナログ出力に、機器 PID 2・入力指示 2・アナログ出力 1（タグは `Sample.…` の汎用名）。「計器の値」の Symbol（`pv` の数値の Text と `equipmentProperty: code` の Text）を計器ごとに置いて機器を選んだ。保存形式・Renderer は変えず、内蔵の Symbol には入れていない。Rust `instrument_faceplate_sample_is_valid`・TS `instrument-faceplate-sample.test.ts`・e2e `instrument-faceplate-sample.spec.ts`（両テーマ。メニューから開いただけで、計器の値を押すと小窓に棒 3 本とモードの選択中）。Hub に未接続の Editor では、サンプルを開いたときだけ模擬の初期値（SIM、`lib/sample-simulation.ts`）を入れる。Project には入れず、別の Project の採用で消える。

計器の小窓 F2b（#311、2026-12-04、[仕様](../design/runtime/instrument-faceplate.md)「Runtime の機器一覧」）: Runtime の上端に「機器一覧」を足した。押すと表示プレビューと同じ機器の検索（`PreviewPopups.showPicker(origin, "equipment")`）が開き、選ぶと小窓が開く。一覧から開いた小窓は配置なしで、操作の行は押せず「配置から開いたときだけ操作できます」と出る（host の判定は変えない）。一覧からの操作は別に設計する。

計器の小窓 F4a（#311、2026-12-05、[仕様](../design/runtime/instrument-faceplate.md) §2）: 機器種別の slot の `write.when`（書ける条件）を、保存の形・host の検査・画面を同じ版で入れた。条件は同じ種別の別の state slot（重ならない整数 1〜16 個）か bool slot（`[true]` か `[false]`）で、自分自身・number・未宣言は Rust `validate_slot_write_conditions`／TS `validateSlotWriteConditions` が拒む（共通契約 `operation-cases.json` の `write.when:`、schemaVersion は据え置き）。host は条件の slot のタグを読み用キーの `fetch_values` で読み直し、権限の後・値の検査の前と、送信の開始の直前（手順 8 のロックの手前）の 2 回確かめ、Good で値が含まれなければ送らずに `condition_not_met` で記録する。照会 `operation_view` は行ごとの `blocked` で知らせる。小窓は条件を満たさない行の入力・▲▼・ボタンを押せなくし、理由（例:「モードが手動・自動のときだけ書けます」）を出す。Editor の模擬の書込みも同じ検査を通す。機器種別の編集画面に「書ける条件」の欄を足した（条件の slot の改名・削除・型の変更は保存時に拒む）。サンプルの PID は SV を手動・自動（2026-12-05 オーナー指示。手動で SV を置いてからモードを変える使い方があり、カスケードでは SV を演算が決める）、MV を手動のときだけ書ける。F4b（小窓の並び §1）は別の PR。

画面の上から書く W1a（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §4.1）: Symbol 定義の中の Text と表のセルに任意の `press: "write"` を足した（保存の形・検査・編集の欄だけ。Runtime の押下と入力の小窓は W1b）。`slotBinding` を持つ Text・表のセルだけに置け、`slotBinding` の無いもの・`equipmentProperty` の Text・画面直下の要素・`"write"` 以外の値は schema と Rust・TS の検査（共通ケース）が拒む。slot が `write` を持つかは配置ごとに Runtime で決め、保存時には確かめない。schemaVersion は据え置き。Inspector の Text に「押すとその場で書く」、表の「セルの状態表示」に同名のチェックを足した（表示元を slot 以外へ変える・slot を外すと同じ適用で外れ、複製・コピーで保たれる）。

切替スイッチ W2a（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §4.2）: Symbol 定義の中だけに置ける `switch` 図形（bool・state の slot を指し、横か縦に並べる）を足した。機器の配置では種別の slot の `write.buttons` の見出しを等分して並べ、Good の今の値のボタンを点け、Good でなければ破線と「!」。機器・`write.buttons` が無いときは見出しだけの仮の表示。色はテーマの変数だけ。編集（部品パレット・挿入・Inspector）は定義の編集中だけ。押下は W2b（下記）。schemaVersion は据え置き。

画面の上から書く W1b（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §5.1・§5.2・§5.4・§5.5）: 運転表示（Runtime と Editor）と Editor の表示プレビューで、機器を関連付けた Symbol の配置の中の `press: "write"` の Text・表のセルを押すと（クリック・Enter・Space）、押した位置の近くに入力の小窓が開く。配置の機器の slot が数値で `write.input`、bool・state で `write.buttons` を持つときだけで、持たない要素・要素の外は今のまま機器の小窓。書ける要素はテーマの枠で示す。数値は入力欄・▲▼・範囲と単位を出し、Enter で小窓の下段に「現在値 → 書く値」、確認の表示の後に押し下げた Enter か「実行」で確認に出した値を送る（押しっぱなしの繰り返しでは送らない）。bool・state はボタンを並べ、選ぶと確認（既定の焦点は「取消」）。入力の検査・書ける条件・権限・要求・結果の文は機器の小窓の操作の行と同じ関数で、host は変えていない。成功は 1 秒後に閉じ、それ以外は閉じずに結果を出し、要素の横に「!」と理由を出す。押せないときも小窓は開いて理由を出す。Editor では模擬の書込み（O3c-2）になり、実 Hub の購読中は押せない。画面の埋め込みの中の要素は押せない。

切替スイッチの押下 W2b（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §5.2・§5.5）: 運転表示と Editor の表示プレビューで、切替スイッチのボタンを押すと選択を挟まずにそのボタンの値の確認の小窓が開く（既定の焦点は「取消」）。送る要求・検査・記録・結果は W1b の入力の小窓と同じ経路で、host は変えていない。書ける要素の枠はボタンごと、結果の「!」は切替スイッチに 1 つ（左上）。`write.buttons` の無い仮の表示は枠を出さず、押すと機器の小窓。押せないときは小窓を開いて理由を出す。Editor は模擬の書込みで、実 Hub の購読中は押せない。

画面直下の表のセルの機器の slot W3a（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §4.3）: 画面直下の表のセルに任意の `equipmentSlot: { equipmentId, slotName }` を足した（保存の形・検査・表示・編集の欄。押下と host の `cell` の照合・設定値の表のサンプルは W3b）。Symbol 定義の中の表・`binding`・`slotBinding`・`boolDisplay` との同時・台帳に無い機器・種別に無い slot は schema と Rust・TS の検査（共通ケース）が拒む。`format`・`press: "write"`（保存だけ）・`stateColors`（bool・state の slot だけ）を付けられる。運転表示と Editor の表示はその機器の slot の値を `slotBinding` のセルと同じ描き方で出す。表は機器の使用先に入り（使用中の機器は削除できない）、コピーは機器の関連付けと同じく受け付けない。Inspector の「セルの状態表示」に「機器」「slot」「押すとその場で書く」を足した（機器を選ぶと同じセルのタグを消す）。schemaVersion は据え置き。

画面直下の表のセルの押下 W3b（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §4.3・§5.3）: 画面直下の表の `equipmentSlot` + `press: "write"` のセルを、機器の種別のその slot が書ける形（数値は `write.input`、bool・state は `write.buttons`）のときだけ押せる枠にし、押すと W1b と同じ入力の小窓（数値は入力と確認、bool・state はボタンの選択から確認）・結果の印で書く。機器はセルの `equipmentSlot`、`objectId` は表の配置。書けない slot のセルと、操作の host の無い窓では押しても何もしない（機器の小窓は開かない）。要求に任意の `cell: { row, column }` を足し、host（`scada-host` の §4 の 3）と Editor の模擬は、その配置が表でそのセルの `equipmentSlot` が要求の機器・slot と一致するかを確かめ、合わなければ `invalid_request`（記録する）。入力の小数桁は種別の slot の `scale.decimals`、無ければセルの `format.decimals`。計器のサンプルに設定値の表（TIC-01 の SV・MV・モード、TIC-02 の SV、AO-01 の出力）を足した。

選んで一括 W4a（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §6）: 画面直下の表に任意の `select: { column }`（行を選ぶチェックの列）と `actions: [{ label, slotName, buttonIndex }]`（1〜4 個）を足し（保存の形・検査。Editor の欄と描画は W4b、Runtime の選択・確認の小窓・Tauri のコマンドは W4c）、host に `operation_write_batch` を足した。行の機器はその行の `equipmentSlot` のセルの機器（1 行 1 機器、`equipmentSlot` のセルの無い行は選べない見出しの行）。host は確認済みの行を適用中の表と照合し、1 行でも合わなければ 1 行も送らず全体を `project_changed`（形が合わないものは `invalid_request`）で拒み、合えば行ごとに単発の書込みと同じ検査・記録・送信を最小の間隔を待って順に行う。結果不明・停止・利用者や権限やフェーズや Project の版や書き用キーの変化で残りを `batch_aborted`、取消で `batch_cancelled` とし、一括の間はほかの書込みが `busy`。1 回 50 行まで。schemaVersion と実行記録の形式は据え置き。

選んで一括 W4b（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §6）: 画面直下の表の Inspector に「行を選んで一括」の欄を足した（行を選ぶ列: なし／列。値のあるセル・機器の行の文字のある列は理由を付けて選べない。一括のボタン 1〜4 個: 見出し・slot・書くボタン。slot の候補は表の機器の種別のうち操作のボタンを持つ slot の和集合）。運転表示と Editor の表示は、選べる行の選択の列のセルに未選択のチェックの箱を、配置の矩形の下端の帯に一括のボタンを押せない見た目で描く（色は Banto のテーマの変数。表の格子は帯の上に詰める）。押下・選択の状態・確認の小窓・進み具合・Tauri のコマンドは W4c。計器のサンプルに計器のモードの表（TIC-01・TIC-02、「MAN にする」「AUTO にする」）を足した。`table-batch.test.ts`・`e2e/table-batch-editor.spec.ts`（両テーマ）で確かめた。

選んで一括 W4c（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §6）: 一括を画面から呼べる下回りを足した。Tauri のコマンド `operation_write_batch`（Runtime だけ、host の要求をそのまま受けて `BatchResult` を返す）と取消 `operation_write_batch_cancel`、進み具合のイベント `scada:operation-batch-progress`（host の `BatchProgress` を呼んだ webview へ）。TS は表の選んだ行と一括のボタンから確認の一覧と要求を作る `buildBatchPlan`（見出しの行は落とす、種別に slot・ボタンの無い行は「書けない」として要求に入れない、50 行まで）と、呼び出しの層 `BatchHost`（Runtime の Tauri、Editor の模擬）。Editor の模擬の一括は host と同じ規則（表との照合で合わなければ 1 行も書かない、行ごとの拒否は次へ、止める条件で残りを `batch_aborted`、取消で `batch_cancelled`）で、行の間に 500 ms を待つ。画面の操作（行の選択・確認の小窓・進み具合の表示）と一括の e2e は W4d。`operation-batch.test.ts` と src-tauri の試験で確かめた。

選んで一括 W4d（#312、2026-12-06、[設計](../design/runtime/screen-write-entry.md) §6）: 表示プレビュー・運転表示で、画面直下の表の選択の列のセルを押すと行を選び（チェックの印、表示の間だけ）、一括のボタンを押すと確認の小窓（見出しは「一括: 操作名の全文」、対象の機器・書く値・状態、全選択・全解除、模擬の注記）を開く。「実行」で一括を送り、進み具合と行ごとの結果（答えを正とする）を出す。実行中は閉じられず、「残りを取消」は次の行を送らないだけ。進み具合のイベントに実行の ID が無いので、同じ webview では購読の準備から答えまで 2 つ目を IPC に送らず、要求に無い行・行数の違う進み具合は捨てる。取消は受け付けたかを見て（準備中は IPC の前に止める、host の取消は呼んだ webview の一括にだけ効く）、受け付けなければ押せる状態へ戻す。答えに無い行は、送る前に断った・止めたなら「送っていません」、IPC の後なら結果不明と分ける（#476 オーナー）。e2e（表示プレビューの模擬、ライト・ダーク、取消）と単体試験で確かめた。未確認: Runtime の実画面（WebView2）での一括・実 Hub・イベントの到着、運転表示の窓での一括の e2e。

scada-server host 1（S9b-2、2026-12-06、[設計](../design/runtime/scada-server-core.md) §3 の 3・4・12）: アプリを起動すると Editor・Runtime の両方で、端末の接続の設定（`server-connection.json`、既定はローカル）に従って scada-server core を埋め込みで起動し、終了で止める（S9b-2a、#483）。共有の設定の端末は埋め込まず「未接続」（接続は S9b-3）。設定が欠けた・読めない・初回の既定を保存できない端末は何も起動しない。Runtime の上端と Editor のヘッダーに「server: この端末／接続中（名前）／未接続／起動できない」を出し、押すと状態の窓（起動のモード・serviceId・instanceId・版・経過・フェーズ・待ち受け・使えない理由）を開く。Editor の窓だけに接続の設定（ローカル／共有の URL と serviceId、保存は次の起動から）がある（S9b-2b）。`server-status.test.ts`、e2e の `runtime-mode.spec.ts`（S9b-2b の 2 件）と `native-server-entry.spec.ts`（IPC の模擬）、Rust の `launch.rs`・`server_tests.rs` で確かめた。未確認: 実機の Windows での起動・終了（置き場の排他の解放）、登録した端末・接続中の端末の表示（S9b-3）、閉じるときの確認とトレイ（S9b-4）。

scada-server の HTTP の口（S9b-3a、2026-12-06、同設計 §3 の 2・6・8・10、§5）: `crates/scada-server` に axum の Router（状態・端末の登録・WebSocket の購読）と HTTP の client を足した。共有の端末は server の端末で出した 1 回限りの登録の符号で登録して端末の鍵を受け、鍵の無い・失効した端末は `unknown_terminal`、`serviceId` の違う server には符号も鍵も送らない（`wrong_service`）。client は S9b-4 の TLS まで loopback への平文の HTTP だけを受ける。契約の試験（`tests/contract.rs`）をプロセスの中と HTTP の両方で、`tests/http.rs` と `terminals.rs` の単体試験で確かめた。アプリへの組み込みの host の側（S9b-3b1）: 埋め込みの server は `127.0.0.1:8731` で待ち受け、共有の端末は登録の鍵を Windows の資格情報に置いて購読を保ち、失効が確定したら購読をやめて再登録を案内する（command は `server_register`・`server_enrollment_code_issue`・`server_terminal_revoke`・`server_terminals`）。`tests/host.rs` と `server_tests.rs` の IPC で確かめた。画面（S9b-3b2、2026-12-07）: 状態の窓に、server の端末では登録した端末（接続中・未接続・失効の順、接続の数）と、Editor で登録の符号の発行・失効（確かめてから）、共有の端末（Editor）では未登録・失効のときに符号と名前で登録する欄を出す。host は共有の接続の状態と端末の一覧の変化を `server_status_changed` で両方の窓へ知らせ、窓を開かなくても上端の表示が接続・切断・失効を追う。登録の要求の時間切れは「登録されなかった」と断定せず、server の端末の一覧を確かめるよう案内する（#486 オーナー）。`server_tests.rs`（イベント）、`server-status.test.ts`、e2e の `native-server-terminals.spec.ts` と `runtime-mode.spec.ts` で確かめた。未確認: 実機の Windows の資格情報への保存、ポート 8731 の衝突、実 WebView2 での 2 つの窓の表示。

scada-server の LAN の待ち受け（S9b-4a、2026-12-07、同設計 §3 の 5、§5.1）: `crates/scada-server` に、置き場の `lan-listen.json` の LAN の待ち受けの設定（既定は無効、開発・初期設定のフェーズだけ変えられる）と、自己署名の証明書（`lan-certificate.json`）・指紋（証明書の DER の SHA-256）・作り直しの口、同じ Router を TLS で包む `LanListener`（HTTPS・WSS）を足した。端末の client は `https://` の IP と指紋の組を受け、握手で指紋を照合して違えば何も送らず `certificate_mismatch` で止まる。契約の試験は TLS の client でも同じ関数を回し、指紋の違う server・平文の server に登録の符号も鍵も届かないことを確かめる。アプリへの組み込み（設定の画面・状態の窓の指紋・端末の設定の指紋・閉じるときの確認とトレイ）は S9b-4b、2 台の実機での確認は S9b-4c で、2026-12-08 に A（ホスト）と B（Hyper-V の VM）の 20 段がすべて合格（記録は [s9b-4c-two-terminal-acceptance.md](s9b-4c-two-terminal-acceptance.md) §4）。

書込みの中継の画面（S9b-5c、2026-12-08、[設計](../design/runtime/scada-server-core.md) §6 の 7・8、§7）: server の状態に書き手の有無（`writer`）を足し、server の端末の書き用キーの欄を「server の Hub の書き用キー」と旧鍵の失効の案内に、共有の端末は鍵の欄の代わりに server の答えを出す。操作の行は server が書けないとき理由（鍵が無い。PR-E1 から Editor で動いていても適用済みの構成で書く。PR-E2 から Editor の Hub の接続の窓で保存済みの Hub を明示に運用へ適用できる）で止め、札の小窓は答えまで「札はまだ成立していません」と出す。server の端末の状態の窓に中継の記録（`server_relay_records`）を出す。移行の手順と 3 つの確認は [S9b-5 書込みの中継への移行](s9b-5-write-relay-migration.md)。未確認: 2 台の端末での受入、実 Hub（手順と記録は [S9b-5・#315 T2 の 2 台の端末での受入](s9b-5-tagout-two-terminal-acceptance.md)）。

scada-server と端末のつなぎ方（2026-12-08 ユーザーの決定、[設計](../design/runtime/scada-server-terminal-connection.md)）: **一部実装**。段階 1（読取りの server の中継、PR-R1〜R5）と Editor の間の書込み（PR-E1・E2）は済み。段階 2（見つける仕組み）は D0（この PC での確かめ）・D1（server の mDNS の広告）・D2（共有の端末の探索と候補）・D3（防火壁の手順。Banto ADR-0021 の段階 1 の形）まで。UAC で防火壁の規則を足す段階 2・照合の番号による承認（段階 3）・ブラウザの端末（段階 4）は未実装で、共有の端末の登録は URL・指紋・登録の符号の手入力のまま。段階 3 は詳細設計（A0、2026-12-09、設計 §5.4）まで: 承認なしの設定は作らない・符号と指紋の手入力の欄は段階 3 の後に外す・番号は 10 進 6 桁で承認待ちは 2 分（ユーザーの決定）、`/api/v1/pairings` の申し込み・明かし・状態・一致・中止の口、約束に指紋を入れる番号の式、端末の一致の前は何も保存せず送らない守り、A1〜A5 の分け方を決めた。コードは未実装。

server の mDNS の広告（段階 2 D1、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §4.3）: LAN の待ち受けの間だけ、`_scada-server._tcp.local.` を TXT（`serviceId`・`name`・`version`・`proto`、指紋と鍵は載せない）付きで、プライベート・ドメインの網の口だけに広告する（Windows は Network List Manager で網の種類を見分ける。分からない・Windows 以外は広告しない）。10 秒ごとに選び直し、待ち受けを止めると取り下げる。server の端末の状態の窓に広告の状態を出す。この PC で、Private の Wi-Fi だけに広告され、Public の口・仮想の口・Loopback には出ず、止めると探索の側で消えることを確かめた。未確認: 別の PC からの探索・防火壁・マルチキャストを通さない網。端末の探索と候補の画面は D2 で実装した（下）。server の側の写した VM の重なりの知らせは未実装。

共有の端末の LAN の探索（段階 2 D2、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §4.4）: 共有の端末の接続の設定で「共有」を選んで窓を開いている間だけ、プライベート・ドメインの網の口だけで `_scada-server._tcp.local.` を探し、候補（TXT の名前・serviceId・版・proto、ポート、選んだ順のアドレス）を出す。選ぶと URL の欄だけを埋め、serviceId・指紋・登録の符号は埋めない（登録は今までどおり照合で決まる）。アドレスは端末の口と同じサブネット → IPv4 → リンクローカルは最後。同じ serviceId が別のインスタンス・ホストで見えると取り違えの注意、保存済みの接続先と同じ serviceId は「登録済み」と URL の変化（自動で書き換えない）、proto の違う候補は「対応していない版」、パブリックの網だけなら探さない、0 件なら手入力を案内する。goodbye で候補を消す。この PC で、D1 の広告（`mdns_probe server`）を `mdns_probe discover` が候補に出し、URL が Private の口と同じサブネットの IPv4 になり、広告を止めると消えることを確かめた。未確認: 別の PC からの探索（2026-12-10 の受入は B の網がパブリックで未実施）・マルチキャストを通さない網。防火壁の規則の追加・削除と Tauri の実機の画面は 2026-12-10 の受入で確かめた。

防火壁の許可の手順（段階 2 D3、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §4.5、[運用の手順](firewall-setup.md)）: アプリは防火壁を変えない。server の端末の「server の状態」の窓の LAN の節（LAN が無効でも）に、TCP（`<identifier>.lan.tcp.program`、ポートを指定しない）と UDP 5353（`<identifier>.lan.udp.mdns`）の 2 本、共有の端末の接続の設定の探索の節に UDP 5353 の 1 本を出す。どれも受信・許可・この実行ファイル・プライベートとドメイン・ローカル サブネット。規則の値と管理者の PowerShell（追加・削除）を出してコピーでき、規則の有無（無い・ある・競合＝同じ名前の違う規則・確かめられない）を読むだけで出す（開いたときだけ PowerShell で読む。昇格しない）。候補が 0 件のときは案内へ誘う。この PC で読み取りを動かし、規則が無い状態で 2 本とも「無い」と出ること（約 3 秒）、OS の mDNS の規則の値が読めることを確かめた。未確認: 規則を実際に足した後の「ある」の表示と別の PC からの疎通、グループ ポリシーの環境。UAC で規則を足す段階 2 は未実装。

承認の口・状態・制限・記録（段階 3 A1、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §5.4）: `crates/scada-server` に照合の番号による登録の server の側を足した（Rust だけ）。`POST /api/v1/pairings` と状態・明かし・一致・中止の口（loopback と LAN、申し込みの後は `Authorization: Pairing <token>`）、core の承認・拒否・一覧と変化の watch、承認と端末の一致の両方が揃ったときだけ鍵を出す状態、同じ接続元の 2 件目は前を `superseded`・全体 8 件・10 分に 3 回で 5 分の締め出し、`terminal-log.db` の試み → `terminals.json` → 確定の記録と起動時の照合（失効も同じ記録を通る）。端末の側（A2）、Tauri の命令と画面（A3・A4）、符号の口の削除（A5）はまだで、今の登録は符号のまま。

端末の申し込みと「一致」の確定（段階 3 A2、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §5.4.5）: 共有の端末の側を足した（Rust と TS の型、画面は A4）。最初の接続は TLS の握手だけで指紋を記録し、以後の口は受けた指紋に固定する（途中で証明書が替われば捨てる）。利用者の一致まで設定・指紋・鍵を保存せず、申し込みの口しか送らない（一致の前の鍵は `pairing_protocol` で捨てる）。時間切れは端末の時計で 2 分。成立の後は控え（`server-connection.keys.json`）→ 新しい鍵（アカウント `<serviceId>/<terminalId>`）→ 設定（`shared` に `terminalId`）→ 旧い鍵の削除の順で保存し、途中で止まれば次の起動で片付ける。片付けられない控えがある間の申し込みは `pairing_cleanup_pending`。接続は次の起動から。Tauri の命令 `server_pairing_start`・`_state`・`_confirm`・`_cancel`（Editor だけ）。承認の命令と画面（A3）、申し込みの画面（A4）、符号の口の削除（A5）はまだで、今の登録の符号も並んで使える。

server の承認待ちと承認の小窓（段階 3 A3、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §5.4.7）: Tauri の命令 `server_pairings`（両方の窓）・`server_pairing_approve`・`server_pairing_refuse`（Editor だけ、運用のフェーズは core が `auth_unavailable`）を足し、承認・拒否は画面に出した申し込みの `pairingId` だけに効く（古い画面の操作は `pairing_unknown` で何も変えない）。server の状態の窓に承認待ちの一覧と承認の小窓（番号を大きく、既定のフォーカスは拒否、時間切れ・差し替えで承認できない、明かし待ちは番号を出さない）、上端に「承認待ち n 件」（Runtime では Editor を案内）、失効の答え（#527）の記録の有無の文。符号の口の削除（A5）はまだ。

共有の端末の承認の申し込みの画面（段階 3 A4、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §5.4.5・§5.4.7）: 接続の設定の URL の欄の下に「承認で登録する」を足した（TS と Svelte だけ）。探索の候補か URL の server に申し込み、server がまだ番号を出せない間（明かし待ち）は番号も一致も出さず、両方の画面で見比べられるときだけ番号を大きく出して「server の画面の番号と同じですか」と問う（既定のフォーカスは中止）。一致・中止は画面の申し込みの `attempt` を渡し、読み直しが別の申し込みを返したら差し替わったとして付け替えない。読み直しは 1 秒ごとで、要求の順の番号と窓の世代で古い答え・閉じる前の答えを書き戻さない。窓を閉じると申し込みを中止する。登録できたら接続の設定を読み直し、端末の id を出す。終わりの文（拒否・時間切れ・不一致・差し替え・締め出し・片付け待ち・期限後の登録と保存の失敗の失効の案内）と前回の未完了の案内。符号と指紋の手入力の欄は A5 まで残す。

登録の符号と手入力の欄の削除（段階 3 A5、2026-12-09、[設計](../design/runtime/scada-server-terminal-connection.md) §5.4.1 の 2・§5.4.10）: 共有の端末の登録を承認だけにした。scada-server の登録の符号（発行・`POST /api/v1/terminals/register`・`enrollment_refused`）、Tauri の `server_register`・`server_enrollment_code_issue`、画面の符号の節・符号の登録の欄・serviceId と証明書の指紋の手入力の欄を外した。接続の設定は承認で受けた serviceId・指紋・端末の id を読むだけで出し、手で保存できるのは URL の変更だけ。A5 より前に符号で登録した端末（`terminalId` の無い設定）はそのまま動く。実機の 2 台での確かめは、承認による登録・失効などを 2026-12-10 の受入で済ませた（次の段落）。段階 1〜3 をまとめて確かめる手順は [案 A の実機の受入](case-a-stage3-acceptance.md)（2026-12-10 に実施、結果は次の段落）。

案 A 段階 1〜3 の実機の受入（2026-12-10、[記録](case-a-stage3-acceptance.md) §4）: 実機の Windows 2 台（A と Hyper-V の VM の B）で、承認による登録・締め出し・失効、B の読取りの server の中継と server 経由の書込み（Editor でも中継する E1、E2 の表示）、A を止めたときに B が書けないこと、札が B に効くことを確かめて合格。段 29〜31（札の控えからの復元と照合待ちの掛け直し）と mDNS の探索（B の網がパブリック）は未実施。

警報サーバー連携の実機の受入の手順と記録の様式（#480 P6b-6、2026-12-11、[手順と記録](p6b-alarm-server-acceptance.md)）: 設計 §8 の 13 項目と P6b-5 の暫定 Engine の扱い・切替・共有の端末への配信、競合の段を 43 段にまとめた。**実機の受入は未実施**（手順のみ）。

札の掛け外しの利用者の確認 3b（2026-12-18、[設計](../design/runtime/tagout-operator-identity.md) §3・§4・§6・§8）: 運用では、札の掛け外しに `scada.equipment.operate` を持つ名前つきのロール（管理者・Editor・閲覧者）のログインを求める。ゲストと知らないロールは権限があっても断る。server を動かす端末は同じ PC の host が確かめ、書込みの排他の後に認証の lock の下で確かめ直して記録する。共通認証ありの server は共有の端末の証明（`X-Scada-Desktop`）を、排他の前と後に 5 秒の上限で確かめる。証明がない要求と申告だけの要求は断る。共通認証なしの server は、端末の申告（本文の `claimedBy`）を「端末の申告」として記録する。確かめた利用者の区分と ID を札と履歴に残し、本人は区分と ID で判定する。運用の設備への書込みも、同じ判定（`may_operate`）でゲストと知らないロールを断る。開発・初期設定の書込みと掛け外しはログイン不要のまま。断りは既存のコード（`alarm_permission_denied`・`alarm_session_expired`・`auth_unavailable`）と札の画面の文。3c（同日）で、掛ける・外す小窓に操作する利用者を出し、運用でログイン・権限が無い（ゲスト・知らないロールも）ときは送信を止めて理由を出す（判定は host の `may_operate` の答えを `auth_resolve` の `mayOperate` で受ける）。小窓を開いた後に利用者が替わったら送らずに閉じる。札の印・一覧・履歴は端末の申告に「（端末の申告）」を添える。運用手順書の「ログインなしで掛け外しできる」の注意は、§7.4 の条件（server と全共有端末の更新か失効）が済むまで残す。実機（別の PC と実際の Hub の共通認証）は未確認。

server の自動の処理の定義 S10b A1（2026-12-19、[設計](../design/runtime/server-automation.md) §4.1・§4.2・§5）: Project に任意の `automations`（処理の配列。合図は bit の立ち上がり・立ち下がり・値の変化・周期か時刻のタイマ、処理は書込みと表示の要求だけ）を足し、Rust と TS で同じ検証をする（§4.2 の箇条。書込先が合図のタグなら警告）。タグの型は Hub のカタログを引数に取る別の関数で確かめる（A2 の適用で呼ぶ）。共通の契約 `examples/automation-cases.json`（Project 42 件・型 22 件）。engine・server への適用・画面は未実装（A2・A3）。schemaVersion は据え置き。

server の自動の処理の台帳と適用 S10b A2-1（2026-12-19、[設計](../design/runtime/server-automation.md) §4.2・§4.8〜§4.10・§5）: server の profile に `automation.db`（適用済みの定義・受付中の実行・実行記録・止まった処理・タイマの最後の時刻）を足し、ServerCore に定義の適用の入口を作った（A1 の検証 → Hub のカタログで型、届かなければ断る → 受付中の実行の予約 → revision を上げて保存、適用した利用者と `hub_id` を残す）。画面は A3-2・A3-3。

server の自動の処理の engine S10b A2-2〜A2-4（2026-12-19、[設計](../design/runtime/server-automation.md) §4.3・§4.4・§4.9〜§4.12）: 適用済みの定義を server が動かす。bit の立ち上がり・立ち下がり、値の変化、タイマの合図で、定数か別のタグの値を中継を通して書く。上限を超えた処理だけを止め、再起動をまたいで保つ。ハンドシェイク付きの処理は、結果を `done`（失敗は `errorCode` → `ng`）で返し、要求が落ちるのを待って落とす。server が途中で落ちても、受付中の実行の行から続け、処理も結果の bit も二度書かない。表示の要求（D）・バッチ記録（B）・レシピ（C）は未実装。模擬の Hub だけで確かめ、実 Hub・PLC では未検証。

server の自動の処理の命令 S10b A3-1（2026-12-19、[設計](../design/runtime/server-automation.md) §5）: 状態と実行記録の読み出し、停止・再開・後始末のやり直し、保存済みの Project からの適用を Tauri の命令にした（server の端末だけ）。変える命令は、運用では管理者だけで、適用・停止した管理者の名前を台帳に残す。状態には、受付中の実行・止まった処理のほか、立ったままで受けていない要求と、結果不明のままの実行を出す。

自動の処理の Runtime の画面 S10b A3-2（2026-12-19、[設計](../design/runtime/server-automation.md) §5）: server の端末の Runtime の上端に、止まった処理・結果不明・後始末の失敗・要求が落ちない・受けていない要求・別の Hub を出し、押すと開く窓で、適用中の処理と実行記録を見て、管理者が停止・再開・後始末のやり直しをできる。実 Hub・PLC と Windows の実アプリでは未検証。

自動の処理の Editor の画面 S10b A3-3（2026-12-19、[設計](../design/runtime/server-automation.md) §5）: 編集モードの作業タブ「自動の処理」で、処理の追加・複製・削除・有効の切替と、合図・PLC への応答・書込み・1 分の上限の編集ができる。保存した後に「server へ適用」を押し、適用中の定義との違いを確かめると、server が処理を動かし始める（運用では管理者だけ）。画面の切替（D）・バッチ記録（B）・レシピ（C）は未実装。実 Hub・PLC と Windows の実アプリでは未検証。

バッチ記録 S10b B1〜B5（2026-12-31、[定義と読取り](../design/runtime/server-automation.md) §4.1・§4.5・§5、[控えと送り直し](../design/runtime/batch-record-queue.md)）: 合図を受けてタグの値を読み、台帳に控えて PLC へ `done` を返し、後から Hub の DB Command で登録するところまで作った（模擬の Hub で確認）。定義は `automations` の処理の種類 `batchRecord`（B1）。server は、タグを組に分けて読み（B2）、適用で DB Command の版と型を固定して登録の結果を区分する（B3-1）。DB 操作専用キーを server の端末の Editor で登録すると適用できる（B3-2、Hub が同じ PC にあるときだけ）。Editor の「自動の処理」で定義を編集できる（B4-1）。適用の前に、DB Command との照合とタグの試し読みができる（B4-2）。Runtime では、バッチ記録の理由を文で出し、結果不明の実行の控えた内容と調べ方を開ける（B4-3）。server は値を控えてから `done` を返し、DB へは後から古い順に送る。DB や Hub が止まっている間は控えに溜め、結果不明と重複は保留にする（B4-4a）。DB Command が無人の送り直しを認めていれば（Hub の alpha.13 から）、結果不明は同じ値で送り直す。中身が同じと Hub が答えた重複は記録済みにする（2026-12-30）。保留を片付ける管理者の操作は server 側だけがある（B4-4b）。台帳を控えから戻すと、管理者が再開するまで送信を止める（B4-4c）。件数・理由・保留の一覧と操作・再開は、server の端末の Runtime の「自動」の窓でできる（B4-5）。Editor には、応答の欄がそろったバッチ記録のテンプレートと、PLC の担当者へ渡す信号表（Markdown）の保存がある（B4-6）。server の端末の Runtime の「自動」の窓で、Hub の Dataset から記録の一覧を見て、管理者が CSV に保存できる（B5、[設計](../design/runtime/batch-record-list.md)）。遅れて届く応答を見分ける済んだ番号 `doneId` を足し（[設計](../design/runtime/batch-done-id.md)）、隔離した Hub・PostgreSQL・模擬の PLC での受入は合格した（B6・E4、2027-01-01、[記録](batch-record-acceptance.md)）。実 PLC・画面を通した結合・停電・24 時間の運転は未実施で、終わるまで現場では使わない。

自動の処理の実行記録の保持（2026-12-19、[設計](../design/runtime/server-automation.md) §4.8）: `automation.db` の `runs` は新しい 10 万件を残し、古い行を起動時と新しい 100 件ごとに消す。処理中・受付中の実行・起動の回数を数える間の行（約 2 分）・処理ごとの最後の結果の行は残す。

札掛けの書込みの検査 T2a（#315、2026-12-08、[設計](../design/runtime/equipment-tagout.md) §10 の「T2a で決めたこと」）: server の復元の入口（置き場の印 `tagout.restore`、Editor の `server_tagout_restore`。印がある間は再起動しても照合済みまで `tag_unknown`、#490）、端末の host が機器と書込先を解決した後に server の `tagout/check` へ問い合わせ、`tagged_out`（札を添える）・`tag_unknown`（届かない・時間切れ）で送らずに拒む検査、一括の `tagged_out` は次の行へ・`tag_unknown` は残りを止める規則を足した（Rust だけ）。`RUNTIME_TAGOUT_ENFORCED` は `false` のままで、Runtime の掛け外し・小窓の文・オーナーの受入の試験と e2e は T2b。

札掛けの書込みの検査 T2b（#315、2026-12-08、[設計](../design/runtime/equipment-tagout.md) §10 の「T2b で決めたこと」。T2 はこれで完了）: Runtime の札の掛け外しを有効にし（`RUNTIME_TAGOUT_ENFORCED` を消した）、小窓・一覧の注記を §7 の文にした。`operation_view` が書込みと同じ札の検査を割付の外部名ごとに行い、確認の小窓の前に札の行（`tagged_out` と札）・server を使えない理由（`tag_unknown` と `tagUnknownCause`）を出す。書込みの答え・一括の行に札の中身と元の理由を出す。応答を失った掛け外しは小窓を開き直しても送り直さない。オーナーの受入の試験（2 台の端末での 3 経路の送信 0 件、server を使えないとき、別 Project の共通の書込先、#505 の掛け直し、scada-server core §6 の (1)〜(4)）と e2e を足した。本物の Hub と 2 台の端末では、2026-12-08 に隔離した試験用のタグで機能確認をした（[記録](s9b-5-tagout-two-terminal-acceptance.md) §4）。受入は未完了: B から Hub に届かず、B からの実際の書込みの経路と札による送信の拒否の切り分けは未検証。別の停止の手段が無かったので、現場の受入・供用の判定には使えない。段 32 は、照合待ちの間に画面から札を掛け直す入口が無く不合格（server は受ける）。

札掛けの server の側（#315 T1a、2026-12-07、[設計](../design/runtime/equipment-tagout.md) §10 の T1 で決めたこと）: `crates/scada-server` に札の表と履歴（置き場の `tagout.db`）、掛ける・外す・一覧・送ってよいかの確かめ・照合済みの記録の core の口、購読への反映を足した。機器と書込先は掛ける端末が申告し（2026-12-07 ユーザーの選択）、確かめは機器の id か書込先の外部名で当てる。DB の消失・古いバックアップは照合待ち、読めない DB はそのままで、どちらも `tag_unknown`。掛け外しは開発・初期設定のフェーズだけ（利用者「未ログイン」）。`tagout.rs` の単体試験と `tests/tagout.rs` で確かめた。T1b1（2026-12-07）で HTTP の口（`/api/v1/tagout`・`/place`・`/remove`・`/check`・`/history`、端末の鍵が要る）と、`ServerClient`（埋め込みと HTTP の両方）の札の口を足し、契約の試験を両方の client で通した。T1b2（同日）で端末の Tauri の command（一覧・履歴は両方の窓、掛け外しは Runtime、照合済みの記録は Editor の server の端末）を足し、掛けるときの機器番号と書込先は host が適用中の Project から解決する。T3a（#491、同日）で札の変化の知らせ（`tagout_changed`）と TS の札の層、T3b（同日）で機器の小窓の段 1 の左の札の欄（札のボタン・札の印・「札を確かめられません」）、掛ける・外す小窓（§7 の注記つき）、札の間と札を確かめられない間に操作の行を押せなくする表示、Editor の模擬の札（模擬の書込みも単発・一括の行ごとに `tagged_out` で拒む）を足した。`e2e/tagout-simulate.spec.ts`（両テーマ）と `e2e/runtime-mode.spec.ts` の `the faceplate's tag-out`（モックの IPC）で確かめた。Runtime の書込みを止める判定（host の検査）は T2 で、T3b の表示は写しに基づくだけ。そのため T2 の受入までは Runtime の掛け外しを送らず、小窓に理由を出す（#492 オーナー）。T4a（同日）で Runtime の上端の「札 n」（0 件も出す。届かない・読めない・照合待ち・知らせを受けられないときは「札: 確かめられません」）と札の一覧の窓（機器番号・名称・掛けた人・掛けた端末・時刻・理由。適用中の Project に無い機器の札と別の Project の札を先頭に区分の文つきで出す、行の「外す…」から T3b と同じ外す小窓）を足した。`src/lib/tagout-list.test.ts` と `e2e/runtime-mode.spec.ts` の `the top bar's tag list` で確かめた。T4b（同日）で工程図の上の札の印（札の機器の Symbol の配置の右上、埋め込みの画面・画面の小窓の中も。札の形と「札」の文字、`aria-label`「札: 掛けた人・理由」）と、札の機器を指す画面の上の入力（Symbol の中の数値・切替スイッチ・画面直下の表のセル）の押せない見た目（押すと入力の小窓で札の理由）、選んで一括の札の機器の行（箱の見た目、確認の小窓で「書けない」として要求から外す）を足した。札を確かめられない間は札の無い機器の入力も押せない。写しは Runtime の上端（T4a）と Editor の模擬の札の 1 つずつで、編集モードの本体・ミニマップには出さない。`src/lib/tagout-marks.test.ts`、`e2e/tagout-simulate.spec.ts`（両テーマ）、`e2e/runtime-mode.spec.ts` の `T4b` で確かめた（埋め込みの画面の中の印はブラウザでは未確認）。T4c（同日、T4 はこれで完了）で Runtime の操作履歴の窓に区分「札」を足し、server の札の履歴（`tagout_history` を照会のたびに上限の 1000 件まで読む）から適用中の Project の行を期間・機器で絞って、掛けた・外した・掛け外しを拒んだ（理由のコードの文つき）・照合済みの記録を、時刻・機器・利用者・端末・理由で操作の行と時刻の新しい順に並べる。上限に達したら古い札の履歴を出していないと書き、札の履歴を読めないときは操作の行を出したまま理由を出す。`src/lib/tag-history.test.ts` と `e2e/runtime-mode.spec.ts` の `T4c` で確かめた。未着手: T2（端末の書込みの検査）、履歴の保持の上限。実機（Windows・WebView2）の端末間の知らせは未確認。

計器の小窓 F4b（#311、2026-12-05、[仕様](../design/runtime/instrument-faceplate.md) §1）: 機器の小窓を細長い 1 列の盤面に組み替えた（保存形式は変えない）。上から 札掛けの欄（空欄）と状態の札（`badge`）→ 機器番号と名称 → 警報の灯（`alarm`）→ 縦の棒と印（`marker` は `on` の棒の目盛）→ 数値の行（`scale` を持つ number slot、`label`・値・単位）→ 横の棒（`hbar`）→ モードのボタン（ボタンを持つ bool・state slot）→ モードの灯（`lamp`）と制御の形式（`text`）。`scale` を持つ slot が無い種別は段 1・2・3・操作のボタン・段 8 だけの操作の盤面。灯・札は Good の値だけで点け、Bad・未接続・Stale は消灯にせず破線の枠と「!」で出す。段 5 の書ける行を押すとその行の下に今の操作の部品（入力・▲▼・設定・確認の小窓・書ける条件）が開き、盤面に出ない書ける slot（`scale` の無い数値・未採用など）は盤面の下の「その他の操作」に残す。読取の一覧は外し（2026-12-05 オーナーの決定）、機器の小窓の既定の幅は 320px、高さは盤面の中身に合わせる（寸法を変えたら以後は合わせない）。色は Banto のテーマの変数。段 9「詳細」は F5a（下の段落）。`faceplate-panel.test.ts`・`e2e/faceplate-panel.spec.ts`（両テーマ）で確かめた。

計器の小窓 F5a（#311、2026-12-05、[仕様](../design/runtime/instrument-faceplate.md) §3・§4）: 機器の小窓の段 9 に「詳細」を足し（すべての機器）、押すとチューニングの窓を開く（保存形式は変えない）。窓は小窓と同じ管理（`PopupKind` の `tuning`、合計 4 枚・前面化・Esc・×・位置と寸法は保存しない、cost は 0）で、既定は 960×560（表示域の 9 割まで）。同じ機器の窓が開いていれば前面へ出す。開いた小窓の配置（操作の要求に使う配置）を引き継ぎ、一覧から開いた小窓の「詳細」は読むだけ。左は項目の表（No.・項目・データ・単位、読むだけ）と「基本」（`scale` を持つ number slot と `write.input` を持つ slot）・「全体」（採用した全 slot）のタブ、選んだ行の `description`（クリック・上下キーで選ぶ）。`scale` を持つ slot の無い機器は「全体」が既定。右は小窓と同じ盤面（操作の host があれば `EquipmentOperationRows`、無ければ `EquipmentFaceplatePanel`）と「閉じる」で、窓の中に「詳細」は出さない。模擬の表示は出さない。中央のトレンドの列は F6 で足す。`tuning-table.test.ts`・`preview-popups.test.ts`・`e2e/tuning-window.spec.ts`（両テーマ）・`e2e/runtime-mode.spec.ts` の F5a で確かめた。

計器の小窓 F5b（#311、2026-12-05、[仕様](../design/runtime/instrument-faceplate.md) §3）: チューニングの窓の項目の表で、書ける数値の行（`write.input` を持つ number slot で Good の値を持ち、右の盤面の操作の行が今押せるもの）のデータの欄を、クリック・選んだ行で Enter か F2 で入力欄にした（保存形式は変えない）。Enter か「設定」で右の盤面の `EquipmentOperationRows` に渡し、同じ入力の検査・確認の小窓・権限・`write.when`・実行記録を通る（足したのは部品の `canEditInput`・`submitInput` だけで、新しい書込みの経路は無い）。検査の誤りはセルの下に出して確認へ進まず、Esc で表示に戻る。確認を閉じると焦点は表へ戻る。書けない行・Good でない値・読むだけの窓（配置なし・操作の host なし）は今の表示のままで入力にならず（`aria-readonly`）、書ける欄だけ入力欄に似せた枠で示す。`e2e/runtime-mode.spec.ts` の F5b（モックの host で送信を数える）と `e2e/tuning-window.spec.ts`（Editor の止まった盤面では入力にならない、両テーマ）で確かめた。

計器の小窓 F6a（#311、2026-12-05、[仕様](../design/runtime/instrument-faceplate.md) §5）: チューニングの窓の中央にトレンドの列を足した（`scale` を持つ採用した number slot がある機器だけ。保存形式は変えない）。上にペンの選択（チェック・色の見本・単位、既定は全部）と「開始」「停止」「クリア」、状態（開始の前・収集中・停止中、開始の時刻、点数）。「開始」から窓を開いている間だけ、1 秒ごとに今の読取の値を端末で貯め（1 ペン 3,600 点まで、超えたら古い方から捨てる。Good でない値は線を切る）、`@banto-industrial/trend` の `TrendChart` に観測点の系列（`kind: "samples"`）で描く。値の時刻は窓が値を取った時刻（設計を改めた）。色はテーマのグラフの色の枠を宣言の順で、縦軸は 1 本目が左・2 本目が右で各ペンの `scale`。表示の幅は既定 2 分で今を追う。窓を閉じると捨てる。既定の窓の寸法を 1240×600 に広げた。記録のペン（履歴から過去を描く）は F6b で、今は記録している slot も「この窓で収集」になる。`tuning-trend.test.ts`・`preview-popups.test.ts`・`e2e/tuning-window.spec.ts`（両テーマ）で確かめた。未確認: 実 Hub の値の更新での描画、WebView2、長時間（3,600 点）の負荷。

計器の小窓 F6b（#311、2026-12-05、[仕様](../design/runtime/instrument-faceplate.md) §5）: チューニングの窓のトレンドで、記録している slot（割り付けた外部名が記録の context の 1 つの系列の `label` に当たる slot）を「記録」のペンにし、常時表示（#359）の制御部で開いたときから過去 1 時間を描いてライブで右へ伸ばす（保存形式は変えない）。制御部の `LiveTrendShow` に任意の `definition`（その場の定義。Project の保存トレンド定義の代わり）を足し、同じ object の間は読み直さない。`LiveTrendHost` に `context` を足した（制御部の `onContext`）。小窓の `live` は運転表示（Runtime・デスクトップの Editor の運転表示）の `PreviewPopups` から渡し、編集の表示プレビュー・ブラウザでは無いので全部「この窓で収集」。窓は常時表示の配置と同じ同時 4 枚の上限に数える。ペンの選択に「記録」「この窓で収集」を出し、記録の停止・上限・失敗は列の上に文で出す。`tuning-trend.test.ts`・`live-trend-controller.test.ts`・`e2e/live-trend.spec.ts` の F6b（IPC の模擬で購読と 1 時間の読取）で確かめた。未確認: 実 Hub・実記録での描画と、同時 4 枚を超えたときの見え方。

計器の小窓 F6c（#311、2026-12-05、[仕様](../design/runtime/instrument-faceplate.md) §5）: チューニングの窓のトレンドに「縦軸」と「収集中一覧」を足した（保存形式は変えない、窓の間だけ）。「縦軸」はペンごとの最小・最大の欄で、「適用」で部品の縦軸（`yMin`・`yMax`）を替え、数でない・最小が最大以上なら誤りを出して変えない。「既定に戻す」で `scale` に戻る。「収集中一覧」は全チューニングの窓のうち「この窓で収集」が収集中のもの（機器番号と名称・開始の時刻・点数）を出し、「前面へ」でその窓を前へ出し、「停止」で止める（`tuning-collections.svelte.ts`）。停止・窓を閉じる・窓で集める slot が無くなると外れる（最後の場合は窓の収集も止める。「クリア」は点を消すだけで一覧に残る）。ペンが 3 本以上のときは 1 本目に「左の目盛」、3 本目以降に「目盛なし」を名前に付け、列の上に左右の目盛の持ち主と、目盛なしのペンは凡例の実値で読む案内を出す（レビュー対応）。罫線間隔（自動・1 分・5 分・10 分）は、`@banto-industrial/trend` を trend-v0.3.0 に上げて `TrendChart` の `timeStepMs` で 2026-12-06 に足した（細かすぎて部品が自動に戻したときは案内を出す。`e2e/tuning-window.spec.ts` の罫線間隔）。`tuning-trend.test.ts`・`tuning-collections.test.ts`・`e2e/tuning-window.spec.ts` の F6c で確かめた。

計器の小窓 F6d1（#311、2026-12-06、[仕様](../design/runtime/instrument-faceplate.md) §5）: チューニングの窓のトレンドに「CSV 出力」を足した。描いている範囲の表示中のペンを、時刻・値・品質の列で書き出す（BOM 付き UTF-8）。窓で集めたペンは貯めた点を、記録のペンは `LiveTrendHost.read` で生の値を読み直して出す（系列 1 本・2,000 点・1 時間以内に分けた問い合わせ。上限を超えたら区間を半分に分けて読み直す。返事が揃わなければ誤りを出して書き出さない）。`tuning-trend-csv.test.ts`・`e2e/tuning-window.spec.ts`（収集のペン）・`e2e/live-trend.spec.ts`（記録のペン）の F6d で確かめた。

状態の点滅（#310 第1段、2026-12-03、[仕様](../design/graphics/bool-text-colors.md#点滅310)）: 状態の行（機器種別の slot の `stateDisplay` の各行・`otherwise`、`boolDisplay` の true／false、画面直下の Text と表のセルの `boolDisplay`）に任意の `blink: true` と 2 つめの色 `blinkColor` を足した（schema・TS・Rust・共通の契約 `examples/state-blink-cases.json`・サンプル `demo-water.project.json` の故障）。その状態のあいだ、状態の文字と追従する図形・配管・分岐の点・表のセルが、警報の小札と同じ 1 秒・`steps(1, end)` の拍で点滅する（2 つめの色が無ければ同じ色の α 0.35）。拍は端末で 1 つで、`animationstart` で開始時刻を文書の時計の原点へ揃え、警報の小札・未確認の下線と同じ位相になる。取得不能は点滅せず取得不能の色。編集モードと `prefers-reduced-motion: reduce` では止めて破線の枠の印、表示プレビュー・運転表示では点滅、印刷は点灯側。第2段で、機器種別の編集画面（state の各行・該当なし・bool の true／false）と、画面直下の Text・表のセルの bool の表示の編集欄に「点滅」の選択と 2 つめの色を足した（`e2e/state-blink-edit.spec.ts`）。`state-blink.test.ts`・`e2e/state-blink.spec.ts`（両テーマ、animation を止めて点灯側・消灯側）で確認。Tauri 実機（WebView2）は未確認。schemaVersion は据え置き。

運転表示の印刷（#314、2026-12-23、[仕様](../design/graphics/operator-print.md)）: 運転表示の上端のバーの「印刷」と、画面切替ボタンの行き先「印刷」で、ヘッダー・主画面・フッターを画面名と日時を付けて A4 横 1 枚に刷る。値は押した時点で止め、色は画面のまま、権限は求めず記録も残さない。印刷の窓を開いている間は値と警報の表示が止まるので、開く前にバーで断る。デスクトップ版の実機での印刷は未確認。

上流の Hub の起票 3 件の取り込み（2026-11-26）: banto-industrial を main `99b0b9c3`（v0.3.0-alpha.4 の後、タグなし）へ上げた。#1293（#1344）で tagclient の `WriteRejected` が送る前の拒否だけになり、502 `write_failed` が `WriteFailed` に分かれたので、`classify_write_error` を `WriteRejected` → `not_sent`、`WriteFailed` → `failed` に直し、誤りの `audit_id` も記録へ残す（設計 §5）。#1294（#1345）の Live 中の ping は tagclient の中で閉じていてコード変更なし。#1295（#1349）の `HubStatus.hub_id` はまだ使わない（警報の接続先の識別、`alarm-stage3-design.md` §5.2 を直すときに使う）。実 Hub（このPCは 0.3.0-alpha.1）での確認は未実施。

上流の Hub のローカル管理モードへの改名の取り込み（2026-12-03）: banto-industrial を main `2fdca231` へ上げた。#1389・#1390 で試運転モードがローカル管理モードへ改名され、bootstrap が叩く経路が `/api/local-admin/status`・`/api/auth/grant/localAdmin` になった。コード変更なし。旧い Hub（改名前）とは初回接続・キーの再発行ができないので、Hub と同時に配る。実 Hub での確認は未実施。配布時の受入（#429 のオーナーのレビュー）は、同じ版の Hub を隔離したテスト環境で次を分けて確かめる: ① キーのない Editor が新しい status／grant の経路で読み取り用キーを発行し、テストタグを読める。② 同じ Windows ユーザーと接続先で再起動し、キーを再発行せずに読める。③ 別のプロファイルの無効なキーから再発行できる。今のネイティブ試験の既存キーの再利用は模擬 Hub へ先に `adopt_manual_key` する構成なので、① の発行経路や Windows の資格情報の保管は確かめていない。Runtime の接続は引き続き発行しない経路。

Hub の書込み契約の確認（2026-11-20、[設計](../design/runtime/operation-stage3-design.md) §11-8）: banto-industrial を `v0.3.0-alpha.3`（`6a08efbb`。#1224 の `capabilities` を含む）へ上げた（lock は banto-industrial の 2 件だけ）。`operation_write`・`operation_view` は読み用キーで `GET /api/v1/status` を取り、`write_contract_v1` が無い・取れないときは `hub_unsupported`。書き用キー（O2c）が無いので、契約のある Hub でも `no_write_key` で送らない。実 Hub（このPCは 0.3.0-alpha.1）での確認は未実施。

O2c-1（2026-11-20、[設計](../design/runtime/operation-stage3-design.md) §7）: 同じ中身の拒否を、その slot の最新の行へ 60 秒の内はまとめ、`repeat_count` で数えるようにした（`OperationLog::refuse`）。小窓の照会はまだ件数を出さない。書込み状態・最小間隔・書き用キー（O2c-2〜4）は未実装。

O2c-2（2026-11-20、[設計](../design/runtime/operation-stage3-design.md) §7）: 端末の書込み状態（`ready`・`stopped`・`key_invalid`）を `operations.db`（形式 2）に保ち、Hub の 403 `key_tripped` で停止、401 でキー無効にする。再開（`stopped` だけ）とキー再登録の口を host に足した。書込みの最小間隔（既定 1 秒、`too_soon`）を足した。画面の再開ボタン・間隔の端末設定・書き用キー（O2c-3・4）は未実装で、製品は書き用キーなしで送らない。

書込みの最小間隔の見直し（2026-12-17、#561、[設計](../design/runtime/operation-stage3-design.md) §11-10）: 既定をなしにした（O2c-2 では 1 秒）。0（なし）も保存できるよう `operations.db` を形式 9 にした（Editor を開いただけでも上がり、前の版では開けない。初めて開く前の控えは[受入手順](real-hub-o4-write-acceptance.md) §2.2）。旧版の Hub（v0.3.0-alpha.7 以前）を残す構成では、更新後の最初の操作の前に、書込みの経路と間隔を確かめる（Hub はほかの経路と合わせて数えるので、間隔だけでは上限を防ぎ切れない）。自動の Action の上限（#561 の 1）は S10b と一緒に行う。

O2c-3a（2026-11-20、[設計](../design/runtime/operation-stage3-design.md) §7）: host に書き用キーを足した。秘密は keyring（`temp-scada-hub-write`）、組にした接続先は `operations.db`（形式 3）に持ち、読み用の接続先と違えば `hub_mismatch`。登録・削除・読込みの関数まで。Tauri の command・権限・画面（O2c-3b・O2c-4）は未実装で、製品はまだ書き用キーを読まず送らない。

O2c-3b-1（2026-11-20、[設計](../design/runtime/operation-stage3-design.md) §7）: 送信に使った書き用キーの世代（keyring の項目 id）を送信枠に持たせ、結果で書込み状態を変えるのはそのキーがまだ登録されているときだけにした（登録し直した後に返った前のキーの 401・trip が `ready` を上書きしない）。確かめた後、送信のタスクを起動する前にキーが変わったら（送信枠を取るときと起動の直前の 2 回照合する）`key_changed` で送らない。Tauri の command・権限・画面（O2c-3b-2・O2c-4）は未実装。

O2c-3b-2（2026-11-20、[設計](../design/runtime/operation-stage3-design.md) §7）: Runtime の窓に書き用キーの command を足した（状態の照会・登録・削除・書込みの再開）。変える 3 つは開発・初期設定ではログイン不要、運用では Admin だけ。書込み・照会は要求のたびに keyring からキーを読むので、契約のある Hub にキーを登録すれば製品から送るようになる。画面（O2c-4）は未実装で、Tauri 実機・実 Hub・Windows の資格情報マネージャーでの確認は未実施。

O4d（2026-11-20）: 実 Hub の安全番地での書込みの受入の手順書（[real-hub-o4-write-acceptance.md](real-hub-o4-write-acceptance.md)）と受入用 Project（`examples/real-hub-write.project.json`）を用意した。2026-11-20に実機で受け入れ、書込み・読み戻し・元値への復帰・拒否の経路・任意の3.8は合格、2-3の「送信中」の表示は未観測（同文書§6）。同日、O0の実機の受入を行い、項目はすべて合格（Editor の窓の正の向きの確認、警報の発報・ブザー・ACK・復帰を含む）。`auth_setup` はユーザー判断で O0 の受入から外し、認証の作業の再開時へ移した（[real-hub-o0-runtime-acceptance.md](real-hub-o0-runtime-acceptance.md)）。

## 未確認・残課題（2026-11-20）

機能ごとの実装と検証の記録は下の各節にある。ここには、実装後に残っている未確認の点と見送りを集める。

- 実機・実Hub: O0・O4 の受入（[O0](real-hub-o0-runtime-acceptance.md)・[O4](real-hub-o4-write-acceptance.md)）で、release 実機の Runtime mode・実Hubへの書込み・警報の発報とブザーと ACK を確かめた。それ以外は Banto v7.0.0（#163）以降ほぼ未確認（運転表示・トレンド履歴の窓・CSV 取込み・A6・多角形）。Banto v7.6.0／v7.7.0 の認証 DB の migration（0012・0013）は実機の DB で未適用。実ベンダーの CSV（Shift_JIS は単体試験のみ）、実Hub への A7 の CSV 取込みも未確認。
- 操作（段階3）: 実機のディスク障害、重なった小窓での確認の小窓の前後、実Hub購読中の Editor の動作（vitest のみ）、編集キャンバスへの模擬値の重なり。O4 の 2-3「送信中」は未観測。
- 警報の位置づけ（2026-12-02）: 上流の決定（banto-industrial#725、2026-11-24 決定・2026-12-02 細部承認）で、運転の警報は別の警報サーバーが持ち、SCADA は表示と確認になった。段階3の製品 host の Engine・警報 DB・端末の排他は警報サーバーができるまでの**暫定**として残し、新しい判定・機能（Shelve・変化率など）は足さない。SCADA に残るのは表示・ACK の要求・端末のブザー・定義を配る操作。コードは変えていない。[影響の洗い出し](../reviews/alarm-server-decision-impact-2026-11-25.md)§4a、[段階3の警報設計](../design/runtime/alarm-stage3-design.md)§2。
- 警報: 端末設定のダイアログ・取り込んだ音の再生・Admin での拒否は実機で未確認。3-C3a の、未記録件数が 1 件以上で失敗中の停止 → 次回起動の `unknownPeriod` は単体試験のみ。実 runtime での削除の間隔（5 秒・1 時間）と 1 万件削除の所要時間・評価の遅れは未測定。現況が読めないときと監視中でないときが同じ null になる。BUSY のときは書込みごとに評価が最大 5 秒止まる。3-D1 の Symbol 定義の中の小札（設計§8）は未対応。#221 の P3 のうち、`alarmUnavailableReason` が保存・明示適用以外で消えない件は見送った（snapshot に認証フェーズが無い）。明示適用と保存に伴う自動適用の排他は対象外。
- 計器の小窓（#311、2026-12-06 に Issue を閉じた）: 実 Hub・実記録でのトレンドの描画、WebView2、常時表示と合わせて同時 4 枚を超えたときの見え方、ダーク・タッチ、Hub 接続中に一覧から開いた小窓の理由の文は未確認。計器のサンプルに badge・alarm・lamp・text の slot は無い。
- 図形の中の文字（#305）: 状態色が効いたときに文字色が変わらないこと・`SymbolThumbnail` の文字色はコードの上だけ。表示プレビュー・運転表示・小窓・埋め込み・ミニマップの実画面、挿入メニューからの手入力の箱、ロック中・Symbol 定義の中・楕円と多角形での Inspector 操作は未確認。サンプルを開いたときの通知は、どのサンプルでも「工程図サンプルを開きました」。
- 段階1: 1-E の、切る区間が矢印に届く場合・曲がり角の近く・ドラッグ中・極端な交差数での速度。表のセルを状態色の配色元にする・slot の候補選択は未対応。表のセルを bit タグに結合した e2e は無い。
- 段階2: 埋込依存画面のボタンの貼付け。全画面中は運転表示を閉じるのに Esc が 2 回要る。工程図サンプル単体では戻る・進むを試せない。
- 多角形: 回転・反転した配置や Symbol 定義の中での編集・ドラッグ、タッチ、初期形のドラッグ配置の e2e は未確認。
- ショートカット: メニューを開いたまま F1 でヘルプを開くと、メニューが裏に残る。`shortcutAllowed` は上流の `shouldHandleShortcut` と同等ではない。macOS・実 IME・shadow DOM は実機で未確認。
- Issue #223 の対象外の残り: L-6 の記録系 Modal・割付の一覧表、F-5 の Inspector 側、P1-14。
- A3b の文書のスクリーンショットは旧 3 色のフォームのまま（`scripts/capture-state-text-color.mjs` で撮り直しが要る）。
- 見送り（ユーザー判断）: PR #138 の Codex の指摘 P1・P2。Banto 側の Issue（rusqlite `=0.39.0`）は起票しない。banto#631（3 ペイン部品）は今は `ThreePaneLayout` へ置き換えない、とコメント済み。

## 実Hub・S7接続の着手方針（2026-11-05）

サイドチャットの[実Hub・S7接続計画](real-hub-connection-plan.md)を採用し、ユーザー申告によりSOAK終了待ちを外した。C0の上流契約・対象環境・接続条件確認とC1の通常App読取接続を実施した。ローカル編集はオフラインのまま、デスクトップだけがread専用の製品host・IPCを使う。運用時の認証・管理操作は後続で確定する。

実機側の[Windows C0構成とC1〜C3の製品読取記録](real-hub-c0.md)では、Tauriの埋込hostから既存Hubへ接続し、通常画面に数値・boolと品質・由来を表示した。切断で消え再接続で復帰する。最初の`s7-bridge`は検証用DBクエリのpush転送で元行の更新時刻は古い。R系のD3000／M1000、追加した読取専用D4000／M1500、Q系D3000をHubと製品画面で照合し、実値`0`／`false`と`Good / real`を確認した。Q系は再接続後の行時刻更新も確認した。限定書込みはR系D4000で`0→1→0`を実施し、一時キーと書込み用タグを削除済み。C2モック製品経路とC3の通常画面・機器小窓・タグ選択・Project再読込・アプリ再起動も受入済み。

C2の検証として、通常entrypointのNativeShellからTauri command／eventを模したIPCを通し、数値0、Bad／Stale／Unbound、Project置換と旧通知拒否、切断・再接続、認証拒否、catalog失敗、WebView再読込をChromiumで確認した。認証失効時は読取sourceを外し、値とヘッダーの接続表示を消す。Tauri MockRuntimeとループバックのモックHubを使うnative試験では、製品のcommand／event・Bootstrapper・固定SDK・ReadHost／CatalogHostを一体で通し、数値0／bool false、Bad／Stale、認証拒否、owner再生成後の再接続を確認した。ブラウザ試験のモックはIPC境界、native試験のモックはHubとTauri runtimeである。実Windows GUIプロセスの終了・再起動も確認済み。

記録・履歴の実接続はC4〜C5で完了し（2026-11-11、[C5受入記録](real-hub-c5-acceptance.md)）、連続運用受入はC6で未完了。prep2d2bの純粋Observation台帳は実装済みで、初回読取接続の前提にしない。

## 記録wireの元call配送台帳（H5d4c4c-prep2d2a、2026-11-05）

設計[PR #87](https://github.com/tyaro/temp-scada/pull/87)はworkへ統合済み（`a3dd209`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41950704041)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41950777284)全7job成功、head `19f3169` の自動レビュー指摘・未解決なし）。[Astraの採用設計](../design/runtime/historian-recording-wire-delivery-ledger.md)に沿い、Lease／Admission／AdmissionInspection／Cancelの四元callとCallInspectionを扱うpure TS台帳を実装した。

固定Scope・kind別ID・opaque tokenへ元要求全文を束縛し、不変な元terminalと、論理query／個々のattemptを分離する。元begin時にQ＋R＋1024bytesと初回probeのI＋R＋2048bytes、query／attempt各1creditを原子予約する。mutation6MiBとread2MiBを分離し、初回creditを後続登録へ貸さず、使用済み履歴と未使用creditを返却しない。

正常なattempt返信を保存してから元terminalへ適用し、元返信との矛盾でもattemptを保持する。競合後のduplicateは保存済みflagsを返して再適用しない。pending／notFound／unavailableは当該attemptだけの正常返信で、元call未回収を解消しない。元unknown返信を後のaccepted知識で書き換えず、元terminal未判明件数を実HTTP／IPCの物理終了や新送信資格へ置き換えない。

61共通シナリオを実台帳へ流し、独立Q/R/I oracleのexact／1不足、read枯渇後の既予約probe、reserved IDの保護、R/I故障注入、全parse入口のprototype／descriptor再入を確認した。getterはowned/frozen本文を共有し、poll cacheを再生成しない。通常App／coordinator／port、既存receiver、Rust／wire/schema／Project0.37.0／DB7／H1／SDK／Banto・依存は変更しない。

検証: TS全10,081件（新規95）、型0error/0warning・build、関連Chromium15件（新規1）、全体Prettier・変更文書リンク／anchorと差分。Astraの最終read-onlyコードレビューに修正必須所見はない。Rust source変更はなく、Rustを含む全体回帰も成功した。[PR #88](https://github.com/tyaro/temp-scada/pull/88)はworkへ統合済み（`a23ae4c`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41955032384)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41955079867)各全7ジョブ成功、同head `88d8304` の自動レビュー指摘・未解決なし）。

[C4 prep2d2bのObservation専用設計](../design/runtime/historian-recording-wire-observation-ledger.md)で、同IDのpending→terminalと個々の不変attempt、Accepted由来のopaque target、独立4MiBの有限poolを定めた。純粋TS台帳を実装し、Accepted由来のtarget、pending→terminal、返信喪失時の未回収枠、独立4MiB容量と二段階保存をNode／Chromiumで確認した。再帰照会・無期限運用・Promise adapter／local-v2／実transport／認証／native・P3bは後続とする。

[C4 local-v2配送境界](../design/runtime/historian-recording-wire-local-v2.md)では、実receiver／台帳のopaque tokenに結び付いた六経路の保存済み正常返信を、同realmのPromiseへ一度だけ配送する純粋adapterを追加した。明示pump、有限handle、旧epoch分離、Observationのattemptとqueryの区別をNode／Chromiumで検証する。製品transport、coordinator-v2、native ownerと実記録は後続である。

[C4 coordinator-v2境界](../design/runtime/historian-recording-coordinator-v2.md)では、同realmのtest-only rootとattempt portを追加した。保存済み元返信とtransport call taskの終了を独立に保持し、Observation queryの結果、receiver表示、view寿命、closeを別欄で扱う。実nativeの物理終了・認可・送信資格はこのportでは証明しない。製品native adapterとtransportは後続である。 （注: このtest-only moduleは2026-11-22に削除した。）

[C4 native registry adapterの採用設計](../design/runtime/historian-recording-native-registry-adapter.md)では、実`RecordingOperationsOwner`を共有rootが所有し、実時計・trusted session・native handleと元受付を束縛する順序を定めた。未使用ownerの排他的seedと失敗時返却、Admission保存予算kernel、固定scopeのnative rootと実`Instant` lease台帳に続き、四段階の保持bytesとsnapshot上界を共有kernelへ移し、最初の一workflowを事前予約する。preflight leaseの初回発行・失効retry、元Admissionの不変登録とleaseの原子消費に続き、登録済みticketから実nativeへ高々一回preflightを渡す。元replyと実change／operation handleを保存し、handleから完了を読む。期限切れ・同期拒否・受理・不確定を分ける。preflightのAdmissionInspectionは照会IDごとに不変な結果とread容量を保持し、元返信が`unknown`でも実handleから現在の受付証拠を返せる。実Candidate完了・元Accepted証拠・同じ実handleを確認して初回pause/join leaseを発行する。operation IDとlease／Admission IDを固定し、同一要求の再取得でも期限を延ばさない。元pause Admissionの登録でleaseを消費し、保存済み実change handleを使ってnative pause/joinへ一回だけ配送する。元受付返信とjoin完了は別に保持し、不確定返信ではhandoffを止める。元pause Acceptedと実handleの正常join完了、ownerのPaused状態を確認して初回apply leaseを発行する。preflightの元unknownは独立照会でAccepted回収後に進めるが、pauseの元unknownは進めない。元apply Admissionの全文を保存しleaseを原子消費して、保存済み実change handleからnative applyへ一回配送する。元受付返信と実handle完了を別に保持し、commit後の応答喪失・投影失敗・SQLite FULLを検証した。保存済み元apply handleの完了と全文を照合する初回reconcile Admissionを追加した。read lease・独立ID容量を原子消費し、native照会を一回だけ配送して元返信とread deliveryを別に保持する。元applyの`unknown`返信と回復要求は変更しない。初回discardのnative配送も追加し、CandidateまたはPausedから一回だけ実native discardへ進める。pause／apply／discardの競合をleaseと配送状態で排除し、元返信の喪失はunknownのまま保持する。read roleのObservationは保存済み実handleの元request全文を照合し、preflight／pause／applyの結果と初回reconcileのdeliveryを返す。未知refと同期拒否はIDごとに不変の`unavailable`、pendingは各kind2枠で、照会はnative処理・元返信・次段階の資格を変えない。受理後に期限を越えてowner処理へ入らなかったapply／pause/joinは、元Acceptedを保ったまま実handleのfailed・`notDispatched`として観測し、recoveryをhandoff証拠へ引き継ぐ。元cancel callは登録時の保存済み実handleへIDを束縛し、実handleへの通知を全IDで高々一回とする。pause/joinは`notSupported`、完了済みは`alreadyCompleted`、未知refは不変の`rejected`で、ackは元返信・完了・Observation・recoveryを変えない。複数read retryは、各回に新しいread lease・admissionIdを要し、先行readが確定返信（acceptedなら実handle完了まで）に達し、native ownerが再びread可能な時だけ登録する。未完了read中と`readUncertain`後は`Busy`でleaseを消費しない。各readは別readRef・別handleで、先行の返信・delivery・元apply・recoveryを変えない。使用済みreconciliationIdはnativeの`consumed`拒否とする。read roleのOwnerSnapshot・attach・control・state／control frameも接続した。snapshotは最大sequenceの元Admission（確定返信、preflightのAccepted照会知識、それ以外は元request付き`unknown`）と、操作・read各headの実handle完了だけを不変参照で投影し、`ownerBlocked`はnativeのsticky recoveryだけを示す。完了は購読APIの呼出し時に一revisionへまとめて公開し、内容が同じなら増やさない。attachはsnapshot Rと購読登録を同時に固定し、以後のrevisionを最新一件slotへ置く。detachはlive slotだけを返し、native処理を止めない。handoff後はclosed snapshotと`ownerClosed`を一度だけ配る。管理側shutdown（`begin_shutdown`）でDrainingへ移り、新lease・予約・登録を止め、未配送の登録済みAdmissionをnativeを呼ばず`rejected`／`cancelled`へ確定する。受理済み操作の監視・cancel・購読は続き、Candidate／Pausedを静止へ戻すdiscardだけを許し、handoffは既存gateに従う。製品session issuerは未接続で、現行の`RegistryDomain`はsimulationのままである。

## 記録wireの元call配送台帳設計（H5d4c4c-prep2d2a、2026-11-05）

prep2d1の[PR #86](https://github.com/tyaro/temp-scada/pull/86)はworkへ統合済み（`c572081`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41946398145)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41946467473)全7job成功、head `18c9d00` の自動レビュー指摘・未解決なし）。[Astraの元call配送台帳設計](../design/runtime/historian-recording-wire-delivery-ledger.md)で、正常元返信の保存と明示的な回復照会をpure TSの有限台帳へ分離する。

最初のprep2d2aはLease／Admission／AdmissionInspection／Cancelの不変元callと、そのcallに束縛したCallInspectionまでとする。Attach／Controlは既存receiverの専用経路を維持し、pendingから結果へ進むObservationはprep2d2bへ分ける。同じ論理照会と個々の送受信attemptを区別し、照会の正常pending返信から元callの回収・未実行・操作資格を合成しない。

元recordのQ＋R＋1024bytesと初回query／attemptのI＋R＋2048bytes、query／attempt各1枠を元begin時に原子予約する。mutation6MiBとread2MiBを分離し、未使用creditや正常終了後の予約も返却しない。初回回復分を後続登録へ貸さず、再照会は残容量内で明示登録する。元terminalとattemptの正常返信を二段階で保存し、元返信との矛盾があっても正常attemptは維持する。

この区切りは詳細設計で、実装状況は上記prep2d2aを参照する。通常App／coordinator／local port、既存receiver／Rust／wire schema／Project0.37.0／DB7／H1／SDK／Banto・依存を維持する。実transport／認証／native／製品hostとP3bは保留する。次実装は保存・照合・pollまでとし、Promise配送や新送信schedulerへ拡張しない。

文書変更として対象Markdownと全体Prettier、相対リンク1,011件／anchor229件、差分を確認した。Astraとrootの最終整合レビューに修正必須所見はない。ローカル全体試験は繰り返さず、設計PR #87は上記のとおり統合済みで、push／PR CIとも全7job成功。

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

この区切りは詳細設計で、prep2d1の実装状況は上記を参照する。既存local port／coordinator／通常Appは未接続のまま。他の元call配送とlocal操作契約の改版、製品接続は後続工程に分ける。有限履歴64件/8MiBとcall8MiBの制限、Project0.37.0／DB7／H1／wire・schema／固定SDK／Banto・依存、実native／認証／P3bの保留を維持する。

文書変更のためローカル全体試験は繰り返さず、対象Markdown・全体Prettier、相対リンク1,000件／anchor229件と差分を確認した。Astraとrootの最終整合レビューに修正必須の所見はない。設計PR #85は上記のとおり統合済みで、push／PR CIとも全7job成功。

## 記録wireの純粋receiver実装（H5d4c4c-prep2c、2026-11-05）

設計[PR #83](https://github.com/tyaro/temp-scada/pull/83)はworkへ統合済み（`7400ab2`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41876216620)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41876301076)全7job成功、head `453e18a` のレビュー指摘なし）。[Astraの採用設計](../design/runtime/historian-recording-wire-receiver.md)に沿い、固定Scope・private世代token・poll型の純粋TypeScript receiverを実装した。

元callの正常ACK保存とsnapshotの正式化を分け、表示側の矛盾・容量不足でも元terminalを保持する。ACK前のstateは全有限履歴を保持してrevision昇順で原子的に昇格し、controlは別slotで保持する。同revisionは全文比較し、未知低revisionはresync、既知低revisionの完全重複はHを戻さず許可する。Scope履歴は世代を跨ぎ、subscriptionRefを別世代へ再束縛しない。

切断・退役・dispose後も元replyを回収でき、未回収attach/controlがある間は新attachを拒否する。closed／ownerBlocked／認可喪失／配送切断と受信faultを分け、全mutationをdescriptor検査前から再入guardで保護する。共有59シナリオをunitとChromiumで同じ実装へ流し、独立予算oracle・境界・ownership・全mutationへの再入も検査する。

保持はsnapshot正式＋provisional合計64件/8MiB、requestと最大replyの先取りを含むcall合計8MiBで、返却/GCは行わない。通常例の4回目attachは容量拒否となり、長時間streamの無期限運用は保証しない。既知証拠を失わず有限停止する初回実装である。

通常App／coordinator／local portと実native・transportは未接続。次はwire→local表示契約と元call配送の詳細設計を行い、接続可否を判断する。Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存、P3bの保留を維持する。

検証: TS全9,952件（新規113）、型検査0error/0warning・build、関連Chromium13件（新規1）、全体Prettier・変更文書リンクと差分。Rust source/schema/依存は変更せず、Rust全体検証もPR全体CIで成功した。Astraの最終read-onlyレビューに修正必須の所見はない。[PR #84](https://github.com/tyaro/temp-scada/pull/84)はworkへ統合済み（`cec4ab0`）。[push CI](https://github.com/tyaro/temp-scada/actions/runs/41887023933)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41887065368)はともに全7job成功、head `8454f0b` の自動レビュー指摘・未解決なし。

## 記録registryの複数scope資源モデル（H5d4c4c-prep2b5a、2026-11-05）

[Astra設計](../design/runtime/historian-recording-registry-global-budget.md)に沿い、scope登録時に容量と購読枠を全量予約する純粋Rust domainを実装した。全体16MiB・購読32・scope32、scope最大8MiBを縮小設定でき、既定scopeは2件まで。既存RegistryModelを内部所有し、25のtyped APIを借用facadeから転送する。可変modelの持ち出しや独立時計、貸借・closeでのdomain予約返却は提供しない。

resource／ownerRefの二重照合とprincipal束縛、初期mode／全limitsの不変再送、共通仮想時計のsticky逆行、sealと個別close・ticket Dropの区別を維持する。容量満杯でも既登録scopeの回復read・将来completionを保存し、別scopeの新規予約で証拠を失わない。設計[PR #81](https://github.com/tyaro/temp-scada/pull/81)はworkへ統合済み（`d55cbf3`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41865318059)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41865385671)全7job成功、head `6837461` のレビュー指摘なし）。

境界14件と型の持ち出し・独立時計を拒否するcompile-fail2件を追加した。既存289シナリオは単独／domain両経路で実行し、各domainケース後の登録exact再送も元ticket／初期資格／現在stateを変えない。TS／browserは既存DTOの契約とApp保存不変を確認する。

Rust workspace703件（新規unit14＋compile-fail2、child workerの再実行2件は別）、TS全9,839件、型検査0error／0warning・build、関連Chromium12件、Clippy全target `-D warnings`／rustfmtが成功した。Astraの最終read-only整合レビューに必須所見はない。全体Prettier・変更文書の相対リンクと差分を確認した。PR #82は上記のとおりworkへ統合済みで、PR／push全体CIは全7job成功。

受信frameの詳細設計は上記prep2cへ分離した。domainは純粋simulationで、実host全体の資源やnative排他の実装とはしない。実adapter／hostとP3bは保留し、Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存と通常Appを維持する。

## 記録registryの明示的な次workflow受入（H5d4c4c-prep2b4b、2026-11-05）

[Astraの詳細設計](../design/runtime/historian-recording-registry-workflow-renewal.md)に沿い、正常終端した現在predecessor ticketと同run資格の明示宣言による次workflow予約をRust純粋モデルへ追加した。設計[PR #79](https://github.com/tyaro/temp-scada/pull/79)はworkへ統合済み（`0f00a77`、[push CI](https://github.com/tyaro/temp-scada/actions/runs/41853212194)／[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41853281324)全7job成功、同headレビュー指摘なし）。

旧record・ID・元要求・結果・使用済みbytesとprojection high-water／未消費revisionを保持する。creation種別・predecessor・資格・全文が同じ再送はcurrentを動かさず、旧ticketの新操作や旧applyへの新readを拒否する。正常pauseまたはCleanJoined宣言を履歴全体で保持し、同runを宣言だけでRunningへ戻せない。未終端call・未知knowledge・未回収の観測／取消・readUncertain・recoveryの停止も維持する。

各workflowへ初回を含む1024bytesの管理費用と四段階の将来枠を累積予約する。caller／native IDは別会計を保ちつつ、拒否・期限切れattemptを含む全履歴で衝突を防ぐ。新50シナリオ947ステップ・10境界試験と既存239シナリオを確認し、154期待DTO・全入力をTS／browserの既存validatorへ照合する。

Rust workspace687件（新規11、child workerの再実行2件は別）、TS全9,839件（新規205）、型検査0error／0warning・build、関連Chromium12件（新規1）、Clippy全target `-D warnings`／rustfmtが成功した。Astraの最終read-onlyレビューに残る必須所見はない。全体Prettier・変更文書の相対リンクと差分を確認した。PR #80は上記のとおりworkへ統合済みで、PR／push全体CIは全7job成功。

複数scopeの全体予約は上記prep2b5aで実装済み。受信frameの順序・同revision矛盾検出は上記prep2cの設計へ分離した。実native／host接続とP3bは保留し、Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存と通常Appを維持する。

## 記録registryのworkflow予約と段階進行（H5d4c4c-prep2b4a、2026-11-04）

[Astra設計](../design/runtime/historian-recording-registry-workflow-model.md)に沿い、最初の単一workflowの資源予約と、同候補の明示preflight→pause／join→applyまたはdiscardをRust純粋モデルへ追加した。将来4admission／4lease／2caller operationと保持bytes・投影・revisionを予約し、初回lease発行時にattemptのIDを束縛する。期限切れでもIDを再利用せず、retryは追加枠を必要とする。applyの確定未受理後も初回discardの枠を残す。

元call終端、受付knowledge、immutable completionからphaseを判定する。completion先着で元call終端前に進めず、Accepted後failed/notDispatchedをCandidate／Pausedへ戻さない。unknown静止・recovery・closeの停止を維持し、取消やread receiptから成功を合成しない。

保持容量は両modeとも元要求由来のlifetime上界へ統一した。read専用2MiBを借りず、独立reconciliation IDをread admissionと原子登録し、同IDの別admission再使用を拒否する。既存Standaloneは低レベルsimulationとして残し、workflow入口の迂回と正常完了後のfresh workflowはb4aでは許可しない。

新47シナリオ597ステップ、10境界試験、既存192シナリオを確認した。92期待DTOと全入力をTS／browserの既存validatorへ照合し、第二のworkflow権威を作らない。設計[PR #77](https://github.com/tyaro/temp-scada/pull/77)はworkへ統合済み（`84b325b`、PR／push CI全7job成功、同headレビュー指摘なし）。

Project0.37.0／DB7／H1／wire・schema／SDK／Banto・依存と通常Appを維持し、実native／host接続とP3bは保留する。b4bの正常終端後の次workflowは上記の専用APIで実装済みである。

Rust workspace676件（新規11、child workerの再実行2件は別）、TS全9,634件（新規140）、型検査0error／0warning・build、関連Chromium8件（新規1）、Clippy全target `-D warnings`／rustfmtが成功した。Astraの最終read-onlyレビューに必須所見はない。全体Prettier・変更文書の相対リンクと差分を検査し、Ready for Review PRで全体CIを確認する。

## 記録registryモデルのsnapshotと購読（H5d4c4c-prep2b3、2026-11-04）

[Astraの詳細設計](../design/runtime/historian-recording-registry-subscription-model.md)に沿い、完全snapshot、原子的attach、最新一件のstate slot、独立control slot、明示detach／reconnectをRust純粋モデルへ追加した。revisionは実際の投影変更だけで進み、受付時に将来のproof・completionとclose用のcreditを予約する。

snapshotは不変descriptorから再構築する。古いunknown／nullや元attach／control返信を後着証拠で変えない。最新admission・operation・readは別のheadを持ち、古い受付のlate proofで最新admissionを巻き戻さない。投影容量の保守上界を受付前に検査し、read予算枯渇後も予約済みcompletion・closeを公開する。

新48シナリオ293ステップと既存144シナリオをRustで実行し、TS／browserは141期待DTOの既存validator適合・所有・通常App保存不変を確認する。受信側の並べ替え・同revision矛盾の検出は後続であり、今回の生成側モデルの範囲に含めない。

prep2b2の[PR #74](https://github.com/tyaro/temp-scada/pull/74)はworkへ統合済み（`3c2c87b`、PR／push CI全7job成功、同head自動レビュー指摘なし）。次はworkflow creditと正常completion後の業務phase進行、その後に複数scope資源を扱う。実native／host接続とP3bは保留し、Project0.37.0／DB7／H1／schema／SDK／Banto・依存版を維持する。

Rust workspace665件（新規7、child workerの再実行2件は別）、TS全9,494件（新規191）、型検査0error／0warning・build、関連Chromium7件（新規1）、Clippy全target `-D warnings`／rustfmtが成功した。Astra最終read-onlyレビューに必須所見はない。全体Prettier・変更文書の相対リンクと差分を検査し、Ready for Review PRで全体CIを確認する。

## 記録registryモデルの取消（H5d4c4c-prep2b2、2026-11-04）

[Astraの詳細設計](../design/runtime/historian-recording-registry-cancel-model.md)に沿い、取消の受理前登録・模擬通知・元call終端を別遷移で実装した。handleごとの通知は高々一回で、異なるcancelIdの再要求でも再通知しない。未知refは登録時に固定し、後着Acceptedから別の処理へ取消を転送しない。

元cancel ackを不変保持し、finishまではCallInspectionがpending、finish後は元返信を回収する。requested／alreadyCompletedを操作の物理静止・rollback・観測枠解放へ変換しない。pauseJoinのstopは撤回せずnotSupportedを返す。新規cancelのID／未終端1枠／最大返信容量をread専用予算から事前予約する。

新41シナリオ415ステップと既存103シナリオをRustで実行し、TS／browserは期待DTOの既存validator受入・所有と通常App保存不変を確認する。prep2b1のPR #73はworkへ統合済み（`fb7bf08`、PR／push CI全7job成功、同head自動レビュー指摘なし）。snapshot／購読・再接続は上節のprep2b3で実装した。workflow creditと実native／host接続は後続で、P3b保留とProject／DB／schema／依存版を維持する。

## 記録registryモデルの結果観測（H5d4c4c-prep2b1、2026-11-04）

[Astraの詳細設計](../design/runtime/historian-recording-registry-observation-model.md)に沿い、model固有のopaque handle ticket、不変operation／read completion、read-onlyな結果観測をRustモデルへ追加した。元admission callの終端・受付知識・操作結果は独立に保持し、成功receiptを得ても新mutationの保守blockを解除しない。

read Acceptedは既存apply handleと元request全文に束縛する。元applyのconfirmed completionがなければread結果のconfirmedを拒否し、readUncertainや後着receiptで元結果を上書きしない。native recoveryの模擬証拠だけをsticky ORで保持し、通信不明・close・clock faultとは区別する。

operation／read観測は各ID4096・未回収pending各2の上限を持つ。completionがreadyになっただけでは枠を解放せず、同IDでterminalを回収した時に解放する。未知refは不変unavailableとして保持し、後着Acceptedから操作を勝手に開始しない。completion用の固定容量も受付前に予約する。

新規48シナリオ・480ステップと既存55シナリオをRustで実行し、TS／browserで期待DTOの既存契約・所有・通常App保存不変を確認する。prep2aのPR #72はworkへ統合済み（`d1ba233`、PR／push CI全7job成功、同head自動レビュー指摘なし）。取消は上節のprep2b2へ進み、購読／再接続は上節のprep2b3で実装した。workflow creditと実native／host接続は後続で、P3b保留とProject／DB／schema／依存版を維持する。

## 記録操作registryの状態モデル（H5d4c4c-prep2a、2026-11-04）

[Astraの実装設計](../design/runtime/historian-recording-registry-model.md)に沿い、Rustだけで仮想lease、受付前登録、模擬受付知識と元callの不変返信、read-only照会を検証する単一ownerモデルを追加した。実時計・native owner・SDK・DB・通信を呼ばず、通常Appの接続も変更しない。

同一IDの再送は期限を延長せず、unknown元返信の後で模擬Accepted証拠を得ても元返信を上書きしない。別principal／epoch、role不一致、本文変更、clock逆行・期限切れ・容量不足を拒否する。mutationとreadの予算を分離し、失敗した登録でleaseやIDを消費しない。

共通55シナリオ・201ステップをRustで実行し、期待DTO transcriptをTS／browserの既存validatorで確認する。browserに第二のregistryを作らない。raw scopeは複製前にbounded検査する。

prep1のPR #71はworkへ統合済み（`bbc5359`、PR／push CIとも全7job成功、最終headの自動レビューに指摘なし）。prep2aは未解放workflow後の新mutationを保守停止する限定モデルであり、実lease発行・registry adapterを提供したとは扱わない。結果観測・取消は上節のprep2b1・2へ進み、購読・再接続は上節のprep2b3で実装し、workflow credit、製品host・認証・P3bは後続である。

## 記録操作wireの純粋契約（H5d4c4c-prep1、2026-11-04）

[Astraの詳細設計](../design/runtime/historian-recording-wire-host.md)に沿い、新wire v1の14root、Rust／TS owned validator、request全文・scope・subscriptionの照合と、受付前の最大reply容量検査を実装した。lease／結果観測／取消／完全snapshot・再同期制御／元call照会を閉じたJSONで表す。nested c4a／d4a／H5a／d3は従来の独立予算と意味検査を再適用する。

通常request 256KiB、reply／frame 2MiB、snapshot 1MiB、元call照会request 1MiB／reply 4MiBを別profileで検証する。元call照会は対象rootを限定し、自己照会の再帰を許さない。未知snapshotと操作結果の容量は保守上界で計算し、実registryや架空の有効snapshotを使わない。raw受信bytesの制限は後続transportの責務である。

共通fixtureの406受理ケース、全文一致6・相互照合12・会計境界40・容量10と既存c4a924／H5a139／d3 target447を検証する。検証結果は[実装履歴](../history/implementation-history.md)に記録する。

設計PR #70はworkへ統合済み（`e0ab72b`、PR／push CIとも全7job成功、同headの自動レビューに追加指摘なし）。実lease発行・registry adapter・native配送・製品hostは未実装。通常Appの未接続とP3b保留、既存local port・Project0.37.0／DB7／H1／SDK／Banto・依存版を維持する。

## 非同期monitor／UI（H5d4c4b、2026-11-04）

[Astraの詳細設計](../design/runtime/historian-recording-async-monitor.md)に沿い、Appの外部rootが保持する共有coordinator、同realmのtest-only非JSON port、通常Appの任意注入 `recordingAsyncOperations` と表示monitorを実装した。同portの二重root作成を拒否し、画面のclose／Project・service交換／App unmount後も元ownerが受理済み処理と証拠を保持する。

受付状態、native操作結果、readUncertain、元Promiseの正常終了を分ける。正常unknown受付は明示照会で確認後に次段階を再評価するが、notFoundや未完了・reject／不正応答では新mutationを許さない。検査→明示停止join→同候補applyを別操作とし、commit済み表示から記録再開を推論しない。元applyの結果照会でreceiptを保持しても、元completionと回復要求は変更しない。

rawな選択clientの変化で旧送信用viewを退役させ、live propsの資格を各送信直前に検査する。同一turnのlease解決→prop交換でも旧要求を送信せず、旧ownerの観測は維持する。

同期serviceは独立契約のまま維持し、最初の有効な単独注入でAppのmodeを固定する。二重注入／異modeへのprop交換は新送信を拒否し、旧監視を継続する。五roleそれぞれ4096のID枠を持ち、初回workflowのmutation4／callerOperation2予約と、再試行用追加枠を分離する。mutation枯渇でも予約済みdiscardと独立readAdmissionによる結果照会を保つ。local metadata／frameは専用予算でowned検証し、既存c4a／compact profileを変えない。

新規単体100件を含むTS全6,837件、型検査0error／0warning・build、新規Chromium16件と同期回帰13件、全体Prettier・変更文書9件の相対リンク・差分検査を確認した。Astra最終レビューに必須未決はない。

設計PR #68はworkへマージ済み（`e23bea9`、PR／push CIとも全7job成功）。実lease発行・native adapter・stateframe等の実wireと製品hostは未実装。通常entryは未注入・未接続のまま、Project0.37.0／DB7／H1／SDK／Banto・依存版とP3b保留を維持する。

## 非同期admissionの共通JSON検証（H5d4c4a、2026-11-04）

[Astra設計](../design/runtime/historian-recording-bridge-boundary.md)に従い、受付要求／reply・受付照会要求／reply・reconciliation deliveryの五つを独立schemaとRust／TS owned validatorで提供する。context・stage・ref・元要求全文を照合し、d4a／H5a／d3の独立予算と意味検査を再適用する。typed rejectedとunknown、readUncertainと元apply結果を構造上分離し、pure検証から物理状態を推測しない。

各要求で最大返信九分岐の容量を必須検査する。外側は保守byte512KiB・16384node・depth48で、数字24bytes・control6bytesを予約し、既存compact計数を変更しない。共有fixtureは受理924・全文一致15・既知document照合6・会計境界12・容量5、既存H5a139・d3 target447・対象d4a353をRust／TS／ブラウザで確認する。

Rust workspace626件（新規8）、TS全6,737件（新規1,903）、関連Chromium6件（新規3）、型検査0error／0warning・build、Clippy全target `-D warnings`／rustfmtが成功した。Astra最終read-onlyレビューに残る必須指摘はない。

設計PR #66はworkへマージ済み（`eef9316`）。c4b monitor／UIとnative adapter、実lease発行・transportは後続。既存同期service・通常App・Rust ownerとProject0.37.0／DB7／H1／SDK／Banto・依存版は維持する。

## 記録操作の非同期bridge境界（H5d4c4、2026-11-04）

[Astraの詳細設計](../design/runtime/historian-recording-bridge-boundary.md)で、同期のd4b serviceを一般IPCへそのまま適合させられない点を明記した。非同期admissionの受理／拒否／不明、nativeが発行する期限付きlease、元ownerへの照合と有限保持、結果・通知・切断時の扱いを定める。既存同期serviceをPromiseへ暗黙変更せず、新しい接続契約として段階化する。

c4aの共通DTO／schema／Rust・TS pure validatorとfixtureを実装した。c4bのtest-only portを使うmonitor／UIは実装済み。実lease発行・native adapter・製品host／transportは未実装である。現在のViteとRust libraryにTauri hostやSCADA serverはなく、通常Appは未接続。P3bの認証・製品接続の保留は維持する。

c3実装のPR #65はworkへ統合済み（`658bb5b`）。PR／push CIとも全7job成功、同headの自動レビューに指摘はない。

## 同owner内の明示結果照会（H5d4c3、2026-11-04）

[Astra設計](../design/runtime/historian-recording-owner-reconciliation.md)に沿い、c2の元apply handleを使う明示reconcile、独立4096 ID、既存Supervisor readerのloan／joinと結果統合をRustへ実装した。元completionは不変で、Foundは同じ元requestのlatest／lastAppliedへ反映する。notFoundでも再送を許さず、元apply静止とread自身の静止を分離して回復gateを維持する。

worker panic／Runtime終了でreadの物理完了が不明なら有限Errとread Uncertainを保持し、新照会とhandoffを拒否する。Core poisonはownerを閉鎖し、取得済みnative receiptを元要求付きで保持する。clientやwaitのDropは取消ではなく、管理owner Dropはreadへcooperative cancelを送って実worker終了まで資源を保持する。

新規単体25件と公開API／実SDK loopback結合1件を追加した。実commit後の応答喪失／panicからのFound、出力予算による実rollback後のnotFound、保存証拠破損、元要求の表示順／数値表記、取消・期限・競合・ID・lock寿命を検証する。FULLの原子性は既存Historian、ownerの型付きFULL注入は別の検証範囲として記録する。

Rust workspace618件（新規26）、Clippy全target `-D warnings`／rustfmt、既存の共通契約・操作workspaceのChromium16件が成功した。Astraの最終read-onlyレビューに必須指摘はない。

設計PR #64はworkへマージ済み（`cd6257a`）。c3はRust libraryであり、JS bridge／通常Appのnative接続と製品transportは後続。Project0.37.0／DB7／H1／固定SDK／Bantoと各依存版、実Hub／S7／本番DB・認証の保留を維持する。

## 記録操作の共有native owner（H5d4c2、2026-11-04）

[Astra設計](../design/runtime/historian-recording-native-owner.md)に沿い、`scada_runtime::recording_operations`へ非Clone管理owner、共有client、opaque change/operation handleと完了watchを実装した。元native run/contextを固定し、受理前registry・一実行／待機queueなし・四枠credit予約でpreflight→明示pause/join→同候補applyを行う。native joinと結果分類後にSupervisorを返し、終端を公開する。

client／waitのDropで操作を取消さず、管理ownerの終了は別に扱う。watchはreceiver不在でも結果を保持する。同期discardはnative完了後だけidleへ進め、受付後のnative拒否やunknownを正常候補へ戻さない。handoffは回復要求をnative gateへ反映し、元要求・receipt等の有限evidenceを添えて移管する。Runtime終了・panic・poisonとDTO投影不能でも、新mutationを止め、既知のcommit証拠を保持する。

単体30件・公開API／loopback SDK結合2件を追加し、Rust workspace592件、Clippy `-D warnings`／rustfmt、既存共通Chromium3件が成功。実SQLite FULLの原子性はHistorian既存試験、ownerのFULL伝播は型付きprivate故障注入として範囲を区別する。runtime dev-dependencyで既存rusqlite0.41.1を再利用し、production依存と各版を維持する。Astra最終レビューに必須指摘はない。

c3の同owner結果照会は実装済み。JS bridge、製品transportは未実装。通常App・TS／schema・Project0.37.0／DB7／H1／SDK・Bantoと、実Hub／S7／本番DB・認証／transportの保留は維持する。全体CIはReady for Review PRで確認する。

## 元apply全文に照合するnative receipt読取（H5d4c1、2026-11-03）

[Astra設計](../design/runtime/historian-recording-receipt-reader.md)に従い、既存HistoryReaderへ`recording_plan_receipt_for_request`と`RecordingPlanReceiptSnapshot`を追加した。head固定・保存application／関連証拠の検証・元要求のcanonical全文照合を同snapshotで実行する。未登録はNone、同ID別内容はConflict、破損や予算エラーは不在へ変換しない。現在headのCASや稼働条件を再判定せず、古いreceiptを取得する。

writer移管なし・既存二reader leaseと256行上限を維持する。SQLite FULLでwriterがNeedsReopenでも既存の健康なreaderでrollback後の不在を読み、commit後の応答喪失でも保存receiptを発見できる。どちらもquiescence・回復解除・再送許可を意味しない。native owner・受理前registry・三段階投影はc2、同owner内reconciliationはc3に分ける。

Rustの共通DTOと各format／依存、TS／通常Appは変更しない。今回のread結果はまだd4b serviceへ配送しない。実Hub／S7／本番DB、認証・transportの保留を維持する。

Rust workspace560件（新規16）、既存共通Chromium3件、Clippy `-D warnings`／rustfmtとMarkdown整形が成功。Astraの設計・実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

## 記録計画の明示操作workspace（H5d4b、2026-11-03）

[Astra詳細契約](../design/runtime/historian-recording-operations.md#11-h5d4bのservicemonitorと通常app)に従い、d3読取serviceと別の任意注入操作service、App常設monitor、「記録→記録計画の操作」を実装した。通常起動は未接続で、test-only外部ownerを注入して受け入れる。期待版を明示し、検査・元runの停止とjoin・同じimmutable候補の適用を別clickで実行する。Replay/errorで停止せず、適用後に自動再開しない。

monitorは一workflow・mutation待機なし・一reconcileを保持する。閉じる・Project／service交換・disposeで取消を送らず、期限後もlate結果を保持する。型付き未dispatch拒否と不明例外を分け、receipt・静止確認・回復latchを単調統合する。旧対象が未完了／不明なら新対象への送信を停止する。正常な旧候補だけは元対象へ明示discardし、静止後に現在対象へ再接続できる。旧結果は元要求ラベル付きで保持する。

Project／Undo／保存・DB7・H1・Project0.37.0・SDK／Banto／依存は変更しない。native ownerの全App物理gate、supervisor projection、実receipt照会はd4cで実装する。実Hub／S7／本番DB、認証・製品transportの保留を維持する。

TS全4,834件（新規49）、関連Chromium25件（新規13）、型検査0error／0warning・buildが成功。Astraの最終実装レビューに残る必須指摘はない。全体CIはReady for Review PRで確認する。

## 記録操作・結果照会の共通JSON検証（H5d4a、2026-11-03）

[Astra詳細設計](../design/runtime/historian-recording-operations.md)に従い、6種類の操作・結果照会DTOを独立schemaとRust／TSのpure validatorへ実装した。immutable要求の全文一致、stageとoutcome、期待applied版+1・PlanRef・receipt、quiescence／recovery／effectの組合せを共通検証する。disabledのmapping／保持期待版はnullとし、MAX_SAFE期待版自体は要求・失敗結果で受理し、増版できないCandidate・成功receiptで拒否する。

成功receiptと物理完了・回復要求を分け、applied／receiptFoundとunknown／true、confirmed／trueの併存を受け入れる。targetのd3 Contextとnested H5a desiredに独立予算・意味検査を再適用する。owned／frozenを返し、要求全文比較はmemberの表示順を保持し、key順と整数表記差を無視する。

受理925・全文一致102の共有期待値に加え、H5a139件×5種類とd3全447件のネスト、所有権・非JSON・予算端点を検証する。pure validatorは状態付きの所有・実行根拠を持たない。service・monitor／UIのclient検査はd4b、native adapterと物理gate／実照会はd4cの責務。Project0.37.0／DB7／H1／固定SDK・Banto・依存と通常Appの動作は維持する。

Rust workspace544件（新規7）、TS全4,785件（新規2,173）、関連Chromium14件（新規3）、型検査0error／0warning・build・Clippy `-D warnings`／rustfmtが成功。Astraの最終実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

## 記録管理状態の明示照会（H5d3b、2026-11-03）

[Astra詳細契約](../design/runtime/historian-recording-management.md)に従い、「記録→記録管理状態」から開くreadonly workspaceとoptional serviceを実装した。通常起動は未接続。openでは照会せず、明示ボタンからDB適用設定、最新activation／session、別時点Host、保持／回復gate、SDKと希望設定との差を表示する。DB照会失敗は部分観測、unknown／nullは未提供として保持する。

App常設controllerは実行中1・最新待機1に限定し、取消・期限切れ・close／reopen・同ID版Project置換・service交換でもPromise終了まで物理枠を保持する。load時の絶対単調deadlineを待機・dispatch・検証後まで引き継ぐ。要求全文照合とowner資格で古い応答を隠し、subscriber／abort listenerの同期再入でも新状態を上書きしない。応答は既存owned検証を通し、任意error本文を表示しない。

Project保存・Undo履歴とwriter／recorder／保持jobを変更しない。native projection、実接続、認証・製品transportは後続。操作表示はH5d4bで別serviceとして実装した。Project0.37.0／DB7／H1／SDK・Banto・依存は維持する。

TS全2,612件（新規34）、型検査0error／0warning・build、関連Chromium24件（新規9）が成功。Astraの最終実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

## 記録管理状態の共通JSON検証（H5d3a、2026-11-03）

[Astra詳細設計](../design/runtime/historian-recording-management.md)に沿い、版付きContext／Request／Responseのschema、Rust／TS validator、owned DTO、全文request一致、希望設定と適用済み設定の比較を実装した。DB同snapshotの整合性を検査し、別時点のHost／SDKとの不一致を推測で補わない。希望設定の比較はmember順だけを無視し、保存順・空白・改行・Unicodeを変更しない。

Context／Requestの128KiB・4096 nodes、Responseの1MiB・16384 nodes、共通depth32に加え、nested desiredへ既存H5aの独立64KiB検査を再適用する。TSはgetterを呼ばずにJSONを所有・凍結し、Rustの比較は検証済みprivate wrapperだけを受ける。node端点検査で共通JSONコピーのarray length過剰計数を修正し、両言語のJSONノード定義を揃えた。

受理447・H5aネスト139・比較18・全文request9の共有期待値と、所有・非JSON・予算端点を確認する。Project0.37.0／DB7／H1／SDK・Banto・依存と通常Appは維持する。d3bでservice・controller・管理UIを追加済み。native projectionは後続。製品transport／認証・実接続の保留を維持する。

Rust workspace537件（新規6）、TS全2,578件（新規617）、型検査0error／0warning・build、関連Chromium20件（新規2）が成功した。Astraの最終実装レビューに必須修正はない。全体CIはReady for Review PRで確認する。

## 記録希望設定の編集（H5d2、2026-11-03）

[Astra設計](../design/runtime/historian-recording-project.md)に沿い、「記録→記録希望設定」とProject設定からBanto Modalを開き、単一planの作成・変更・除去と1〜8memberの編集・順序変更を提供する。保存・除去は既存editor commandとUndo／Redoへ一括接続する。完全no-opでProject revisionと履歴を増やさず、表示順だけの変更はdesired版を維持する。

元設定の全文・順・版をcommand側で照合し、同計画IDの内容変更は大きい版を要求する。数値はraw整数文字列から安全な範囲だけを受理し、無操作の外部名の改行・空白・Unicodeを保持する。Project object・世代・画面・modeとrequestを捕捉し、置換後の古い保存／除去を拒否する。未保存入力のEsc・背後shortcutを保護し、既存Projectフォームの未適用入力も解決してから開く。

Project0.37.0／DB7／H1／固定SDK・Banto・依存は維持する。保存・無効化・除去でHistorianの運転を変更せず、管理service・製品transport／認証は未接続である。

TS全1,961件（新規27）・型検査0error／0warning・build、関連Chromium31件（新規7）が成功した。Astra最終実装レビューに必須修正はない。

## Project記録希望設定の保存（H5d1、2026-11-03）

[Astra主設計](../design/runtime/historian-recording-project.md)を、d1保存契約、d2編集UI、d3管理状態読取、d4明示管理操作に分割した。単一のoptional desiredをProjectに保存し、applied receiptやsession、接続先・保持・資格情報を混入させない。未設定は停止命令ではなく、無効計画も完全形で保持する。

d1でProject0.37.0へoptional単一`recordingPlan`を追加した。TS／Rust／schemaに同じH5a resourceと意味・64KiB予算検査を接続し、サンプル・新規作成・既存0.1.0変換出力を揃えた。0.36.0は自動移行せず拒否する。設定の省略、無効計画、nullを区別し、タグ名の空白・改行とmember順を保持する。

全体JSON／画像同梱packageはdesiredを保存し、部分clipboardへ持ち出さない。描画編集でdesired revisionを自動更新しない。DB7／H1／SDK・Bantoの依存は維持する。設定の編集UIはH5d2で追加し、管理表示・明示操作はd3以降へ分ける。通常Appの実接続は保留している。

Rust workspace531件（新規2）、TS1,934件（新規156）、関連Chromium25件（新規3）、型検査0error／0warning・build・Clippy／rustfmtが成功した。Astraの最終実装レビューに重大な指摘はない。

## 同snapshotの復旧診断と明示再開（H5c2c2、2026-11-03）

[Astraのc2c2採用詳細](../design/runtime/historian-recording-supervisor.md)に従い、HistoryReaderが現在のapplied/mapping、最新activation/session、保持fence/job/policyを同じsnapshotで返す。既存helperとoperation限定cacheを共有し、完全なreceipt検証とfirst-use証拠のcacheを分離する。複合照会だけ最大768行とし、既存個別256行・元VM/8MiB/出力/期限を維持する。

RecordingSupervisorのinspectionはpreflightと同じ専用reader一枠を使い、異常Joinedやlatch中でも診断できる。成功照会を回復許可にせず、正常Idle/Joinedと全guardが一致する場合だけ再開を準備する。caller提供の一個のSDK GenerationSnapshotに全保存descriptor・型・unit・source・resolved bindingを照合してpinsを作り、opaque ticketに固定する。resume受理時だけ消費し、再使用や同期拒否での結果喪失を防ぐ。

callerが現在のsnapshotを取得する責任を持つ。SDK世代番号から実取得時刻、endpoint同一性やHub/incarnationの永久identityを証明したとは扱わない。異常latchの自動解除、旧session再装着や自動retryは追加しない。DB7・H1・Project0.36・SDK/Banto・依存と通常Appは維持し、上流/S7/本番環境には接続しない。次はH5dのProject保存・編集である。

新規24件を含むRust workspace529件と、既存H1／desired契約のChromium8件を受け入れた。Astraの最終レビューに必須修正はない。全体Prettierと変更文書のローカルリンクも確認した。

## 単一supervisorの候補検査・明示停止・適用（H5c2c1、2026-11-03）

[Astraのc2c1採用詳細](../design/runtime/historian-recording-supervisor.md)に従い、RecordingSupervisorが同storeから生成したHostと専用readerを所有する。検査workerは一つ・保留queue無しで、recordingとは並行する。新しい候補は元RecordingRun／sessionとowned要求へ結び付き、検査だけで止めない。既存receiptのReplayやerrorではpauseへ進めず、明示pause/join後に保存した要求だけを一度実行する。

取消・timeout後もreader/taskを保持し、古いtoken・候補の差し替え・二重実行・未joinの枠解放を拒否する。既存Historyとreader合計2枠、factory失敗時のstore返却、reader障害時の明示安全停止とjoin後回収を提供する。開始の同期拒否では候補を保持し、新開始が受理された時だけ旧結果を無効化する。

新規runtime単体15件・mockHub統合3件を含むRust workspace505件、Clippy／rustfmt、既存H1／desired契約のChromium8件、全体Prettier・文書リンクが成功した。Astraの最終read-onlyレビューに必須修正はない。元control・2lease・取消安全性・reader障害時の停止回収、Replay/errorでの録画継続、自然完了、候補の一回実行、caller-confirmed再録画とraw/minmaxを確認した。全体CIはwork向けReady for Review PRで確認する。

caller-confirmedの既存manual／managed開始は委譲する。supervisor自身のSDK fresh解決、最新applied/activation/保持の回復snapshot統合はc2c2へ残す。DB7・H1・Project0.36・SDK／Banto・依存、通常Appと製品transportは変更しない。

## 正常pause後の計画適用（H5c2b、2026-11-03）

[Astraのc2b詳細契約](../design/runtime/historian-recording-supervisor.md)に従い、RecordingHostへmapping登録または計画applyを一回ずつ実行する管理turnを追加した。正常join済みの元RecordingRunとprocess-local操作tokenを照合し、同じwriterをblocking workerで保持する。初期Idle／異常終了では受け付けず、記録・保持・管理の未join workerは共通でBusyを維持する。

成功mapping／applyの各最新receiptを元run／操作tokenとともに保持する。mappingだけ成功して後続applyが失敗した状態を失わず、native errorは計画の回復要求をstickyにする。この間は次の記録・管理・保持turnとrearmを拒否する。join後take_storeでの明示回復を残し、自動retry／resumeは行わない。要求の純粋検証はnative共通helperを再利用する。

新規runtime単体12件・mockHub統合3件を含むRust workspace487件、Clippy／rustfmt、既存H1／desired契約のChromium8件、全体Prettier・文書リンクが成功した。native既存試験でactual FULL／rollback拒否を回帰し、Hostでは制御workerによるI/O・応答喪失・panic・latecancelと所有保持を確認した。Astra最終レビューに必須修正はない。全体CIはwork向けReady for Review PRで確認する。

DB7・H1・Project0.36・固定SDK／Banto・依存は維持し、通常App／実Hub／S7／本番DB／認証・transportへ接続しない。preflight／明示pause／管理turnの単一supervisorはc2c1で追加した。fresh SDK解決・明示resumeと回復snapshotの統合はc2c2である。

## 記録計画の停止前チェック（H5c2a、2026-11-03）

[AstraのH5c2採用設計](../design/runtime/historian-recording-supervisor.md)の最初の段階として、HistoryReaderへmapping／applyのread-only preflightを追加した。記録中のwriterを移さず、同snapshotで再送、CAS、immutable本文、解決、予約identity、容量を検査する。既知要求は元receiptのReplay、新規候補はactive session ID付きCandidateとして返す。active保持jobは新規候補をBusyにする。Candidateで将来のapply成功や停止許可を保証しない。

writeと候補検査はprivate prepareを共有する。実writeのactive session／job拒否は維持し、初回ledger UUIDもwriteだけで発行する。既存2reader leaseとsnapshot guardを共有し、取消・panic・cleanup失敗でも所有を保持する。DB7・Project0.36・H1・SDK/Banto・依存は変更しない。

新規native14件を含むRust workspace451件、Clippy／rustfmt、既存H1／desired契約のChromium8件と全体Prettier・文書リンクが成功した。記録中の同snapshot、replay／競合／容量、32 origins／別保持版／8memberの256行予算、取消／SQL失敗／panic／cleanup拒否、2leaseとwriter lockを確認し、Astraの最終レビューに必須修正はない。全体CIはwork向けReady for Review PRで確認する。

workのH5b2から独立実装したため、本工程の基準はRust437件である。[PR #47](https://github.com/tyaro/temp-scada/pull/47)のH5c1は別PRで、専用開始と本preflightは両方workへ統合済み。c2bの管理turnを追加し、再解決・明示再開の統合はc2cへ進む。通常App／実Hub／S7／本番DB／認証・製品transportには接続しない。

## 固定SDKへの追従（2026-11-01）

[S7 SOAK中の計画](soak-independent-runtime-plan.md)のP1をローカル検証した。Industrial `v0.3.0-alpha.1`の完全revを固定し、Rust投影はSDKの同一世代snapshotを使用する。部分未解決・Unbound・値側source優先をSchema／TSと揃え、共通fixtureと両テーマのブラウザで確認した。[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41225435243)が成功し、PR #10でマージ済み。通常Designerの実Hub接続・認証・正式Runtimeの完成ではない。

## Rust読取Host（P2、2026-11-01）

[ReadHost](../design/runtime/read-host.md)をライブラリとして追加した。Textと機器slotを1つのSDK購読へ集約し、Project／接続先／要求の置換・停止で先に無値と新tokenを公開する。旧通知の拒否、取消・drop、SDK終端エラーをモックで確認し、Rust workspace68件とClippy／fmtが成功した。[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41229716292)の全7job成功後、PR #11でマージ済み。通常Designerは引き続き実Hub未接続。

## 表示DTOと画面session（P3a、2026-11-01）

[表示・配送契約](../design/runtime/read-presentation.md)を追加した。同じHost frameのText／slotを連番付きDTOとして一括検証し、通常Appの任意の`ReadSource`から主画面・Symbol・埋込・小窓・機器詳細・ミニマップへ配る。SIM／Quality／由来を表示し、不正更新やsession終了時は旧値を消す。共通fixtureと両テーマで受け入れ、Rust71件・TS1,253件・型検査・buildが成功した。[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41239680237)の全7job成功後、PR #12でマージ済み。製品transportと実接続はP3b。通常起動はsourceなしの未接続で、認証延期を維持する。

## Host catalogとタグ選択（P4、2026-11-01）

[CatalogHostと選択session](../design/equipment/catalog-selection.md)を実装・ローカル検証した。Rust75件・TS1,267件・型検査・build、関連ブラウザ21件が成功した。[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41241713088)の全7job成功後、PR #13でマージ済み。SDK RESTで明示取得し、表示タグ0件でも使える。最小DTOと任意CatalogSourceを数値Text・機器のnumber／bool slotの既存選択画面へ配る。無効・未知型と古い結果の確定を拒否し、選択は未適用入力へ返す。通常起動は明示サンプル、製品transportは[P3bの境界](../design/runtime/transport-boundary.md)に従い未接続。

## Historian／Trend契約（P5、2026-11-01）

ユーザー指定によりAstraが[契約](../design/runtime/historian-trend-contract.md)と[固定版ChronoGazerの共通利用調査](../reviews/chronogazer-historian-reuse.md)を設計した。Historianの論理分離、記録設定と系列identity、周期記録・Quality／SIM・時刻、History APIと長期検索、ライブとの接続、保持・障害分離を具体化した。不足機能は新設して後日還元する経路を許容する。P5は設計のみで、履歴サービス・Trend widget・共有crateは未実装。[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41250024135)の全7job成功後、PR #14でマージ済み。

## Historianの純粋契約（H1、2026-11-01）

Astra主設計の[版付きJSON契約](../design/runtime/historian-contract-fixtures.md)と[保存方式・復旧契約](../design/runtime/historian-storage-decision.md)を追加した。新crate `scada-historian`とTSの純粋validatorが同じSchema／110 fixtureを使い、query・sampleBatch・raw／minmax・coverage・identity・時刻の構造と意味を検査する。Rust workspace77件・TS1,379件・型検査・build・ブラウザ契約試験が成功した。H2は新SQLite層を暫定採用。H1にはDB・常時recorder・API・UI接続はなく、永続化や真のidentityの検証は後続。

## Historianの原子保存コア（H2a、2026-11-01）

H1は[PR #15](https://github.com/tyaro/temp-scada/pull/15)でマージ済み（`3ae2675e2054928f93911b833ebd64f7dc06f5e3`）。レビュー修正後の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41255744026)は全7job成功。Astraが[H2a](../design/runtime/historian-atomic-store.md)を主設計し、`scada_historian::store::SqliteStore`を追加した。固定同周期sessionの全memberを1tickで保存し、連続sequence・型付き値・source世代・receiptを同一transactionへ確定する。再送の冪等性、同時刻非破壊、時計逆行、プロセス排他、interrupted検出を一時DBで検証した。

SQLite driverはrusqlite 0.41.1（bundled、既定feature無効）、libsqlite3-sys 0.39.1をlockへ追加。既存依存version・SDK・Project・Bantoは維持。Rust workspace96件（保存コア19 test関数、child worker含む）、Clippy・rustfmt成功。子プロセスをCOMMIT前4境界／COMMIT直後に終了し、全rollback／receipt再取得を確認した。媒体I/O障害・停電・Windows運用を保証する試験ではない。通常App・実Hub・Industrialには未接続。検索snapshot・coverage生成・保持・容量・常時記録は未実装で、H2全体は継続中。

## Historianのraw snapshot検索（H2b1、2026-11-01）

H2aは[PR #16](https://github.com/tyaro/temp-scada/pull/16)でマージ済み（`45105ab0c95d6d0482f7f99c738b46e49eab89cc`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41264959997)は全7job成功。Astra主設計の[H2b1](../design/runtime/historian-query-snapshot.md)に従い、ownedな読取専用接続からrawを同一snapshotで検索する。半開区間・安定順・型・過去metadata・直近sessionのcommit位置を維持し、既知系列には要求全域のunknownCoverageを返す。記録・欠測の連続性は推測しない。reader最大2個、期限・VM・decode行数・出力bytesを制限し、上限超過や取消を途中のreadyへ変換しない。

Rust workspace112件（H2b1単体15件と共通検索fixture4ケースを確認する1関数を追加）、TS114ファイル・1,383件、型検査0エラー・0警告、build、Clippy・rustfmt、関連Chromium2件成功。保存中の未commitデータ非公開、append／session切替とのsnapshot競合、取消・SQL中断・cleanup失敗・panic後の接続終了／再利用、所有の保持を一時DBで確認した。共通fixtureはH1の110件に加え、実SQLite出力4ケースをRust／TS／ブラウザで照合する。minmax、時刻付き計画と確定coverage、保持・容量、常時recorder、公開Historyサービス／UI接続は後続で、H2全体は継続中。

## Historianのmin/max集約（H2b2、2026-11-01）

H2b1は[PR #17](https://github.com/tyaro/temp-scada/pull/17)でマージ済み（`3113b51c8a8a49da018f1a18de00b182ae5a10aa`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41267109291)全7job成功。Astra主設計の[H2b2](../design/runtime/historian-minmax-query.md)に従い、`HistoryReader::query_minmax`を追加した。共通gridを整数で作り、SQLで観測をbinへ集約する。number／boolのピークと件数を保持し、segment・session＋clockEpoch・取得元世代が混ざればnull包絡のmixedSegmentにする。空binで適用metadataが不明ならMetadataAmbiguousとして要求全体を拒否する。連続記録は未証明なので全域unknownCoverageを維持し、completeは生成しない。

Rust workspace126件（新規単体13件・共通minmax fixtureの統合1関数）、TS114ファイル・1,389件、型検査0エラー・0警告、build、Clippy・rustfmt、関連Chromium3件成功。9,001tickをdecode上限20行で集約し短い山を保持した。SQLが破損recordをinvalidCount／混在へ隠さないこと、H1の正常sample理由の一致、NUL入り時計ID拒否、集約SQL処理中の取消・writer継続を確認した。実SQLiteの6成功resultとmetadata曖昧1失敗を共通fixtureに追加し、正常resultはRust／TS／実ブラウザで照合した。時刻付き計画・確定coverage・保持・容量・常時recorder・公開Historyサービス／UI接続は後続で、H2全体は継続中。

## Historianの記録期間と欠測証拠（H2b3、2026-11-01）

H2b2は[PR #18](https://github.com/tyaro/temp-scada/pull/18)でマージ済み（`bd24c5d29db74c2eb59b8c8af24bf1634ab3026b`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41270705728)全7job成功。Astra主設計の[H2b3](../design/runtime/historian-recording-evidence.md)に従い、固定計画snapshot、sessionの開始・終了時刻、明示的なsamplingMissed／storageLoss区間を原子的に保存する。時計世代と観測frontierを照合し、時刻逆行はinterruptと新sessionで扱う。gapは保存tickのsequenceを進めず、Good／無値を含む既存観測との重複を拒否する。

DB format 2へ明示更新し、format 1や版不一致は自動変更せず拒否する。依存・SDK・H1 JSON v1・Project0.35.0・Banto6.9.0は維持。Rust workspace140件（新規14 test関数、child worker含む）、Clippy・rustfmt、関連Chromium3件が成功。COMMIT前後のprocess終了、再送、SQL障害時の全rollbackとNeedsReopen、旧DB非変更を確認した。公開queryは全域unknownCoverageを維持し、証拠のcoverage投影・保持・容量・recorder・Historyサービス／通常App接続は後続。H2全体は継続中。

## 保存契約と基盤

| 項目       | 現在の契約                                                                                                                              |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| アプリ基盤 | Banto v14.0.0（Rust・画面のパッケージ）を固定。Svelte 5／TypeScript／Vite。共通認証は I8 の ACK で対応                                  |
| Project    | `schemaVersion`／`minRuntimeVersion`は**0.36.0**。TS／Rustで共通JSON Schemaと参照・幾何・予算の意味検証                                 |
| 保存       | 資産なしはJSON。PNG／JPEG原本付きは最小`.bantoscada` ZIP（`banto-scada.image-project` profile 1）。設計上の正式directory／ZIP全体は後続 |
| 旧形式     | 0.1.0のみ既存の検証付き読込経路で現行へ移行。0.2.0〜0.34.0や未知の形式は拒否。リリース前の互換性を保証しない                            |
| IDと変更   | lowercase UUID v7、有限座標、明示order。編集失敗は原子的拒否、同値はno-op、Undo／Redoでもrevisionは巻き戻さない                         |
| 所有者     | Projectは設定と参照。原本bytesはAssetStore。UI選択・倍率・draft・小窓位置はProject外。値・Qualityを保存やUndoへ入れない                 |
| 共有SDK    | industrialの固定revを使う読取投影とモックHub検証。PLC直接接続・SDKや式評価の複製はしない                                                |

2026-12-04に続けてBanto v11.1.0へ更新した（minor、APIの削除・改名とmigrationなし）。追加の`sharePanelSession`・dock-svelteのcaps `popOut`は使わず、`banto-tauri-panel`とテンプレートの添付は使っていないので該当しない。既定のフォントスタックに日本語のフォント（Yu Gothic UIなど）が足されたので、Banto の既定の字体を使う画面の見た目が変わりうる（SCADAのe2eは画像の比較をしていない）。Cargo.lockはBantoの3 crateの行だけを書き換えた（`cargo update -p`はwindows-sysの選び直しまで動かしたので使わない）。コード変更なし。型検査・cargo check（ワークスペースとsrc-tauri）・単体11826件・scada-host 411件。実WebView2は未確認。

2026-12-18にBanto v13.0.0からv14.0.0へ更新した（v13.1.0・v13.1.1・v13.2.0を含む）。v14のmajorの理由の2点（表のグループ化の空のキー `EMPTY_GROUP_KEY`、`MessageOverrideList` の項目の追加）は、このアプリが`@banto/grid-svelte`も`message_overrides`も使っていないので該当しない。v13.2・v14の画面の文言の変更と表示言語の追加（テンプレートの配線とmigration 0018・0019）は取り込まない。認証DBのmigrationは`crates/scada-host/migrations-sqlite/`の写しだけを適用するので、認証DBは変わらない。Cargo.lockは、Bantoの5 crateの行と、`banto-server`が上げた`if-addrs`（0.13→0.16。不要になった0.13とwindows-sys 0.59を外した）だけが変わった。

2026-12-12にBanto v11.6.0からv13.0.0へ更新した。v12で追加されたSQLiteの移行SQL 0017を取り込み、アカウントによる操作の監査ログに `account_uid` を `actor_uid` として保存する。既存行・ログイン失敗・ログイン不要時のローカル操作はNULLのまま。v13で保存手順が変わる共通利用者管理への参加は行わず、従来のローカル認証を維持する。

2026-12-10にBanto v11.6.0へ更新した（v11.1.0から。minor、APIの削除・改名とmigrationなし）。追加は添付・バックアップのAPIと`@banto/ui`の`watchAnchoredPopover`の修正で、このアプリは添付・バックアップのAPIを使っていない。

2026-12-04に画面の`@banto/*`とRustのcrateをBanto v11.0.0へ更新した（v10.4.0から。major、API の削除・改名とmigrationなし。#435）。majorの理由の`@banto/dock-svelte`の`createDockLayoutStore`の`load()`の失敗時の既定（上書きせず今の表示を残す）は、SCADAが`createDockLayoutStore`も`threePaneLayoutTarget`も使わず、配置を自前の設定`scada.designer.dock-layout`で保存しているので該当しない（上流でコードが変わったのは`layoutStore.ts`だけ）。コード変更なし。型検査・cargo check（ワークスペースとsrc-tauri）・単体11789件・scada-host 408件が通った。e2eはCIの4分割で確認する。実WebView2は未確認。2026-12-03に画面の`@banto/*`とRustのcrateをBanto v10.4.0へ更新した（v9.1.1から。v10.0.0はmajor、ほかはminor、migrationなし。#402・#403・#405・#413・#416）。v9.2.0の`isUsersAdminAvailable`・`computeDropRegion`、v10.0.0の`BantoGrid`の画面外のセル・`filterButtonLabel`・`DockLayoutStore`・`PanelPopOut`・Rustの`PanelConfig`、v10.1.0の`GridMessages`・`UiMessages`の追加キー、v10.2.0の`ThemePreset`の`control-room`、v10.3.0の`banto-tauri-panel`は、SCADAが使わないので該当しない（型検査で確認）。v10.0.0のモーダルの外の`inert`（banto#1055）は、トーストに操作を出す画面が無いので取り消しの問題は無い。DOMに残る登録済みのモーダル（banto#1059）は、#425でInspectorのタグ選択を開いたまま狭い表示へ移ると引き出しを開いて見せるので、`e2e/tag-picker.spec.ts`の幅の往復・Esc・閉じた後のキー操作の復帰が通った。コード変更なし。e2eのローカルの全体実行で初回に落ちた23件は、再実行ですべて通った（原因は未確定。v9.1.1の同じ条件とは比べていない）。実WebView2は未確認。2026-11-26に画面の`@banto/*`とRustのcrateをBanto v9.1.1へ更新した（v9.1.0はminor、v9.1.1はpatch、migrationなし。v9.1.0の`@banto/forms`のパスワード欄の変更は、SCADAがformsを使わず自前の`type="password"`の欄なので該当しない。`banto-server`の`WriteLedger`・`stop_within`はSCADAが`banto-server`を使わないので該当しない。v9.1.1のdock-svelteのタブの縮みと省略記号（banto#986、#331 D2の残りの1）で、左のタブの帯は240pxでも標準の密度ではみ出さなくなった（touchの密度ではSCADAは使っていないが、はみ出して横スクロールに戻る）。代わりに表のタブの題名が1文字ほどまで縮む。測った値は`docs/reviews/dock-d2-leftovers-2026-11-26.md` §1。コード変更なし）。同日、画面の`@banto/*`とRustのcrateをBanto v9.0.0へ更新した（major。理由の`@banto/grid-svelte`のタッチ・ペンのタップの意味の変化と`@banto/forms`の`DraftNumberField`の確定は、SCADAがgrid-svelte・formsを使わないので該当しない。migration 0016（設定の下書き）はSCADAが設定の下書きを使わないので取り込まない。dock-svelteの`defaultPlaces`（banto#939）で、v8の応急処置`pinDesignerDefaultPlaces`を外し`ThreePaneDock`に`defaultPlaces`を渡す形にした。隠した順と違う順で戻すと幅が縮む問題もv9で直ったので、「補助パネルを元の表示に戻す」の分割の幅の写し直し（`withDesignerRootSizes`）は外し、隠している間に窓の幅が変わったときの左右のpxの換算（`keepDesignerPaneWidths`）だけを残した（dockが戻すのは隠す前の比率なので）。）。2026-11-24にRust側のBantoをv8.0.0へ更新した（major。v8.0.0は基準の作り直しで、admin-templateのmigration 0003・0005を差し替え、0014（`ui_settings`と組み込みの`admin`の行）・0015（新しいDBの認証モード）を追加した。**それより前に作った認証DBは開けない**（データの移行は無い。起動時に旧い版のDBと区別して案内し、読み取り・編集は続くが認証と認証を要する操作は使えない。アプリを終了し、認証DBと`auth-phase.json`を一緒に退避する）。Bantoに合わせて初回管理者の作成（`auth_setup`と、運用への移行の中での作成）をやめた。新しいDBはアカウントなし・ログインなし（合成のadmin）で始まり、アカウントはユーザー管理で作る。運用への移行は、ログインできる管理者のアカウントが1つ以上あるときだけ通り、無ければ`auth-phase.json`を変えずに断る。画面は移行の操作を押せなくし、理由とユーザー管理への導線を出す。`admin`（大小を無視）は予約名で作れない。監査の`actor_id`・`actor_kind`を埋め、ログインなしの主体は`local`のまま。利用者一覧は組み込みの行を除いてアカウントだけを返す。SQLiteはRUSTSEC-2026-0459の修正版（`libsqlite3-sys` 0.40.0）へ上げた。同日、Bantoの起動時の検査（`startup::check`のDesktopの条件）を認証DBを開くときに掛け、通らないDB（直接書き換えたもの）は`auth_db_refused`で認証を止めて起動する）。2026-11-24に画面の`@banto/*`（admin-core・dock-svelte・image-assets・theme・ui）をBanto v8.0.0へ更新した（major。Rustのcrateは別のPRで更新する）。`UiSettingsProvider`のrevision化は試験のモックだけを直した（SCADAは`createLocalUiSettings`と`createSavedSetting`を使うだけ）。dock-svelteは隠したpaneを`defaultLayout`の場所へ戻すようになり（#782 PR5）、`ThreePaneDock`の既定ではレイヤー・部品が左のタブの組へ戻らないため、`pinDesignerDefaultPlaces`で既定の場所をDesignerの既定の配置に固定した。「補助パネルを元の表示に戻す」は戻した後に根の分割の幅をまとめて隠す前の値へ合わせ直す（`withDesignerRootSizes`）。dockの配置は保存していないので保存形式`version: 4`の影響はない。「標準レイアウトに戻す」の`arrange`を一瞬falseにする応急処置はv8でも操作を取り消す（`DockHost`が`arrange`のfalseで`gesture.cancel`する）。2026-11-21にBanto v7.10.0へ更新した（minor、migrationなし。Rustのcrateは版番号だけの差。利用者の型に影響しうる変更は`@banto/forms`・`@banto/grid-svelte`の型と`DataProvider`の省略可能な`deleteMany`で、SCADAはforms・grid-svelteを使わず、`DataProvider`は`createInMemoryDataProvider`を渡すだけなので該当しない。`@banto/dock-svelte`の#763の修正で、dock の実証（#331 D1）の不合格が解けた。コード変更は実証の試験だけ）。2026-11-20にBanto v7.9.0へ更新した（v7.8.0・v7.9.0はminor、migrationなし。Rustのcrateは版番号だけの差。v7.8.0の`createTauriUiSettings`の`getSessionRevision`は、SCADAが`createLocalUiSettings`だけを使うので該当しない。v7.9.0の`@banto/dock-svelte`の拡張（レイアウトの保存形式`version: 3`を含む、Issue #308）とコマンドパレットの非同期の提供元は、SCADAが使わないのでコード変更なし）。2026-11-19にBanto v7.7.0へ更新した（minor。利用者の更新が権限の表を読むようになったため、admin-templateのmigration 0013（`user_permissions`）を追加した。SCADAは権限のカタログを登録しないので、判定も画面も変わらない。dock-svelte・grid-svelteは使わないので、ほかのコード変更なし）。2026-11-18にBanto v7.6.0へ更新した（v7.3.0〜v7.6.0はminor。`users.version`の列のためadmin-templateのmigration 0012を追加し、items の0011は入れない。エラー種別`conflict`を利用者管理の文言へ足した。SCADAは`UsersService`の版付きの更新・削除、`ThemeDensity`の`touch`、`DockPanelChange`・`HeaderNavEntry`の網羅、`ThreePaneLayout`を使わないので、ほかのコード変更なし。メニュー周りは#668・#670が更新だけで解消し、#669の`blockOnMenu`・`mod: "either"`と#671の`MenuItem`の`shortcut`（メニューにキーを出す）を同日に採用した）。2026-11-17にBanto v7.2.0へ更新した（v7.1.0・v7.2.0はminor。SCADAは`ListParams`の全列挙・`append_where`・`login.notice`の設定APIを使わないのでコード変更なし。監査の記録範囲の列のためadmin-templateのmigration 0010を追加。v7.1.0の配色・文字スケールの見直しが見た目に効く）。Banto v7.0.0の依存更新は完了（破壊的変更4件はいずれもSCADAの使用箇所に該当しない。日付ピッカー・寸法トークンは採用していない）。既存フォームの入力欄・select・検索欄をthemeの新UIへ移す判断は[Issue #75](../reviews/banto-contribution-candidates.md#banto-495の共通uiをscadaへ採用する判断issue-75)に記録した。入力値の確定、適用／取消、IME、Undoの処理は維持する。共通フォーム・編集gridは未採用。

Banto Menu #427／#430へ可用高・内部scroll・初回focusを移管し、PR #9で局所adapterを撤去済み。レビュー修正ではcontextKeyによる再生成をMenuGroup／項目だけへ狭め、Menu／popover／⋮ triggerを保持する。focus回帰試験を追加し、Chromium 156とChrome 155で関連13spec・76件が成功した。200px幅では左端−4pxの既知制約が残る。[責務と検証範囲](../design/editor/designer-menu-viewport.md)を参照する。

## 機能の対応範囲

| 領域           | 実装した範囲                                                                                                                                                                                                                                      | 主な残り                                                                               |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------- |
| Studio         | 薄いheader、6分類メニュー、共通toolbar、ライト／ダーク／OS連動                                                                                                                                                                                    | 5種類の開発画面全体、外観の仕上げ                                                      |
| 左ペイン・部品 | プロジェクト／レイヤー／部品、ツリー、検索、分類、アイコン／名称、右クリック、お気に入りと連続配置、機器台帳と任意種別編集、Symbolの機器関連付け                                                                                                  | 大規模機器一覧、グループ内部編集等                                                     |
| パネル         | dock（`@banto/dock-svelte`、#331）: 左の 4 つ（タグ参照を含む、D5）・プロパティの個別／一括表示と復帰、タブ・移動・任意ドッキング・divider、浮動・ピン（自動で隠す）、配置の自動保存（浮動を含む）、標準配置・標準幅の復元                        | 別ウィンドウ、名前付き全体配置、保存した配置を入れ直した後の「元の場所に戻す」（上流） |
| 共通作図       | 選択・範囲選択、移動・サイズ・回転・整列・中心等間隔・幅／高さの一括指定、頂点、コピー／切取／貼付、Undo／Redo、幾何グループ、接続済みPolylineのSymbol追従、Inspectorでの端点接続・解除、Symbol使用先表示                                         | グループ任意拡縮・入れ子、図形演算、マウス吸着による接続作成・任意port／自動routing    |
| 配置・レイヤー | 名前、編集ロック、静的非表示、整理フォルダー、同階層の手動順変更、親と所属のドラッグ変更・兄弟内の位置指定ドラッグ                                                                                                                                | 継承表示、一時非表示                                                                   |
| 図形・文字     | 矩形／楕円の塗り・枠線、一括編集、実線／破線／点線、配置opacityとその一括編集、色αと矩形／楕円の塗り・枠線α一括編集、2色線形／放射gradient、斜線／交差線／点pattern、Textの書式と揃え・静的Textの明示改行・枠幅での自動折返し・Textだけの一括書式 | 多点stop・図上gradientハンドル、任意行間・縁取り、Text／線／Symbol等のα一括            |
| 画像           | Symbol内Imageの取込・編集・貼付・保存・共通表示・原本付きコピー、原本共有、背景fit、Imageのcontain／cover／stretch枠、比率復帰、原本付きclipboard、差し替え、配置・背景の非破壊cropと原本プレビュー上の範囲指定・移動・サイズ変更・縦横比固定     | 図面上の直接crop                                                                       |
| 画面再利用     | 同一Project・1段の読取埋込View、共有参照、参照先編集、使用中画面の削除保護、複製、依存画面と原本付きclipboard v4                                                                                                                                  | 機器context付き共通画面、独立テンプレート                                              |
| 表示確認       | 画面／機器の読取Popup合計4件、前面化・移動・resize・Esc、ブラウザ全画面と終了経路                                                                                                                                                                 | 正式Equipment Faceplate、設備操作、正式RuntimeのPopup、運用kiosk                       |
| viewport       | 画面別倍率・pan、ミニマップ、ルーラー、選択範囲表示、縦／横ホイールとCtrlズーム                                                                                                                                                                   | 実図面・画像／Symbol等の計測と必要な最適化                                             |
| 入力           | 数値Enter／blur、明示適用フォーム、IME、未適用入力保護、対象世代と非同期破棄                                                                                                                                                                      | 実catalog選択、draftのDOM分離                                                          |
| タグ・Runtime  | TextのexternalName、参照一覧と全画面の差分確認・一括置換、サンプル／任意catalog sourceの検索と型絞込、未接続表示、Rust SDK投影・読取Host、Text／slot表示DTOと任意sourceの画面配布                                                                 | 製品transport・実Hub接続、汎用状態条件、正式RuntimeとAction境界                        |
| server・監視   | 提供段階と共有層の設計                                                                                                                                                                                                                            | Core v1のS9b、その上のv1.1 Alarm／Event・Action／History・Trend、Camera、HTTP／Program |
| 認証・MES      | ログイン不要のローカル編集                                                                                                                                                                                                                        | industrialの修正後に認証再確認。ユーザー管理・運用移行・MESは未実装                    |

共有Symbolは定義と単色／定義色、独立コピー、機器関連付け、型付きslot宣言とText表示・bool状態別文字色に対応する。矩形／楕円の単色塗りとPolyline・矢印はbool Textの状態色追従に対応する。汎用状態条件・設備操作は未実装。整理フォルダーを幾何グループとして扱わない。読取プレビューから実機要求は送らない。

## 検証の範囲

最新のI5gはTS全1,214件・関連ブラウザ40件・型エラー／警告0・build・整形・リンクをローカル確認済み。3規模の保存原本・資源確認と、履歴資産集計の限定改善を[計測記録](../performance/mixed-editor-quality.md#history-asset-index)へ記録した。実装`01d5df0`は[全体CI39589758815](https://github.com/tyaro/temp-scada/actions/runs/39589758815)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功した。

I7c時点の`313b806`は[全体CI39570702994](https://github.com/tyaro/temp-scada/actions/runs/39570702994)でFrontend・Rust・ブラウザ4分割・集約checkがすべて成功。ローカルでは型（エラー・警告0）、単体1,142件、関連ブラウザ46ケース、本番build、整形と両テーマ実画面を確認した。全ブラウザ件数をローカル関連試験の件数と読み替えない。I8aは全体CI成功。I8bの`7faff97`は[全体CI39576110879](https://github.com/tyaro/temp-scada/actions/runs/39576110879)成功。I8cの`eef69fd`も[全体CI39578127673](https://github.com/tyaro/temp-scada/actions/runs/39578127673)成功。接続・解除UIはTS全1,207件・関連ブラウザ34件・型エラー／警告0・build・整形・リンクをローカル確認済み・全体CI成功。

R0〜R5の構造整理は完了し、[リファクタリング記録](../engineering/maintenance-refactoring-plan.md)に各段階の不変条件・テストを保持する。[当時の検証詳細](../history/implementation-history.md#status-validation-archive)と[性能の実測条件・採否](../performance/mixed-editor-quality.md)を現在の機能保証と区別する。実Hub／catalog・正式Runtime・認証・Windows実機の運用確認は未完了。

## 仕様・実画面への入口

- 画像: [保存](../design/images/image-assets-design.md)、[配置と差し替え](../design/images/image-placement-design.md)、[clipboard](../design/images/image-clipboard-design.md)、[cropと実画面](../design/images/image-crop-design.md)。
- 描画: [塗りと線](../design/graphics/shape-paint-design.md)、[線形gradient](../design/graphics/linear-gradient-design.md)、[pattern](../design/graphics/pattern-paint-design.md)、[α](../design/graphics/color-alpha-design.md)。
- 再利用: [共有Symbol](../design/graphics/symbol-color-design.md)、[埋込View](../design/images/embedded-screen-design.md)、[Popup](../design/images/preview-popup-design.md)、[全画面](../design/images/preview-fullscreen-design.md)。
- 操作と構想: [UX設計](../design/editor/frontend-ux-design.md)、[UI改訂](../design/editor/designer-ui-revision.md)、[機器作成の追加提案](../design/proposals/equipment-authoring-detail-proposal.md)。

## 幾何グループの実装段階

[初回設計](../design/editor/geometric-groups-design.md)に沿い、G1／G2の保存・ドメイン・再利用とG3 Designer接続を実装した。0.22.0でScreenのgroups、所属・描画順・参照の共通検証、作成／解除／名前／一括移動・90度回転／状態／整列・描画順、複製・削除・画面複製・clipboard v3を追加した。TS／Rust共通の不正ケースと、原子性・Undo・再採番を検証する。

Designerはグループ単位の選択・レイヤー行・toolbar／メニュー／右クリック・キー・Inspectorへ接続済み。G4の全体ブラウザ521件と実画面の確認も完了した。内部の部分編集はドメインで拒否し、既存v1／v2 clipboardでgroup情報を失わせない。任意拡縮・入れ子・Symbol定義内グループは後続。ローカルで型（エラー／警告なし）・TS671件・Rust31件・Clippy・関連ブラウザ23件が成功。ブラウザではgroup付きファイル往復・native v3コピー／貼付・Undoも確認した。AstraレビューのProxyコピー、実効状態no-op、Unicode名長の指摘は修正し回帰テストを追加した。G1〜G4の全体CIも成功した。

G3の型（エラー／警告なし）・TS676件、新機能の関連ブラウザ12件が成功。F2の子選択への崩れ、改名Undo後のdraft、IME、Symbol使用先の遅延ガード、非表示時の選択解除はAstraレビューに基づいて修正し、実ブラウザで確認した。

最終の全ブラウザ521件は専用サーバー・2並列の一度の実行ですべて成功した。ライト／ダーク1920×1080の[実画面](../design/editor/geometric-groups-design.md#geometric-groups-screenshots)を撮影し、同じ配置をグループ化した場合と独立配置の場合のプレビュー画素が両テーマで完全一致した。撮影後のプロパティ外観調整も関連12件と型（エラー／警告なし）・buildで再確認した。全体整形と変更文書のローカルリンク284件も成功。

## 型付き読取slotの前段

[表示用adapter](../design/equipment/typed-read-slots-design.md)へbool／numberと構造化した機器／slot keyを追加した。外部名の重複要求を集約し、未割付・未接続・未解決・型不一致・Qualityを区別する。既存数値Textと同じ検証処理を共有し、Rust40件・Clippy・Rust fmt、TS676件・全体整形が成功。Astraレビューと別正常タグの局所成功も確認した。この先行区切りではProject0.22.0・UI・固定SDK revは変更していない。現在のEquipment保存は次節の範囲。Equipmentの保存・台帳UI、動的Symbol、Host、実Hub接続の完成ではない。

## Equipmentの保存と初期台帳

0.23.0で[機器種別・Instance・採用read slot](../design/equipment/equipment-register-design.md)の保存とTS／Rust検証、原子的CRUDを実装した。プロジェクトツリーの「機器」から読取種別の追加・登録・割付・削除を行い、draft保護とUndoへ接続する。未採用と採用未割付を区別し、使用中種別の削除と採用slotの破壊的変更を拒否する。ProjectからReadSlotPlanへ接続した。TS715件・Rust43件・関連ブラウザ24件・型／Clippy／buildが成功。図面との機器参照、動的Symbol、実catalog・Host、正式Runtimeは後続。

## CIの並列化

[実装と実測](../performance/ci-acceleration-results.md)に沿い、frontend／Rust／E2E4shardを並行実行し、従来のcheckへ集約した。アプリ・テストを変えず、同じ526件で旧CI15分54秒→4分25秒／4分31秒、連続2回とも全体成功。Equipmentの保存・初期台帳までを含む型・TS715件・Rust43件とサンプル検証もCIで成功した。従来型のブランチ保護APIは403で読取不可のため、必須チェック設定全体は未確認。保護設定は変更していない。

## 機器とSymbol配置の関連付け

0.24.0で[関連付け・全画面の使用先・削除保護](../design/equipment/equipment-symbol-association.md)を追加した。同じ機器を複数配置で参照し、複製・画面複製でも割付を共有する。共有定義へは機器を埋め込まない。機器付きclipboardは明示拒否。TS728件・Rust44件・関連ブラウザ23件、型／Clippy／buildが成功。静的関連付けまでで、型付きslotの動的描画・実値表示は後続。

## Symbolの読取slotと割付状態

0.25.0で[読取宣言・Text割付・取得前状態の表示](../design/equipment/symbol-read-slots.md)を追加した。共有定義はbool／numberの役割を宣言し、各配置の機器contextから未関連付け・slot欠落・型不一致・未採用・未割付・未接続をText単位で表示する。宣言とTextの追加は一回のUndo。slot単体clipboardは理由付き拒否し、未関連Symbol全体は宣言ごと保持する。TS747件・Rust45件・関連ブラウザ41件、型／Clippy／build／CLIを確認。この区切りの実値受入は後続だった。現在の表示DTO受入は次節の範囲。宣言の追加・未使用行の改名／型変更／削除は後続節で実装済み。動的配色・実Host接続は後続。

## 型付き結果の受入とGood／Quality表示

[ReadSlotViewの受入・session世代・描画](../design/equipment/read-slot-presentation.md)を追加した。Project保存形式は0.25.0を維持する。全採用slot・型・外部名・metadataを照合し、不正入力では値を消す。旧tokenを無視し、同ID／revisionの別Projectや旧frameも表示へ流用しない。Good false／0、Bad／Staleの値消去、SIMと取得由来をメイン・埋込・小窓へ反映する。通常Designerは実Host未接続のため未接続表示を維持する。実値の検証はRust共通fixtureとブラウザテスト入力によるものであり、実Hub動作完了ではない。TS800件・Rust46件・関連ブラウザ27件、型／Clippy／build／全体整形を確認した。

## Symbolのslot宣言編集

[任意名の宣言追加・未使用行の改名／型変更／削除](../design/equipment/symbol-slot-editing.md)を左のプロジェクト設定へ追加した。hidden／lockedを含むText参照中の変更・削除をドメインとUIで保護し、同値編集はno-op。draft・IME・対象世代・Undoへ接続した。表示追加は既存コマンドを共用し、改名の適用後に古い宣言を再作成しない。Project0.25.0を維持し、機器側のslot・外部名を自動変更しない。型0エラー／0警告・TS807件・関連ブラウザ9件・buildと両テーマの実画面を確認。動的配色・実Host接続・Faceplateは後続。

## boolの型付き状態と理由表示

[動的配色の前段](../design/equipment/bool-slot-state.md)として、Goodだけに型付き値を持つ表示結果と、boolのtrue／false／unknownへの純粋な判定を追加した。0／1をboolへ変換せず、元Qualityと未知理由・SIM由来を分離する。返却valueの変更で受理frameが変わらない。invalid理由コードをTextのtooltip・読み上げへ伝え、Good復帰時に消す。メイン・埋込・小窓で同一mount更新を両テーマで確認した。Project0.25.0を維持し、配色の保存宣言・編集UI・図形への適用と実Hostは未実装。最終検証は型0エラー／0警告・TS834件・関連ブラウザ2件・build・全体整形。Rust／共通schemaは変更していない。

## bool Textの状態別文字色

0.26.0で[共有Symbolのbool Textに対する状態別文字色](../design/graphics/bool-text-colors.md)を追加した。true／false／取得不能の3色を保存・編集し、配置の単色より優先する。状態・理由・SIMの文字表示と既存αは維持する。slot変更時の配色解除を同じUndoへまとめ、二重draftの競合は適用前に拒否する。TS／Rustの現行契約とサンプルを更新した。矩形・楕円・配管の動的色、実Host接続・Faceplateは後続。

この区切りは型0エラー／0警告・TS852件・Rust46件・Clippy・Rust fmt・本番build・全体整形・CLIと、関連ブラウザ11件／追加修正後4件の確認が成功。両テーマの実画面を撮影し、設計書へ掲載した。

2026-11-12のフロー図 段階1-A A3bで、Textの`boolColors`（3色）を廃止し、`stateColors: { unknownColor }`（「状態の色に従う」指定）へ置き換えた。bool／state slotのTextが機器種別のslotの状態の定義の色に従い、既知で色なしは通常の色、不明は取得不能の色になる。図形・配管の状態色追従も同じ規則で解決する。schemaVersionは0.37.0のまま。[現行仕様](../design/graphics/bool-text-colors.md)。

## 数値の書式

2026-11-12のフロー図 段階1-Bで、タグ／slotを結合したTextに任意の`format: { decimals, unit }`を追加した。Goodの有限な数値だけを小数桁で丸めて単位を付け、欠測（未接続・更新停止・不良など）には単位を付けない。number slotのTextも同じ書式を使う。Inspectorの「数値の書式」で編集し、タグ一覧の単位を初期値にする。schemaVersionは0.37.0のまま。Tauri実機・実Hubは未確認。[現行仕様](../design/graphics/numeric-format.md)。

## 液位

2026-11-12のフロー図 段階1-Cで、図形`level`（向き・下限・上限・任意の地の色、タグかnumber slotの結合）を追加した。Goodで範囲内の値だけを比例して塗り、欠測は灰の破線枠、範囲外は橙の枠と三角で示して塗らない。SIMの値は塗りを薄くして破線枠を付ける。結合はTextと同じ項目名で、読取の購読・参照一覧・一括置換・slotの使用箇所に入る。schemaVersionは0.37.0のまま。Tauri実機・実Hubは未確認。[現行仕様](../design/graphics/level.md)。

2026-11-13のフロー図 段階1-D前半で、配置の左右・上下反転（任意の`flipX`／`flipY`、trueのときだけ保存）を追加した。矩形・楕円・Polyline・Symbol・Image・液位と定義の内部図形が対象で、Text・トレンドは拒否する。pivotで鏡映してから回転し、描画・選択・接続点・リサイズ・頂点移動とRustの配管端点の照合で同じ変換を使う。反転したSymbol内のTextは読める向きを保つ。schemaVersionは0.37.0のまま。[現行仕様](../design/editor/object-flip-design.md)。

## 塗りつぶした多角形

2026-11-19の#260 P1b-1で、面の図形`polygon`（枠に対する0〜1の頂点3〜64点、矩形・楕円と同じ`paint`・`stateColor`）の保存形式と検証をschema・TS・Rustに追加した。外接矩形を枠に一致させ、隣り合う同じ点と一直線の形を拒否する。共通の契約ケースは`examples/polygon-cases.json`。同日のP1b-2で、描画（`Primitive.svelte`の`<polygon>`、頂点は実寸へ直す。塗り・枠線・状態色・Symbolの単色は矩形・楕円と共用）、描画の外形（miterの先端を含む`getLocalBounds`と枠線のはみ出しの警告）、形そのものの当たり判定（三角形の空いた隅は下の配置へ通し、塗りも枠線もない形も輪郭の近くでつかめる）、部品パレット・挿入メニュー・お気に入り・コマンド`add`からの挿入（初期形は三角形）を加えた。サンプルは`examples/shape-paint.project.json`の2つ。続くP1cで、枠の作り直しの純関数（`polygon-frame.ts`の`reframePolygon`。頂点の外接矩形を新しい枠にし、動かしていない頂点の画面上の位置を回転・反転があっても保つ）と、Inspectorの頂点の欄（今の枠の左上を原点とする実寸、x,yを1行ずつ。頂点の追加・削除もここで行い、拒否の理由を欄の下に出してProjectを変えない）を加えた。同日のP2で、選択中の多角形の頂点のハンドルをドラッグ・方向キーで動かせるようにした（回転・反転のある配置を含む。ドラッグ中は検査せずに形を見せ、離したときに枠を作り直す。拒否したら元の形に戻して理由を出す。1回のドラッグが1回の元に戻す単位）。同日のP3で、挿入の初期形として台形・ひし形・行き先の札（五角形）を部品パレット・挿入メニュー・お気に入りに加え、ホッパー・サイロ・行き先の札を多角形と矩形・楕円・Textだけで作ったSymbol定義のサンプル`examples/polygon-symbols.project.json`（ファイルメニュー「多角形の部品サンプルを開く」）と[操作ガイド](../guides/user-guide.md#guide-056)を加えた。schemaVersionは0.37.0のまま。[設計](../design/graphics/polygon.md)。

## 図形の中の文字

2026-11-20の#305 L1aで、面の図形（矩形・楕円・多角形）の任意の`label`（`text`・`style`・`color`、すべて必須）の保存形式と検証をschema（`$defs/shapeLabel`）・TS（`ShapeLabel`型）・Rustに追加した。`text`は正規化の後で1〜1000文字（JSON Schemaの数え方。サロゲートペアの扱いをTS・Rustで揃える）、`style`はTextと同じ`textStyle`、`color`は`$defs/color`（αなし）。読込時の改行の正規化（CR・CRLF・U+2028・U+2029をLFへ）を`shape.label.text`にも広げた（Symbol定義の中を含む）。rootの`fill`・`colorAlpha`は`label`があっても面の図形では禁止のまま、面の図形以外への`label`（画面切替ボタンの文字列の`label`は別の型）は拒否する。共通の契約ケースは`examples/shape-label-cases.json`。Inspector・コマンドはまだない（L2以降）。schemaVersionは0.37.0のまま。[設計](../design/graphics/shape-label.md)。

2026-11-20の#305 L1bで、面の図形の`label`を描くようにした。文字の領域は矩形・多角形は枠、楕円は内接矩形（幅・高さ÷√2）で、Textの複数行の経路（`MultilineTextPrimitive`。1行・折返し無しも同じ部品）を領域の中央に置き、塗りと枠線の上に描く。文字は`pointer-events: none`で、選択・当たり判定は形のまま。回転は形と一緒に回り、反転は`labelMirror`（軸ごとに自身の反転XOR親の反転）で文字の領域の中心のまわりに打ち消して読める向きにする（親flipX×子rotation 30は画面上で−30°、鏡にならない）。文字色は常に`label.color`で、Symbolの単色モード・状態色・Symbolの縮小図でも変えない。省略の全文は画面の直下の配置の`<title>`で出す（Symbolの子には出さない）。サンプル`examples/shape-label.project.json`（矩形・楕円・ひし形、flipX・flipY・両方、単色と定義の色の反転Symbol、子の回転30を親flipXで置いたSymbol、省略の出る小さな箱、改行を含む文言）を足し、`e2e/shape-label.spec.ts`で両テーマの描画を確かめる。Inspector（L2）はまだない。

2026-11-20の#305 L2で、Inspectorに矩形・楕円・多角形の「文字」フォームを足した。塗り・状態色と同じく独立したdraftを持ち（未適用の保護・一括の事前検証も同じ仕組み）、objectフォームの後ろに置く。欄は文言（Enterは改行、Ctrl／⌘＋Enterか「文字を適用」で確定、IME変換中は確定しない）・文字サイズ（Enter・blurで確定）・太さ・左右揃え・折返し・文字色。文言を空にして確定すると`label`を消す。`label`が無い間は既定値（16・標準・中央・折返し`word`、文字色は見える塗りの色とのコントラスト比で`#ffffff`／`#0f172a`、塗りが単色でなければ`canvasColors`の文字色）を出し、文言と同じ確定で入る。コマンドは`update`の`label`（`null`は削除、改行の正規化と保存契約と同じ検査、同じ値はno-op、1確定1Undo）。レイヤーの絞込みで文言から図形を探せる。複製・配列複製・貼付け（同じ／別のProject）・JSONとpackageの往復で`label`が保たれることを単体試験で確かめ、`e2e/shape-label-edit.spec.ts`で両テーマの編集を確かめる。
2026-11-20の#305 L3で、多角形の初期形「手入力の箱」（上辺が右上がりの四角形）を部品パレット・挿入メニュー・お気に入りに足し、工程の箱10・ひし形3・手入力の箱1・端子2を`label`だけで置いて矢印でつないだサンプル（`examples/shape-label-flow.project.json`、ファイルメニューの「フロー図のサンプルを開く」）と操作ガイドを足した。#305は完了。Rust・TSのサンプル検査と`e2e/shape-label-flow.spec.ts`（両テーマ）・`e2e/polygon.spec.ts`で確かめた。
2026-12-03の#343 B1で、矩形・楕円・多角形・Polylineが任意の`binding`（タグ）と`boolColor`（真・偽の色と取得不能の色。真・偽は`blink`・`blinkColor`を持てる）を持つ保存形式と検査をschema（`$defs/boolColor`・`$defs/boolColorState`）・TS（`BoolColor`型・`validateBoolColors`）・Rustに追加した。`binding`と`boolColor`は両方あるか両方ないか、`stateColor`とは同時に持てない。面の図形は有効な単色塗りのときだけ持てる（Polylineは条件なし）。Symbol定義の中の図形が持つこと、`unknownColor`が真・偽の色と同じ（大文字小文字を区別しない）ことは理由つきで拒否する。TSの`shapeTagBindings`に図形の`binding`を足し、Rustの`text_bindings`が返すことを試験で確かめた。共通の契約ケースは`examples/shape-bit-color-cases.json`（37件）。描画（B2）・Inspector・参照一覧の画面・タグの置換の操作（B3）はまだない。schemaVersionは0.37.0のまま。[設計](../design/graphics/shape-bit-color.md)。

2026-12-03の#343 B2で、画面直下の矩形・楕円・多角形・Polylineが`binding`の読取で`boolColor`の色に変わる描画を入れた。評価は画面直下のTextのbool表示と同じ`presentScreenBool`（`bool-color-paint.ts`の`resolveBoolColorPaint`、`resolveScreenStatePaint`から呼ぶ）で、Goodのbitはtrue／falseの色と点滅、それ以外・読取の無い所（編集画面など）は`unknownColor`（点滅なし）。α・opacity・枠線は保ち、点滅・編集画面と動きを減らす設定と印刷で止める規則・分岐の点は#310・A6-3の経路をそのまま使う。取得不能のあいだ、面は外周に破線の印（`data-bool-color-unknown`、幅2、`6 4`、色は`#ffffff`／`#0f172a`のうち取得不能の色とのコントラスト比が大きい方）、線は線そのものを同じ刻みの破線（矢印は実線）にし、画面直下の配置の`<title>`に`取得不能: 理由`を出す。`bool-color.test.ts`と`e2e/shape-bit-color.spec.ts`（両テーマ。true→false→Bad→falseの塗り・線・矢印・分岐の点・破線の印・点滅・編集画面で止まる）で確かめた。Inspector（B3）・参照一覧・サンプル（B4）はまだない。

2026-12-03の#343 B3で、Inspectorの画面直下の矩形・楕円・多角形・線に「タグの色」のフォーム（`ShapeBoolColor.svelte`、`data-editor-form="bool-color"`）を足した。欄はタグ（外部名。「タグを選択」の窓はbitのタグだけを互換とする）・真・偽・取得不能の色と、真・偽それぞれの点滅（`BoolDisplayFields.svelte`を文字の欄なしで使う）。適用で1履歴（Editorの`tagColor`で`binding`と`boolColor`を一緒に付け外しする）。既定の色は真`#16a34a`・偽は今の塗り（線は線の色）・取得不能`#d97706`。`stateColor`で追従している図形と単色でない塗りは理由つきで拒否し、逆に`boolColor`を持つ図形への状態色の追従も拒否する。文字のある面の図形には、真・偽・点滅の消灯側・取得不能の塗りの上に文字を置いた見本を並べ、labelが無い図形の文字の既定の色は、それらのすべてに対するコントラスト比の最小が大きい方を選ぶ（`shape-label.ts`の`boolColorLabelColor`）。見本と既定の文字色は描画と同じ順に、塗りのαは塗りだけ、配置の不透明度は塗りと文字の両方に掛けて比べる。元に戻す・やり直しの後も見本は欄の今の値から描き直す。参照の一覧・置換の差分は、名前の無い配置を種類と順序（`矩形 60`・`線 61`・`液位`・`表`など、面の図形は文字も添えて`矩形 60「加熱」`）で示し、面の図形の文字でも探せる（`binding-references.ts`の`usageLabel`）。フォームは適用バーを押し下げないよう、図形の文字と同じくobjectフォームの後ろに置いた。`forms/bool-color.test.ts`と`e2e/shape-bool-color.spec.ts`（両テーマ。矩形を窓から・線を手入力で同じタグへ結び、参照の一覧に2配置、一括置換、保存・再読込）で確かめた。サンプル・操作ガイド（B4）はまだない。複数選択の一括編集は入れていない（設計のとおり）。

2026-12-04の#313 P3で、論理記号でつないだインターロック図のサンプル`examples/logic-interlock.project.json`を足した（ファイルメニューの「インターロック図のサンプルを開く」）。条件の箱10・AND2・OR2（1つは4入力、左辺の`at`は0.125/0.375/0.625/0.875）・NOT・SR（左辺0.25/0.75）・タイマ・出力の箱を、両端とも接続済みの線17本でつなぎ、すべての図形と線が`PLC01.Intlk.…`のbitのタグ（#343の`binding`＋`boolColor`）を持つ。開く経路は`App.svelte`の`openInterlockSample`、Rustの`logic_interlock_sample_is_valid`、TSの`logic-interlock.test.ts`、e2eの`e2e/logic-interlock.spec.ts`（実際のORの凹んだ左辺へ4本を等倍で吸着し、各端点が枠の左ではなく外周に付くこと・高さ変更への追従・保存と再読込を両テーマで確かめ、条件のタグのGood true／Good false／Badの切替で色と取得不能の印が変わることも確かめる）。操作ガイドにも追記した。
2026-12-04の#313 P2で、論理図の記号の初期形と部品パレットの分類「論理・フロー」を入れた。`lib/polygon-presets.ts`に多角形の初期形`logicAnd`（19点）・`logicOr`（36点）・`logicNot`（三角形、初期の`label`は`NOT`）と文字つき矩形の初期形`logicSetReset`（`S`・`R`の2行、左揃え）・`logicTimer`（`T`）を足し、`AddKind`・`placement-handler.ts`・`PartPalette.svelte`・挿入メニュー・お気に入り・アイコンを揃えた。保存形式は変わらない（schemaVersion据え置き）。検証は`polygon-presets.test.ts`・`favorites.test.ts`・`e2e/logic-symbols.spec.ts`（両テーマ）・`e2e/builtin-parts.spec.ts`。接続点の`at`（P1）とサンプル（P3）は別段。
2026-12-04の#343 B4で、フロー図のサンプル（`examples/shape-label-flow.project.json`）の工程の箱10個に工程ごとのbitのタグ（`PLC01.Step.…`。偽は今の淡い青、真は緑、「バーナ 点火」だけ真を薄くする点滅）を、「風量 規定値以上」から「バーナ 点火」への矢印に条件のタグ（`PLC01.Cond.AirFlowOk`）を結び、配色元のTextを置かずに今の工程の箱だけ塗りが変わる見本にした。読取の無い編集画面では全部が取得不能の色と印になる。操作ガイドに「図形・線をタグの値で色替えする」を足した。#343のB1〜B4は完了。`e2e/shape-label-flow-tags.spec.ts`（両テーマ。読取の届く前の取得不能・今の工程だけ緑・表示プレビューの点滅・工程の移動と条件の解除）で確かめ、試験用の読取の注入は`e2e/helpers/read-harness.ts`へ移した。実Hub・WebView2での見え方は未確認。

2026-12-18の#598 S1で、画面直下のタグを結合したTextに任意の`stateDisplay`（`$defs/textStateDisplay`。機器種別の`stateDisplay`と同じ`source`・`rows`・`otherwise`に`unknownColor`）を足し、整数の値（またはbit）で文言と色を替えるようにした（schema・TS・Rust・共通の契約`examples/state-text-cases.json`）。`boolDisplay`・`format`・`slotBinding`・`stateColors`・`equipmentProperty`・`alarmColor`とは同時に持てず、`binding`が要る。行の値の重複、`stateDisplay`の取得不能の色が行・該当なしの色と同じものは拒否する。既存の`boolDisplay`は旧版の保存を開けるよう読込みでは拒否せず、Inspectorで取得不能の色が真・偽と同じなら警告する（回帰ケースを契約に置いた）。表示プレビュー・運転表示は行の文言と色・点滅、取得不能は理由の文字と`unknownColor`、bool・整数でない値は「-- · 型不一致」。編集画面（本体・ミニマップ）は、真偽・状態の表示を持つTextを読取の値でなく元の`text`と`unknownColor`で出す（D3のC。`boolDisplay`も同じ）。`state-text-contract.test.ts`と`e2e/state-text.spec.ts`（両テーマ）で確かめた。schemaVersionは据え置き。同日のS2で、Inspectorの「値の表示」に「値（書式）／真偽で文言と色／状態で文言と色」の選択を置き、今の「数値の書式」と「bool の表示」の2つのフォームを1つにまとめた（1回の適用で`format`・`boolDisplay`・`stateDisplay`を排他に置く1履歴）。状態の表の欄（元の値・行の追加・削除・並べ替え・値・文字・色・点滅・該当なし・取得不能の色・例を入れる、行の横の問題の表示）は共有の部品で、取得不能の色が行・該当なしの色と同じなら適用しない。`alarmColor`のTextでは真偽・状態を選べず、状態色の追従先がある真偽から別の表示へは替えられない（理由を出す）。Symbol定義の中のslotのTextは今の数値の書式のまま。`text-display.test.ts`と`e2e/state-text.spec.ts`（両テーマ、設定→適用→プレビュー→Undo→やり直し→保存・再読込→離れたら確定）で確かめた。

2026-12-18の#598 S3で、矩形・楕円・多角形の`label`に任意の`binding`・`boolDisplay`・`stateDisplay`を足した（保存版0.37.0のまま）。`binding`と表示は両方あるか両方ないか、真偽と状態は排他、Symbol定義の中は拒否（D2=A）。`stateDisplay`はTextと同じく行の値の重複と取得不能の色の重なりを拒否し、`label.boolDisplay`は新しい項目なので図形の`boolColor`（#343）と同じく取得不能の色が真・偽と同じものも拒否する（Textの既存の`boolDisplay`は互換のため拒否しないまま）。読取はRustの`text_bindings`とTSの`shapeTagBindings`に入り、参照の一覧は塗りと文字を「· 塗り」「· 文字」の2件に分け、一括の置換は両方を置き換える。描画はTextと同じ解決の順（`presentShapeLabel`。編集画面・ミニマップは元の文言と取得不能の色）で、文字の計測・省略の全文・点滅を通し、取得不能は配置の`<title>`に理由（塗りと文字の両方なら「取得不能（塗り）」「取得不能（文字）」の2行）。Inspectorの「文字」フォームの適用は保存の文字の状態表示を保つ。`state-text-contract.test.ts`（契約ケースに受理4・拒否8）・Rustの`shared_state_text_contract`・`text_bindings_include_shape_label_bindings`・`shape-label-display.test.ts`・`e2e/shape-label-state-text.spec.ts`（両テーマ、塗りと文字の別のタグ、0→1→2→Bad→0、編集画面の元の文言、運転表示、参照の一覧と一括の置換）で確かめた。フロー図のサンプルはS5で足した。

2026-12-18の#598 S4で、図形の中の文字（矩形・楕円・多角形の`label`）の状態表示のInspectorを足した。文字のフォームの後ろの「文字の状態表示」フォーム（`designer/ShapeLabelDisplay.svelte`・`designer/forms/shape-label-display.ts`）は、`label`がある画面直下の図形だけに出す（Symbol定義の中は出さない）。タグ（今のタグの選択の窓を使い回し、真偽はbit・状態は数値のタグを候補にする）と「図形と同じタグ」（図形の`binding`を写す。図形にタグが無いときは無効にして理由を出す）、表示の選択（使わない／真偽で文言と色／状態で文言と色）、Textと同じ共有の欄（`BoolDisplayFields`・`StateDisplayFields`）を持つ。適用は`label`を丸ごと置く1つの`update`で1履歴、タグを空にするか「使わない」にするとタグと表示を同じ履歴で外す。取得不能の色が真・偽（状態は行・該当なし）の色と同じなら、警告でなく適用を止める。見本は各行の文字色を図形の塗り（#343の`boolColor`の真・偽・取得不能の塗りがあればそのすべて、無ければ今の単色の塗り、塗りなし・グラデーションは背景）の上に置き、`canvas-colors.ts`の`contrastRatio`で4.5未満の組に注記する（保存は拒否しない）。未適用の入力の保護と一括の事前検証は「文字」フォームと同じ仕組みで、文字のフォームの後に送る（`data-draft-order="last"`）。`shape-label-display-form.test.ts`・`e2e/shape-label-state-text-edit.spec.ts`（両テーマ。状態の設定→適用→表示プレビュー→Undo／Redo→保存・再読込、タグを空にして外す、真偽の「図形と同じタグ」と同じ色での適用停止、タグの無い図形での無効化）で確かめた。

2026-12-18の#598 S5で、フロー図のサンプル（`examples/shape-label-flow.project.json`）の工程の箱「バーナ 点火」の文字に状態表示を足した。塗りは今の工程のbit（`PLC01.Step.Ignition`）のまま、文字は別の状態のタグ`PLC01.Burner.Status`で、値0・1・2を「バーナ 停止」「バーナ 運転中」「バーナ 異常」（点滅）、該当なしを「バーナ 不明」にする。文字色は、取得不能の色（`#111827`。塗りの取得不能の橙と同じにすると理由の文字が溶けるため別の色）を含め、箱の塗り（淡い青・緑・取得不能の橙）のどれの上でもコントラスト比4.5以上の濃い色にした。操作ガイドに画面直下のTextの「値の表示」（真偽・状態で文言と色、S2）と図形の「文字の状態表示」（S4）の操作を足した。`shape-label.test.ts`（サンプルの文字の状態表示は1箱だけ、文字と塗りの全色の組のコントラスト比）・Rustの`flow_sample_burner_box_reads_its_label_state_tag`（購読に塗りと文字の2つのタグ）・`e2e/shape-label-flow-tags.spec.ts`（両テーマ。編集画面の元の文言、表示プレビューで運転中→異常（点滅）→取得不能→停止、文字だけ取得不能でも塗りはbitのまま、塗りも文字も取得不能のときの橙と別の文字色）で確かめた。これで#598のS1〜S5が揃った。

2026-12-24の#344 P1で、矩形に任意の`form`（角丸`rounded`／両脇の縦線`sideLines`）の保存形式・描画・文字の領域・線の接続を入れた。続くP2で、初期形「端子」「両脇に縦線の箱」、Inspectorの「矩形の形」、フロー図のサンプルの置き換えを入れ、#344は完了（[設計](../design/graphics/rectangle-form.md)）。

2026-12-25の#345 A1で、Symbolの配置ごとの文言の保存形式（定義の`textArguments`、文字の`textArgument`、配置の`textValues`）・検査・表示・表示言語・ひな形の置き換えを入れた（保存版0.38.0のまま）。値が無い配置は定義の文言、空の値は文字を出さない。続くA2で、宣言・参照・値の編集コマンドと、差し替え・貼付け・文字だけのコピーの扱いを入れた。A3の1つ目で、宣言の一覧・文字への付け外し・配置の文言のフォーム・差し替えの確認と[操作ガイド](../guides/user-guide.md#guide-symbol-text-argument)を入れた。2つ目で、レイヤーの検索と共有定義の使用先の一覧に配置の文言を足し、#345の実装を終えた。デスクトップ版の受入は未実施。[設計](../design/graphics/symbol-text-argument.md)。

2026-12-04の#313 P1で、線の端の接続（`endpointConnection`）に辺の上の位置`at`（0より大きく1より小さい数、`top`・`right`・`bottom`・`left`のときだけ。無い＝0.5で、0.5は保存しない）を足した。位置は割合の空間の点（矩形・Symbolは辺の上の割合の点、楕円は外周と`u = at`／`v = at`の線の交点、多角形は#306の式の0.5を`at`に置き換えたもの）に枠の幅・高さを掛け、TS（`connectionAnchorRatio`）とRust（`anchor_ratio`）で同じ式・同じ順序。schemaは`at`の範囲・0.5の拒否・`center`での拒否を持ち、保存版は0.37.0のまま。線の端のドラッグと連続配置の作図の吸着は辺の上の1/8刻みの7点（中央だけ今の大きさの輪、ほかは小さい輪）から画面上12px以内の最も近い点を選ぶ。Inspectorの接続先側と接続設定の「接続中」に辺と位置（例「左 · 25%」、中央は辺だけ）を出す。数値の入力欄は作っていない（接続設定で同じ接続先・辺を適用し直したときは`at`を保つ）。複製・配列複製・コピー貼付け・画面の複製・保存・再読込で`at`が保たれる。共通の契約ケース（`examples/connection-cases.json`に10件）をRustとTSが通し、`e2e/connection-edge-positions.spec.ts`（両テーマ。高さ100の図形の左辺へ4本を別々の位置へ吸着し、移動・大きさの変更に追従し、保存・再読込で保たれる）で確かめた。記号の初期形（P2）は別の作業。

2026-11-21のIssue #306 E2で、このサンプルの15本の矢印の両端を箱（矩形・楕円・多角形）のanchorへ接続し、箱を動かしても線が離れないフロー図の見本にした（保存版0.37.0のまま）。接続先の候補・接続中の表示は、名前の無い図形を型名（`rectangle · 3`）でなく種類と配置順（`矩形 · 配置4`）で示す（`connections.ts`の`connectionTargetLabel`）。操作ガイドに図形への接続・多角形のanchor・凹んだ形でanchorが動く注意を足した。TSの`shape-label.test.ts`・`connections-area.test.ts`、Rustの`shape_label_flow_sample_is_valid`、`e2e/shape-label-flow.spec.ts`（両テーマ。Inspectorでの接続先の表示・箱のドラッグでの追従・保存と再読込）で確かめた。残りはE3（端のドラッグで吸着）・E4（作成中の吸着）。

2026-11-21のIssue #306 E3で、接続していない線の端をドラッグしてanchorの近く（画面上12px）で離すと接続するようにした。判定は`connection-snap.ts`、吸着中はanchorに選択色の輪を出し、確定は`set-line-connection`の1回（Undo 1回）。Altで吸着を止める。group・ロックの線と非表示の配置は対象外。TSの`connection-snap.test.ts`と`e2e/connections.spec.ts`（両テーマ）で確かめた。残りはE4（作成中の吸着）。

## 表

2026-11-13のフロー図 段階1-Fの第1段で、図形`table`（列幅・行の高さの比、固定の文字のセル、セルの塗り・文字色、罫線、地）を追加した。Inspectorではセルの文字・色をタブ区切りで入力し、表計算ソフトから貼り付けられる。文字を含むので反転できない。同日の第2段の2aで、画面の表のセルをタグに結合できるようにした（セルの`binding`と数値の`format`。値・品質の表示はTextの数値表示と同じ）。Inspectorでは「セルのタグ」「セルの書式」をタブ区切りで入力する。Rustの`text_bindings`とTSの`shapeTagBindings`が表のセルを返し、読取・参照一覧・一括置換・貼り付けが表に対応した。Symbol定義内のセルのタグは拒否する。続く2bで、Symbol定義の中の表のセルを宣言済みの読取slotに結合できるようにした（セルの`slotBinding`・`stateColors`・`format`。状態の文字・色と書式付きの数値はslotに結合したTextと同じ規則）。Inspectorでは定義の編集中に「セルのslot」「セルの書式」「セルの取得不能の色」を出す。slotの使用箇所・状態一覧・改名や削除の拒否が表のセルに対応した。schemaVersionは0.37.0のまま。Tauri実機は未確認。[現行仕様](../design/graphics/table.md)。

## 画面切替ボタン

2026-11-13のフロー図 段階2-Aで、画面の直下にだけ置ける配置`navButton`（行き先は画面・戻る・進む、文字・文字サイズ・塗り・文字色と任意の現在の画面の色）を追加した。行き先の画面の存在をRust・TSで検査し、自身の画面も行き先にできる。行き先が表示中の画面のボタンは現在の画面の色で描く。表示プレビューで押す（クリック・Enter・Space）と行き先の画面へ移り、画面タブも追従する。編集中は選択だけで移らない。戻る・進む・未設定はプレビューでは押せず薄く描く（履歴は2-Cの運転表示）。行き先になっている画面は削除できず、行き先の画面がないProjectへの貼付けでは行き先を外す。schemaVersionは0.37.0のまま。[仕様](../design/graphics/nav-button.md)。Tauri実機は未確認。
2026-11-14のフロー図 段階2-C（前半）で、Project 直下の任意の`operatorFrame`（開始・ヘッダー・フッター画面。中身が空なら保存しない）を追加した。指定した画面の存在、3画面が別であること、ヘッダー・フッターの画面を画面切替ボタンの行き先にしないことをRust・TSで検査し、枠で使っている画面の削除は理由を示して止める。サイドバー「プロジェクト設定」の「運転表示の設定」で選び、1つの編集コマンドで適用する（元に戻せる）。schemaVersionは0.37.0のまま。[仕様](../design/graphics/operator-frame.md)。Tauri実機は未確認。

2026-11-14のフロー図 段階2-C（後半）で、表示プレビューの入口「運転表示」から開く`OperatorView`を追加した。Designer のUIの上に全面で重ね（裏は`inert`）、ヘッダー・フッターを主画面の幅に合わせて上下に別の描画として置き、全体を窓に収める。自前の現在の画面と履歴（戻る・進む、最大50）を持ち、Designer の画面・選択・画面タブは変えない。画面切替ボタンは枠と主画面のどれでも押せ、強調は運転表示の現在の画面に従う。全画面は既存の全画面の仕組みを流用し、Escか終了ボタンで戻る。読取値・模擬・欠測と機器の読取詳細の小窓はプレビューと同じ。工程図サンプルにヘッダー（ボタン3つと時計）・フッターと`operatorFrame`を入れた。トレンドの配置からはプレビューと同じ履歴トレンドの窓を開ける（同日の後続、窓は運転表示の中に重ね、Escは窓を先に閉じる）。正式なRuntimeではなく表示確認の一形態。Tauri実機は未確認。

2026-11-14の段階3-B（警報）で、Project 直下の任意の`alarms`（点滅の設定と警報の定義。しきい値は HH／H／L／LL、bit は ON か OFF で発生）を schema・Rust・TS で揃え、限界の順序・deadband・名前と id の重複を検査する（タグの型は編集のときだけ）。サイドバー「プロジェクト設定」の「警報の設定」で、一覧から追加・複製・削除・有効の切替、選んだ定義を下の詳細で編集する（元に戻せる）。工程図サンプルに定義を2つ入れた。評価・表示・host は 3-C 以降。[設計](../design/runtime/alarm-stage3-design.md)§3。Tauri実機は未確認。

2026-11-15の段階3-C1（警報）で、デスクトップ版の Project を開く・保存するを host の command `project_open`・`project_save` に移した。host が自分のダイアログでファイルを選び、読み書きする（webview はパスを持たず、host が返す `fileId` で指す）。保存は、開いた・保存したファイルへ同じ形式（`.json`／`.bantoscada`）なら上書き、新しい Project・サンプル・画像を足して形式が変わったときと「名前を付けて保存」（Ctrl+Shift+S）はダイアログで選ぶ。書込みは一時ファイルからの置換で、書込みの前に Admin を確かめる（開発・初期設定では認証無効の Admin なのでログイン不要）。ブラウザ版はいままでどおりダウンロード。警報の定義の適用（`apply`）は 3-C2。[設計](../design/runtime/alarm-stage3-design.md)§5.2。Tauri実機で新規保存・上書き・名前を付けて保存・画像追加後の`.bantoscada`のダイアログ・置換確認を確認済み（2026-11-15）。

段階3-C2a（警報）の保存基盤として、端末全体の排他 lock と永続世代番号、Project ごとの独立した警報 SQLite に適用済み定義・イベント・最後の状態・session を追加した。世代番号は DB の session より先に保存し、番号の欠番は再利用しない。起動時は全警報 DB の session 世代番号と端末設定を比べ、設定の巻戻し・喪失を拒否する（session がまだ一件も無い初回適用の DB と、schema transaction 前の空 DB は受け入れる）。警報 DB は `Arc<AlarmTerminal>` で端末 lock の所有権を保持して開き、端末設定は DB を開いたまま更新でき、書込み transaction は即時に書込み権を確保する。適用・状態とイベント、強制終了後の証拠・新 session の開始はそれぞれ同一 transaction にし、既存の行をすべて引継ぎか終了に分類したことを DB 内で確かめる。適用時は評価 hash と表示情報の condition id 集合を照合する。復元計画は ConditionSpec から評価 hash を計算し、session 開始 transaction は適用済み hash 集合との一致と端末で直近に予約した未使用の世代番号を一度消費する。condition のイベントには書込み時の名前・message・severity・限界名を固定し、定義の改名や削除後も履歴に残す。削除済み condition の終端は直前のイベントの表示情報を引き継ぐ。別 Project に切り替えた後に旧 session が停止なしで残っても、新 session を作らず終端の証拠を書いて閉じられる。状態不明期間の始まりは壁時計の最大値でなく最後のイベント通番から取る。最後の状態から評価 hash と接続先が合う行だけ純粋 Engine へ復元する計画を作り、外れる行の終了イベントも新 session の transaction に含める。無効にした condition は削除と区別して「定義の変更」で終え、適用時と session 開始時に終了理由を DB 内の定義と照合する。condition のイベントは同じ transaction の状態更新か削除を伴う。専用 Hub 購読と評価、Tauri IPC、`project_save.apply` は 3-C2b／c で接続するため、現時点で Engine は動かない。隔離一時 DB の検証であり、Tauri 実機・実 Hub の確認ではない。[設計](../design/runtime/alarm-stage3-design.md)§5・§10。

段階3-C2b（警報）は、専用の TagClient SDK 購読から値・接続状態を評価し、タイマー満了・ACK を同じ処理列に入れた。状態とイベントを警報 DB に確定してから Engine を進める。ループバック Hub と隔離 DB で発生・ACK・停止、未解決タグ、接続世代の変更、DB 失敗時の停止を検証済み。実 Hub・Tauri 実機は未確認。[設計](../design/runtime/alarm-stage3-design.md)§5。

段階3-C2c（警報）は、host が `ProjectFiles::path(fileId)` から保存済み `.json`／`.bantoscada` を読み直して定義を展開し、ファイル hash と評価 hash を記録する。保存成功後の `project_save.apply` は書込み結果と別に返し、別 Project の保存では監視を切り替えない。明示 `alarm_apply` は未確認の回の列を確かめ、同じ Project・接続先なら session を保って定義を更新し、別 Project では切替中の記録、旧 session 停止、新 Project の適用、旧 Project の終端、新 session 開始の順に進める。起動時は適用済み定義から復元し、切替中の記録も照合する。`alarm_snapshot`・`alarm_changed`・`alarm_ack`・`alarm_history` を Tauri に接続し、画面は世代番号と変更連番で通知を突き合わせる。Tauri 実機・実 Hub での適用・切替はオーナー確認待ち。[設計](../design/runtime/alarm-stage3-design.md)§5・§10。

2026-11-16の段階3-C3a（警報）で、警報 DB への書込みが SQLite・I/O で失敗しても評価を続け、書けなかったイベントは件数だけ数えるようにした。失敗中は ACK と定義の適用を`historyUnwritable`で拒否し、5秒ごとに再試行する。回復したら`unrecordedPeriod`イベントと最後の状態の全件書直しを一つの transaction で行う。停止時に書き直せなければ session を停止なしで残し、次の起動の状態不明期間に任せる。snapshot の`historyWriteFailure`で、ヘッダーに「履歴に書けません」を出す。実 Hub 106タグで DB をロックし、ACK の拒否・適用の拒否・解除後の回復と`unrecordedPeriod`の記録を確認した（2026-11-16）。未記録件数が1件以上の場合と、失敗中の停止から次回起動の`unknownPeriod`は単体試験だけ。[設計](../design/runtime/alarm-stage3-design.md)§5.3。

2026-11-16の段階3-C3b（警報）で、Engine が10秒ごと（期限5秒、同時に1件）に使うタグの現在値を REST で読み直す。購読の値が届かず接続の世代も変わらないのに読んだ値が受理済みの値と食い違えば、読んだ値を評価に使って購読を張り直す。読み直しの失敗が30秒続くか、張り直しが3回続けて失敗すると Engine 単位の評価不能「受信の途絶」にし、解けたら購読のいまの値から評価し直す。snapshot の`rereadFailure`で、ヘッダーに「値の読み直しに失敗（n 回）」を出す。既定値で動き、変更の画面は無い。ループバック Hub で食い違い・途絶・回復を試験した。Tauri 実機・実 Hub は未確認。購読が無言で止まり値も変わらない場合は見分けられない（上流の課題）。[設計](../design/runtime/alarm-stage3-design.md)§4.5。

## 警報の小札

2026-11-17の段階3 3-D1で、画面の直下に置く警報の小札`alarmBadge`（`alarmId`・しきい値の`limit`・`text`・`style`のfontSize・fontWeight）を追加した。指す定義と限界が Project にあることを TS・Rust の両方で検査し、使用中の定義・限界は警報の設定で削除・変更できない。状態（不明・正常・発生中・未確認・復帰・未確認・評価不能、発生中に評価不能が重なると「?」）は純関数`alarm-view.ts`で snapshot から導き、モジュールの$stateで編集・プレビュー・運転表示に同じ状態を配る。色は部品で固定し、`aria-label`に状態の文字を入れる。`blinkUnacked`のときだけ未確認を点滅し、「動きを減らす」では止める。ブラウザ版のe2eはDEVだけで差し込むモックの警報feedで状態を変える。schemaVersionは0.37.0のまま。[仕様](../design/graphics/alarm-badge.md)。`alarm-view.test.ts`・`alarm-badge.test.ts`・`examples/alarm-badge-cases.json`（Rust・TS共通）・`e2e/alarm-badge.spec.ts`で確認。Symbol定義内の小札は未実装、Tauri実機は未確認。

## 数値の警報の色

2026-11-20 の #304 V1a で、画面直下のタグを結合した Text に任意の`alarmColor: { alarmId }`を足した（保存形式・TS／Rust の検査・共通の契約ケース・編集コマンド・使用中の定義の削除の拒否・clipboard と貼り付け）。指す定義があることだけを確かめ、種類・限界・`enabled`・タグの一致は問わない。schemaVersion は 0.37.0 のまま。同日の V1b で状態の合成の純関数`alarm-value-color.ts`を足した。同日の V2a で描画を足した。文字色は画面の背景とのコントラスト比で色ごとに明るい組・暗い組を選び、どちらも 4.5 に届かない背景では暗い組の色に黒の縁取りを付ける。未確認は下線で示し、`blinkUnacked`のときは下線だけが点滅する（「動きを減らす」では止めて出したまま）。説明（`aria-label`・`<title>`）の後ろに警報の状態の文字を足す。編集・プレビュー・運転表示・ミニマップ・小窓・埋込画面（埋め込まれた画面の背景で選ぶ）で同じ組になる（小窓の経路は e2e 未確認）。サンプル`examples/alarm-value-color.project.json`を足した。同日の V2b で Inspector の「警報の色」フォーム（同じタグの定義を先に並べる、無効の定義は「（無効）」、定義が無ければ無効）と操作ガイドを足した。`alarmColor`を持つ Text では bool の表示のフォームの代わりに解除の案内を出す。[仕様](../design/graphics/alarm-value-color.md)。`alarm-references.test.ts`・`examples/alarm-value-color-cases.json`（Rust・TS 共通）・`alarm-value-paint.test.ts`・`designer/forms/alarm-color.test.ts`・`e2e/alarm-value-color.spec.ts`（両テーマ）・`e2e/alarm-value-color-form.spec.ts`で確認。Tauri実機は未確認。

## 最新の警報の帯

2026-11-17の段階3 3-D2で、画面の直下に置く最新の警報の帯`alarmBanner`（`style`のfontSize・fontWeightだけを持ち、指す定義は無い）を追加した。純関数`alarm-banner.ts`で snapshot から、停止中（status の理由）・監視できていない（Engine単位の評価不能、選んだ1件は出さない）・別Project・警報なしを出し、監視中は未確認を先に→severityの高い順→同じ定義で上位の限界がある下位を落とす→新しい順（orderKey・時刻・id）で1件を選んで「時刻・名前・メッセージ」と件数を出す。condition単位の評価不能があれば件数と主な理由を常に添える。色は小札と同じ配色で部品に固定し、停止中などは小札の「不明」と同じ斜線、主の文字は幅に収まらなければ「…」で省略し、`aria-label`に全文を入れる。`blinkUnacked`のときだけ未確認を点滅し、「動きを減らす」では止める。schemaVersionは0.37.0のまま。[仕様](../design/graphics/alarm-banner.md)。`alarm-banner.test.ts`・`examples/alarm-banner-cases.json`（Rust・TS共通）・`e2e/alarm-banner.spec.ts`で確認。Tauri実機は未確認。

## 画面に置く警報の一覧

2026-12-25に、[画面に置く一覧の部品](../design/graphics/event-list-part.md)のS1・S2として、画面の直下に置く`eventList`を追加した。出すのは今出ている警報（`source: "alarmCurrent"`）だけで、行と並びはアラーム一覧の窓の「現在」と同じ。見出し（訳付き）・列・文字サイズを設定でき、1つの画面に8個まで置ける。枠の外に隠れた未確認の件数を出し、「一覧を開く」で窓を開く。編集画面では見本の行を出す。S3で、選んだ警報のACKを足した（`ack: true`の配置だけ。新しく置くと付き、Inspectorで切れる）。送り方・権限・結果の文は窓と同じで、「すべてACK」は窓だけ。部品はログインを持たず、要る構成では窓へ案内する。S4aで、出すものに警報の履歴（`source: "alarmHistory"`）を足した。新しい100件を出し、置いた部品のすべてが1回の照会を共有する。変化の知らせで5秒に1回まで、知らせが無くても30秒ごとに読み直し、読めなければ「更新が止まっています」と出す。下を見ている間は表を動かさず「新しい出来事 n 件」を出す。S4bで、操作履歴（`source: "operationHistory"`）を足した。Runtimeだけで動き、この端末の操作と札の履歴を操作履歴の窓と同じ行で新しい100件出す。この端末の書込みと札の変化で読み直し、札の履歴を読めなくても操作の行は出す。Editorのプレビューでは「Runtime で表示します」と出す。行の文は日本語だけ。S5で、トレンドを部品パネル・お気に入り・右クリックから置き（定義が無ければ作成の窓へ案内する）、コピー・切り取り・貼付けできるようにした。貼付けは同じidの定義を指し、定義の無いProjectへは理由を出して貼り付けない。S6aで、ブラウザの運転端末でも、画面に置いた警報の履歴を出すようにした（すべての種類の新しい100件。読める条件は今のACK履歴と同じ）。S6bで、操作権限のあるブラウザの運転端末に、画面に置いた操作履歴を出すようにした（本体の操作の記録の新しい100件。札の記録は混ぜない）。デスクトップ版（WebView2）とブラウザの運転端末の実機では未確認。

## アラーム一覧の窓とブザー

2026-11-17の段階3 3-E1で、Project に保存しないアラーム一覧の窓を追加した。「現在」タブは Normal でない condition と評価不能の condition を未確認→severity→新しい順に出し、選んだ行の ACK と「すべて ACK」（最新の snapshot に出ている未確認の回だけ）を送る。結果は行ごとに出し、「別の回」は最新の回で取り直す。「履歴」タブは`alarm_history`を期間・種類で照会し、続きを読める。Engine 停止中・履歴に書けない・別 Project・revision の違いは理由を出す。入口はプレビューのツールバー、運転表示、navButton の行き先`{ kind: "alarmList" }`。[仕様](../design/graphics/alarm-list.md)。`alarm-list.test.ts`・`e2e/alarm-list.spec.ts`で確認。

2026-11-17の段階3 3-E2で、ブザーを追加した。鳴らす判断は host（`alarm_buzzer.rs`）で、未確認の回があるあいだ繰り返し鳴らす定義と、発生のときに一度だけ鳴らす定義（`noneWithSound`）を区別する。「ブザー停止」（`alarm_buzzer_silence`、ログイン不要）は ACK ではなく、新しい回の発生か再発生で解ける。Engine の停止・未適用・切替では鳴らさない。再生は Windows の`PlaySoundW`でコードで生成したビープ（880Hz・0.3秒、0.2秒あけて繰り返す）で、ほかの OS はログだけ。snapshot の`buzzer`で状態を返し、一覧の窓に状態と「ブザー停止」、navButton に行き先`{ kind: "silenceBuzzer" }`を足した。工程図サンプルの運転表示のヘッダーに帯・アラーム一覧・ブザー停止を置いた。この PC で`PlaySoundW`の成功は確かめたが、実際の音・音量はオーナー確認待ち。音のファイルの変更と端末設定（読み直しの周期・期限・保持の上限・音）は、次の「警報の端末設定」で実装した。[設計](../design/runtime/alarm-stage3-design.md)§6。

## 警報の端末設定

2026-11-17に、警報の保持の上限・値の読み直し・ブザーの音を、Project でなく端末（host）の設定として保存・変更できるようにした（[設計](../design/runtime/alarm-terminal-settings.md)、T1a〜T3）。

- 値（T1a）: 端末設定`alarm-terminal.json`の`alarm`欄に、保持（日数 1〜3650、既定 365／件数 10,000〜10,000,000、既定 1,000,000）と読み直し（周期・1回の期限・連続失敗の期限・張り直しの連続失敗）を持つ。読込み時に範囲外の値は既定値へ戻して警告を返す（読み直しの4値は1つでも外れたら4つとも）。保存した読み直しの値は動いている Engine にすぐ反映する。`alarm_settings_get`（権限不要）・`alarm_settings_set`、変更は運用ではログイン済みの Admin だけ（`authorize_alarm_settings`）。
- 保持の削除（T1b、`alarm_db/retention.rs`）: 評価の処理列の中で、`event`表を通番の小さい順に消す。DB の最新のイベントと、各 condition の表示を持つ最新のイベントは残し、期限内のイベントに当たったら止める（履歴に穴を開けない）。1回 10,000 件まで、上限まで消した回は5秒後に続け、ふだんは1時間ごと。削除の transaction で session の所有を確かめ、書込みの失敗中は試さない。`alarm_settings_get`で件数といちばん古いイベントの時刻を返す。
- 音（T2、`alarm_terminal/alarm_sound.rs`）: WAV（PCM 8/16 bit・1〜2 ch・1 MB・5秒まで）を host のダイアログで選んで検査し、`%LOCALAPPDATA%\temp-scada\alarm-sound.wav`へ写す。読めない・hash が合わない・検査に通らないときは既定のビープで鳴らし、snapshot の`buzzerSound.fallback`で理由を返す。`alarm_sound_import`・`alarm_sound_reset`・`alarm_sound_test`（ブザーが鳴り続けている間は拒否）。音の変更は保存から player の差し替えまで直列にする。
- 画面（T3、`AlarmSettingsWindow.svelte`・`alarm-settings.ts`）: 「ファイル」メニューの「警報の端末設定…」とアラーム一覧の窓の「端末設定」から開く窓。範囲外の値は示して保存させない。権限で拒まれたら以後は読むだけにする。ブラウザ版は入口を押せない。一覧の窓から開いたときは、その言語（日本語・英語）で出す（#607）。音を鳴らせないときはヘッダーと一覧の窓で知らせる。窓を開き直す前の応答は、開き直した窓を変えない。

`cargo test -p scada-host`、src-tauri の試験、`alarm-settings.test.ts`、`e2e/alarm-terminal-settings.spec.ts`で確認。Tauri 実機（ダイアログ・音の再生・Admin での拒否）、実際の runtime での削除の間隔、1万件の削除の所要時間は未確認。

## 時計

2026-11-13のフロー図 段階2-Bで、現在の日時を出す文字の図形`clock`（書式は日付・時刻・日付と時刻、`seconds: true`で秒、`style`はfontSize・fontWeight・align）を追加した。端末のローカル時刻を`YYYY/MM/DD`・`HH:mm`（`HH:mm:ss`）で出し、購読者がいる間だけ動く共有タイマーで1秒ごとに更新する。primitiveなのでSymbol定義の中にも置け、文字を含むので反転できない。schema・Rust・TS・描画・Inspector・挿入メニュー・部品パネル・お気に入りを加え、schemaVersionは0.37.0のまま。[仕様](../design/graphics/clock.md)。`clock-format.test.ts`、`examples/clock-cases.json`（Rust・TS共通の契約）、`e2e/clock.spec.ts`（`page.clock`で時刻を固定）で確認。Tauri実機は未確認。

## 図面外の読取状態表示

[メイン図面・読取小窓の折り畳み状態一覧](../design/equipment/slot-status-summary.md)を追加した。表示参照・取得不能・SIMの件数、配置経路・機器・slot・文字／Quality／理由・由来を図面のクリップとαから独立させる。閉じた状態では行をDOMに作らず、展開時も20件ずつ表示する。可視配置と1段埋込を対象にし、hidden／α0 Textの使用参照は保持する。図形の動的配色と実Hostは今回追加していない。Project0.26.0・Rust／schemaは変更しない。

この区切りは型0エラー／0警告・TS855件・build・全体整形、状態一覧と同一mountの6件／既存小窓10件のブラウザ検証が成功。両テーマの実画面を撮影し、設計書へ掲載した。

## 共有図形の状態色追従（2026-10-20）

Project 0.27.0で、同じ定義のbool状態色Textを参照する矩形／楕円／Polylineを追加した。枠線と各図形のαを維持し、取得不能・SIMは図面外の読取状態一覧でも確認する。配色元の破壊的変更保護、参照を維持する複製、単体clipboard拒否を実装した。[仕様・検証・実画面](../design/equipment/state-color-following.md)を参照する。

この区切りのローカル検証は型エラー／警告0、TS878件（80ファイル）、Rust47件、Clippy、CLIサンプル検証、本番build、全体整形が成功。新機能と同一mount更新のブラウザ4件は専用サーバー・1並列で両テーマ成功した。初回のlocator重複と試験データの同一参照更新を修正し、同時dirty入力の原子的拒否も確認した。Astraの読取レビューで必須修正なし。実Hub接続の検証ではない。

## 機器の読取詳細（2026-10-20）

Project 0.27.0を維持し、表示プレビューの機器検索から読取専用の小窓を開く入口を追加した。図面未使用の採用slot・未割付も表示し、機器IDを固定して既存画面小窓と同じstack・合計4件上限を共用する。20件ページング、false／0・Quality・理由・SIM・来歴を既存読取sessionから表示する。[範囲と実画面](../design/equipment/equipment-read-details.md)。正式Faceplate・設備操作・実Hostは未実装。

この区切りは型エラー／警告0、TS896件（81ファイル）、本番buildが成功。関連ブラウザ15件を確認し、fixtureの採用状態・件数を修正した後の機器詳細3件も成功した。Astraの読取レビューに必須修正なし。追加観点の24slotページ切替・キーボードスクロールも確認済み。Rust／保存schemaは変更していない。

初回の全体CI `265f526` は390px幅の表示プレビューでtoolbar横はみ出しを検出した。他の区画は成功。狭い画面で表示モードのボタン群を折り返すよう修正し、既存workspace試験をボタンのviewport内表示確認でも補強した。ローカルで失敗を再現後、機器詳細3件とworkspace2件・buildの再検証が成功した。

（2026-12-05に外した。下の「機器の小窓の入口」を参照。）選択Symbolから読取詳細へ直接移る入口を追加した。ロック中も使用でき、未関連付けは理由付き無効化。draft適用後に配置の機器IDを再取得し、適用／破棄／キャンセル／関連付け解除を保護する。非同期起動の世代・画面・mode確認と、切替後のtoolbarへのフォーカス復帰を行う。Astraレビューで必須修正なし。

直接起動の`f64180d`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39384115268)が成功。続けて、非表示Textの再計測がResizeObserver通知中にSVGを更新する警告を修正した。再計測は次の描画フレームへ集約し、破棄時には予約を取り消す。実ブラウザの警告を再現後、同じ操作で0件になることを確認した。機器入口・Text書式のブラウザ13件、型エラー／警告0、TS896件、buildが成功。

## 機器種別のDesigner編集

既存0.27.0契約のまま、機器台帳を一覧／種別の切替式にし、任意bool／numberの読取slotを作成・変更・削除できる入口を追加した。採用数と未割付を含む保護、構造draft、一回の適用／Undoを実装。[仕様と実画面](../design/equipment/equipment-type-editing.md)。実catalogや正式設備テンプレートは後続。

この区切りは型エラー／警告0、TS906件（82ファイル）、本番buildが成功。関連ブラウザ12件の範囲を確認し、最終の種別編集5件も専用サーバー・1並列で成功。Astraレビューの末尾改行の指摘をフォーム検証へ反映し、禁止文字の回帰を追加した。構造変更は同期的にdirtyへ反映し、直後の移動でも入力を落とさない。ライト／ダークの実画面を撮影した。文字の再計測修正`e5158e9`も[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39384957602)が成功した。

機器台帳へ番号・名前・種別名の検索と20件ページ表示を追加した。全角英数字と英字の大小を吸収する。結果外の機器も編集中の入力を保持し、対象切替のみ既存draft確認を使う。55件のページ境界・検索・保存不変と既存台帳の関連ブラウザ6件、型エラー／警告0を確認した。

機器種別の編集`5b5f53f`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39387107106)が成功した。検索・ページ表示の本番buildも成功し、保存契約は0.27.0のまま。

## 機器の小窓の入口（2026-12-05）

オーナーの決定により、機器の小窓を開く入口を表示プレビュー上段の「機器一覧」ボタンに絞った。選ぶ一覧の見出しも「機器一覧」に合わせた。Inspectorの「関連機器の読取詳細を開く」と、キャンバス・レイヤーの右クリック（Shift＋F10）の同名項目は外し、AppのopenSelectedEquipmentは台帳設定の移動だけを担う（`openSelectedEquipmentSettings`）。小窓の中身・振る舞い、図面上の機器を押して開く入口、運転表示の「機器一覧」は変えない。外した入口が出ないことは`e2e/equipment-read-entry.spec.ts`・`e2e/equipment-context.spec.ts`で確認する。

## 読取詳細から機器の配置へ移動

機器小窓に全画面の使用先一覧と20件ずつのページ表示を追加し、既存の使用先選択へ接続した。編集へ戻る際に小窓を閉じ、別画面・非表示／ロック・グループの選択を扱う。表示／ロックと保存内容・Undoは変更しない。[範囲・実画面](../design/equipment/equipment-read-details.md)。台帳検索`adc1b08`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39387797784)も成功した。

この区切りは型エラー／警告0、TS906件（82ファイル）、本番buildが成功。関連ブラウザ7件で両テーマ・グループと保存不変を確認した。Astraの静的レビューに必須修正なし。ライト／ダークの実画面も更新した。Rust／schemaは変更していない。

## 既存機器を元に別の機器を登録

既存の種別・採用slotを引き継ぎ、外部名をすべて未割付として新しい番号で登録できる。図面配置・元機器・共有種別を変更せず、作成一回をUndo／Redoできる。元機器と登録中の入力保護も維持する。[仕様と実画面](../design/equipment/equipment-register-design.md)。読取詳細の図面使用先`f33d661`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39388959155)が成功した。

この区切りは型エラー／警告0、TS906件、関連ブラウザ8件と本番buildが成功。Astra指摘の遅延時の元ID喪失を修正し、適用して元機器へ戻る経路も確認した。Undoで内容は戻し、Project revisionは単調増加を維持する。両テーマの実画面と設計を更新した。Rust／schemaは変更していない。

## Symbolと機器の関連付け候補の確認

未適用のSymbol／機器候補に対して、実使用slotの保存設定を確認できる。hidden Textも含め、未使用宣言は別に集計する。不足・型違い・未採用・未割付と「外部名あり・catalog未確認」を表示し、候補を自動変更しない。[仕様と実画面](../design/equipment/symbol-equipment-check.md)。型エラー／警告0、TS909件（83ファイル）、関連ブラウザ8件・buildが成功。Astraレビューに必須修正なし。両テーマ・両候補の変更順・キャンセル／破棄／適用／Undo・ロック・24slotページ境界を確認した。Rust／保存schemaは変更していない。

別機器登録`8af2377`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39389952118)も成功した。industrial #682は再確認時もOPENで、実Host接続の上流契約待ちを維持する。

## 選択Symbolから機器台帳への直接移動

プロパティの明示ボタンから対象機器の台帳設定を開く。未適用入力を解決後に機器IDを再取得し、検索を維持して機器一覧へ切り替える。非表示の左パネルと閉じた機器ツリーを復帰し、ロック配置からも共有台帳へ進める。[範囲](../design/equipment/equipment-symbol-association.md)。移動自体は保存内容・履歴を変更しない。

型エラー／警告0、TS909件、関連ブラウザ9件・本番buildが成功。両テーマのpanel／種別表示復帰、機器割付と別台帳のdraft保護、関連付け解除と保存不変を確認した。Astraレビューに必須修正なし。Rust／保存schemaは変更していない。

## 機器設定・読取詳細の右クリック入口

キャンバスとレイヤーの単一Symbolから、台帳設定と読取詳細を開ける（読取詳細は2026-12-05に外し、台帳設定だけが残る）。プロパティ非表示・配置ロック中にも利用でき、レイヤーのShift＋F10も共用する。未関連付けは無効、複数選択・定義内部では単一機器の操作を表示しない。

型エラー／警告0、TS909件とbuildが成功。既存選択メニュー12件と機器メニュー4件を確認した。最初のcanvas試験は図形の上にある正規hit領域へ内部polylineのクリックが遮られたため、実際の配置hit領域をクリックする試験へ修正し、4件の再検証が成功した。アプリ側でforceクリックやhit領域の変更は行わない。保存契約は維持する。

候補確認`386e636`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39390905952)と、台帳への直接移動`3c01b22`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39391528579)も成功した。

## 配置画像の表示方式（0.28.0）

Imageのfitをcontain／cover／stretchへ拡張し、共通描画と独立したプロパティへ接続した。crop後の元画素範囲を枠へ写し、原本・crop・配置枠・回転・opacityはfit変更で変えない。未適用見本は実枠の比率を使う。別原本への差替えではcropを解除し、fitを維持する。背景やScreenViewの契約は変更していない。[仕様と実画面](../design/images/image-fit-design.md)。

型エラー／警告0、TS923件（84ファイル）、Rust48件、Clippy・Rust fmt・CLIサンプル16件とbuildが成功。既存crop9件とfit3件の関連ブラウザ12件、3方式の埋込／小窓／ミニマップ確認3件と、回転・αを加えた最終fit4件が成功した。回転画素の試験では回転用SVG子の座標変換を使い、配置の平行移動だけと混同しない。Astraレビューのstretchと矛盾する旧説明を修正した。ライト／ダークの実画面を掲載した。

機器の右クリック操作`1630106`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39392343865)も成功した。0.28.0全体のCIはPush後に確認する。

画像配置・差替えの既存ブラウザ14件も成功。変更文書のローカルリンク370件・全体整形を確認した。実画面はviewport内で撮影し、参考図の実画素の描画を待って保存する。

## 背景画像の数値トリミング（0.29.0）

背景に任意cropを追加し、配置と同じ元画素・1px・丸め境界を検証する。背景4方式を切出し後へ適用し、originalは元画素サイズの中央配置とする。独立した数値フォームと未適用見本、同hash保持・別hash解除、取込中の背景asset／crop変更と往復の失効を追加した。fit／opacityだけの変更は最新設定を維持して取込を続ける。[設計と実画面](../design/images/background-image-crop-design.md)。

型エラー／警告0、TS943件（85ファイル）、Rust49件、Clippy・buildが成功。背景の新旧ブラウザ17件が成功し、両テーマ4方式の実画素・opacity一回・原本保存／Undo・draft・遅延取込・埋込／ミニマップ／小窓を確認した。Astra指摘の2つのProxyコピー経路を修正し、通常Proxyの単体回帰と取込エラー不在も確認する。修正の再レビューに追加の必須指摘なし。ライト／ダークの実画面を掲載した。

配置画像の3方式`94c8ae5`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39394502122)も成功。0.29.0の実装`e53a304`の[全体CI39462449843](https://github.com/tyaro/temp-scada/actions/runs/39462449843)が成功した。

## 原本プレビュー上の切出し調整（0.29.0）

配置・背景のトリミングに「範囲をマウスで調整」を追加した。原本上の範囲指定・移動・四辺／四隅のサイズ変更と、矢印1原本画素／Shift＋矢印10画素の調整に対応する。ドラッグ候補は操作面に保持し、離したときに数値欄へ反映する。図面の更新・保存契約・Undoは既存の適用経路を使う。[操作・取消条件・実画面](../design/images/image-crop-pointer-design.md)。

直前の背景cropコミット`0b65310`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39397453493)はfrontend・Rust・全E2E4分割・checkが成功。

検証: 型エラー／警告0、TS954件（86ファイル）、本番build、全体整形が成功。既存の配置crop11件・背景crop7件と新しい操作8件を確認した。ドラッグ終了前保存、開始前の入力文字列を保つ取消、capture／blur／resize、余白・単クリック・原本外の逆方向・実ハンドル、背景とUndo、プレビュー切替を検証した。Astraの指摘した境界計算とフォーカスの座標ずれを修正済み。保存契約は不変でRustの変更はない。

## 埋込画面のclipboard（Project0.29.0・clipboard v4）

Viewの選択に参照画面・必要Symbol・画像原本を同梱し、同じProject世代では現行参照を再利用、別Projectでは新IDで取り込む。空の参照画面、背景だけの画像・crop、隠れた配置、folder／groupを保持する。原本付きの判定はsnapshot全体の資産で行い、現行画面再利用時には古い資産・定義を追加しない。機器関連付けを含むコピー、入れ子・自己参照、Symbol定義への貼付は拒否する。切取の書込完了・所有者照合と失敗時の原子性を維持する。[仕様と検証](../design/images/screen-view-clipboard-design.md)。

直前のマウスcropコミット`e6777dd`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39399367125)はfrontend・Rust・全E2E4分割・checkが成功。

検証: 型エラー／警告0、TS962件（87ファイル）、本番build、全体整形が成功。新規の埋込clipboard4件と既存埋込・通常clipboard・画像clipboardを合わせた関連ブラウザ28件を確認した。背景だけの画像原本・cropの別Project往復、共有元の集約・現行再利用、1回のUndo／Redo、自己参照の拒否、書込失敗と遅延応答、容量／原本不正時の全体拒否を含む。Astraの読取レビューで必須修正なし。Project保存契約・Rustは変更していない。

## 共通の複数選択操作

キャンバス・レイヤーのCtrl／Command＋クリックを追加・解除へ接続し、幾何グループ単位の選択と既存の未適用入力保護を維持する。Ctrl／Command＋空白範囲は追加選択、単なる空白クリックは選択保持とする。既存Shift操作・単一選択・パン・プレビューは維持し、選択だけでProjectとUndoを変更しない。ツールバーと操作ガイドの説明を揃えた。

型エラー／警告0、本番build、全体整形、複数選択・範囲選択の関連ブラウザ14件が成功。Ctrl／Command／Shift、グループ全体の追加・解除、保存JSONとUndoの不変、範囲の取消、未適用名のキャンセルと適用後再開を確認した。Project保存契約・Rustは変更していない。

## 2色放射グラデーション（0.30.0）

矩形／楕円の塗りに、図形を正規化した中心X／Yと半径・両端のRGB／αを追加した。半径50%は幅・高さの半分、非正方形では楕円状。独立した種類別draft・初回の両端色引継ぎ・未適用見本、％往復で未変更f64を保つ再適用を実装した。共有PrimitiveはobjectBoundingBox・中心と焦点・padを明示し、定義色／単色Symbol・埋込View・Popup・ミニマップで共用する。[仕様・実画面](../design/graphics/radial-gradient-design.md)。

直前の`502cc21`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39402603895)はfrontend・Rust・全E2E4分割・checkが成功。

## 検証記録

型エラー／警告0、TS987件（88ファイル、％入力のFormData4件も再確認）、Rust49件、Clippy・Rust fmt・本番build、CLIサンプル17件が成功。新規放射5件と既存線形・pattern12件の関連ブラウザ17件で、両テーマの実画素・回転・非正方形・resize、種類往復と両端継承、IME・不正入力の非適用、Symbol／miniのID分離とα、埋込View・Popupの共有描画を確認した。共通fixtureは中心・半径・α・不足／余剰属性・極端な寸法の描画範囲までTS／Rustで一致する。Astraの実装レビューでも必須修正なし。両テーマの原寸スクリーンショットを確認済み。

## レイヤーフォルダーの手動順

右クリック／Shift＋F10から同階層で一つ上・下へ移動する。兄弟のorderだけを交換し、図面の描画データ・親子関係・ロック／非表示を保持する。通常画面と共有定義で使え、端はno-op、検索中は理由付きで無効にする。未適用入力・世代の再照合とUndo1回を維持する。[操作・保存範囲](../design/editor/layer-folders-design.md)。

検証: 型エラー／警告0、TS990件（88ファイル）、本番buildが成功。フォルダー構造・親変更・並べ替えの関連ブラウザ25件と、並べ替え後のフォーカス復帰の再確認1件が成功した。図面画素・配置情報の不変、親・隠し／ロック・共有定義、疎なorderと安全整数上限、端のno-op、検索中の無効、未適用名のキャンセル・適用と独立Undoを含む。保存契約・Rustに変更はない。

直前の放射gradient`93058ce`の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39404742241)も成功した。

## 共有シンボルの機器情報表示

[Project0.31.0の範囲と実画面](../design/equipment/equipment-property-design.md)。共有Textの表示元へ機器コード・機器名・機器種別名を追加した。現在の保存台帳から配置ごとに解決し、未関連付けと定義の例示を区別する。信号Quality・SIMやruntime frameへ混ぜず、台帳の適用・Undoと表示を共用する。正式Faceplateと共通画面contextは後続。

機器情報表示の検証はTS1,006件（89ファイル）・Rust49件、型エラー／警告0、Clippy・Rust fmt・本番build・CLIサンプル18件が成功。新規6件と既存slot／bool文字色／状態色7件の関連ブラウザ13件が成功し、メイン・ミニマップ・埋込・小窓と台帳適用／Undoを確認した。Astra指摘のProxyを受けるcommand境界を補強し、同値no-opと履歴なしを回帰検証。両テーマのスクリーンショットは文字領域の実画素も検査した。

## 図形間の隙間の均等化

[隙間の水平／垂直均等化](../design/editor/gap-arrangement-design.md)を共通ツールバーと選択メニューへ追加した。3単位以上で両端を固定し、グループ・回転後外形・配管の矢印を考慮する。中心等間隔は維持する。負隙間は原子的に拒否し、繰返しはno-op、移動は一回のUndoとする。Projectは0.31.0のまま。

検証: TS1,014件（90ファイル）と型エラー／警告0、本番buildが成功。新規5件と既存中心等間隔6件のブラウザ11件、補償付き加算へ変更後の新規5件再確認が成功した。1,000配置の隙間0・中央修正・再適用no-op、共有定義・回転・矢印・グループ・ロック・不足空間の拒否とUndoを確認。Astraの指摘を反映し、最終レビューの必須修正なし。機器情報表示`4b02836`も[全CI](https://github.com/tyaro/temp-scada/actions/runs/39408293956)成功。

## 選択配置の配列複製

[配列複製](../design/editor/array-copy-design.md)を共通ツールバーと選択メニューへ追加した。元の組を含む行数・列数とピッチを指定し、配置数を事前表示する。独立したgroup／stateColor ID再対応、既存の参照共用、draft解決後の対象固定、入力取消と一回のUndoを共用する。連番・別機器の登録・円形配列は後続。保存契約は0.31.0のまま。

検証: TS1,021件（91ファイル）、型エラー／警告0、本番build・全体整形が成功。新規7件と既存グループ10件のブラウザ17件に加え、共有定義上限の文言を再確認した。画像asset／crop保持、機器metadata、組ごとのgroup／stateColor、埋込32件制限を超えた全体拒否・履歴保持を含む。Astraレビューの必須修正なし。両テーマの実画面を記録した。保存モデル・Rustの変更はない。隙間均等化のCIは末尾操作の期待を修正した`e92ca2c`で[全体成功](https://github.com/tyaro/temp-scada/actions/runs/39410834776)。

## 保存状態による作業領域の位置ずれ修正

保存状態とdirty件数の領域を固定し、入力の確定中にtoolbarの段数・高さが変わらないようにした。CI traceと修正前に失敗する回帰で特定し、未適用数値のblurに伴うレイヤークリック消失・resize開始失敗・範囲選択の取消を防ぐ。型・build・関連ブラウザ18件が成功。詳しい失敗と再現の条件は[履歴](../history/implementation-history.md)に記録する。

## プロパティ単体の浮動化

[初回設計・両テーマの実画面](../design/editor/inspector-floating-design.md)に従い、同じaside／form／inputを保つ右固定／浮動を追加した。操作中の入力保護・上位層優先・移動／resize取消、狭い画面への一時退避、明示保存slotと標準復元の分離を実装した。ProjectとUndoは変更しない。TS全1027件、関連ブラウザ46件、型チェック（エラー／警告なし）、本番ビルドが成功。この初回区切りでは左／下部の浮動や任意ドッキングは未実装だった。

直前の保存状態表示によるtoolbar高さ変化の修正`001e45a`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39413669727)の成功を確認した。

## 複数配置の不透明度

[設計と両テーマの実画面](../design/graphics/selection-opacity-design.md)に従い、混在した配置のopacityを0〜100%で明示適用する。共有定義色・paint・原本・埋込先は保持し、グループとロックを含む場合は全体拒否。Undo一回、同値no-op、対象世代と複数フォームの既存入力保護を使う。関連TS76件、ブラウザは新規5件と既存色・浮動17件を確認し、型・buildが成功した。Project0.31.0は維持する。

プロパティ浮動化`f5a8e64`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39416483652)の成功を確認した。

## 複数配置の幅・高さ

[具体設計・両テーマの実画面](../design/editor/selection-size-design.md)に従い、ローカル枠幅／高さを明示指定して各配置の中心・回転を維持する。未指定軸・参照・Imageのfit／crop等は保ち、線・グループ・ロックを含む場合は全体拒否。桁落ちによって中心を保てない極端な寸法も拒否する。関連TS45件とブラウザ16件、型・buildが成功。Project0.31.0は維持する。

不透明度一括編集`c88f790`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39417842094)の成功を確認した。

## Textの一括文字書式

[設計と両テーマの実画面](../design/graphics/selection-text-style-design.md)に従い、Textだけの複数選択で文字サイズ・太さ・揃えを明示適用する。未指定項目と本文・タグ／slot／機器情報・bool文字色・枠寸法は保持する。異種混在・group・lockは全体拒否。関連TS15件・ブラウザ19件と最終の機器情報を含む定義選択1件、型・buildが成功。Project0.31.0を維持する。

幅／高さの統一`49fac29`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39419117189)の成功を確認した。

## 浮動パネルの画面サイズ変更時の取消

resize通知とpointerupの順序による位置の誤確定を修正し、実window寸法の照合を追加した。[再現試験と検証記録](../design/editor/inspector-floating-design.md#画面サイズ変更と確定の競合修正)を参照する。Project・UI保存slotの形式は維持する。静的複数行Textの計算基盤`1b04755`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39421224788)成功を確認した。計算基盤時点では保存・画面は1行だった。

## 静的Textの明示改行

[設計と両テーマの実画面](../design/graphics/multiline-text-design.md)に従い、Project0.32.0へ接続した。Enterで改行、Ctrl／Command＋Enterまたは適用で確定し、改行区切りをLFへ正規化する。空行を保ち、収容可能な先頭行と末尾の省略記号を表示する。タグ・slot・機器情報は従来の1行表示を保ち、保存した静的本文を消去しない。TS1062件、Rust50件・Clippy、型・buildとサンプル19個、既存Text9件・新規ブラウザ11件を確認した。自動折返し・任意行間・フォント選択・縁取りは後続。

浮動パネル取消の修正`ebd23cb`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39423363080)成功を確認した。

静的Textの明示改行`e0bddca`は[全体CI](https://github.com/tyaro/temp-scada/actions/runs/39427769080)が成功した。

## 左作業パネル全体の浮動化

[設計と両テーマの実画面](../design/editor/sidebar-floating-design.md)に従い、3タブを含む同じasideを左固定／浮動へ切り替える。プロパティと操作所有者・前面順位を共有し、入力を保持して個別配置を明示保存する。プレビューと狭い画面では一時的に固定へ戻し、編集時の希望を保持する。全体配置保存・任意ドッキング・下部浮動は後続。TS1064件、型・build、関連ブラウザ20件が成功。共通化の前段`9e7e5b0`は全体CI39428835461が成功した。

小さい画面の常設メニューの[可用高・内部スクロール](../design/editor/designer-menu-viewport.md)は、Banto v6.9.0のMenuを利用する。上流#427／#430の修正を受け、局所adapterとフォーカス再試行を撤去した。保存契約やメニュー項目の機能は変えない。

## 単体開発の提供段階

I1比率固定・I2兄弟内挿入・I3静的Text折返し・I4単色paintα一括編集・I6参照名置換を提供済み。仕様・実画面・採用範囲は[文書索引](../README.md)から参照する。I5の候補評価完了は、大図面の性能改善完了を意味しない。

<details>
<summary>従来の検証節から履歴へ</summary>

| 当時の節                                                                                                              | 履歴                                                              |
| --------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| <a id="上流変更中のi1cropの比率固定"></a>上流変更中のI1：cropの比率固定                                               | [当時の記録](../history/implementation-history.md#status-note-01) |
| <a id="上流変更中のi2レイヤーの兄弟内挿入"></a>上流変更中のI2：レイヤーの兄弟内挿入                                   | [当時の記録](../history/implementation-history.md#status-note-02) |
| <a id="上流変更中のi3静的textの折返し"></a>上流変更中のI3：静的Textの折返し                                           | [当時の記録](../history/implementation-history.md#status-note-03) |
| <a id="上流変更中のi4単色塗り枠線α一括編集"></a>上流変更中のI4：単色塗り・枠線α一括編集                               | [当時の記録](../history/implementation-history.md#status-note-04) |
| <a id="i5初回混在図面の品質計測と読込の限定改善"></a>I5初回：混在図面の品質計測と読込の限定改善                       | [当時の記録](../history/implementation-history.md#status-note-05) |
| <a id="i5b進捗履歴復元の重複検証2026-10-21"></a>I5b進捗：履歴復元の重複検証（2026-10-21）                             | [当時の記録](../history/implementation-history.md#status-note-06) |
| <a id="i5c進捗project-snapshotの監視境界2026-10-21"></a>I5c進捗：Project snapshotの監視境界（2026-10-21）             | [当時の記録](../history/implementation-history.md#status-note-07) |
| <a id="i5d進捗単一行text計測の切分けと候補評価2026-10-21"></a>I5d進捗：単一行Text計測の切分けと候補評価（2026-10-21） | [当時の記録](../history/implementation-history.md#status-note-08) |

</details>

## Historianの証拠からのcoverage投影（H2b4、2026-11-01）

H2b3は[PR #19](https://github.com/tyaro/temp-scada/pull/19)でマージ済み（`b804257ac4f655aeab25bb50a1f0233245ca3af8`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41272492900)全7job成功。Astra主設計の[H2b4](../design/runtime/historian-coverage-projection.md)に従い、raw／minmaxと同一snapshotからsamplingMissed／storageLossを投影する。別のclosed sessionの記録可能期間、active／interruptedの開始以降を除き、untimed sessionがあれば全域unknownCoverageとする。残存欠測内にGood／無値recordがあればCorruptData。根拠のない期間はunknownCoverageを維持し、complete binや停止・expiredは生成しない。

最大256 session／1024候補gap、最終coverage256区間を制限し、超過をEvidenceLimit／CoverageLimitとして拒否する。証拠本文はparse前64 KiB、要求合計入力8 MiBを制限し、既存VM・期限・decode行・出力bytes・取消・cleanupを共有する。参照欠落をLEFT JOINで検出し、session／planと永久descriptorを型付きで照合する。

Rust workspace155件（新規単体14件・共有fixtureの統合1関数）、Clippy `-D warnings`／rustfmt、TS114ファイル・1,395件、型検査0エラー・0警告、build、関連Chromium4件が成功。実SQLiteの6成功ケースをRust／TS／ブラウザで共有し、snapshot競合、端点、上限、破損・取消後cleanupを検証した。Astraレビューで見つかった参照欠落を回帰テストで再現・修正済み。全体CIはPRで確認する。DB format 2・H1 JSON v1・依存・SDK・Project・Bantoは変更していない。H2cの保持・容量・復旧、recorder・Historyサービス・通常App接続は後続で、H2全体は継続中。

## Historianの原子trimとexpired（H2c1、2026-11-01）

H2b4は[PR #20](https://github.com/tyaro/temp-scada/pull/20)でマージ済み（`b7ee2a078357ca00000188f8845417d4e90c4754`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41277217468)全7job成功。Astra主設計の[H2c1](../design/runtime/historian-retention.md)に従い、active sessionがない保守時点で、明示UTC cutoff未満の全tick memberを同transactionから除去する。最大1024 tickを超えれば無変更で拒否し、CAS付きcutoff fence・実削除timestampのledger・安定receiptを原子的に保存する。削除済みtick再送は元receiptを返し、期限前の未保存tickはRetentionCutoffで拒否してsequence／frontierを進めない。

raw／minmaxは同じsnapshotの実削除時刻`[t,t+1)`だけをexpiredとして投影する。別domain／untimedがあっても、全storeの原子削除の証拠は有効。空白期間をexpiredへ補間せず、最終coverage256件と既存予算・取消・cleanupを維持する。format 3へ明示更新し、旧format 1／2は非変更で拒否する。H1 JSON v1・依存・SDK・Project・Bantoは維持。

Rust workspace174件（新規writer13単体・expired5単体・共有fixture統合1関数）、Clippy `-D warnings`／rustfmt、TS114ファイル・1,401件、型検査0エラー・0警告、build、関連Chromium5件が成功。6共有fixtureに加え、snapshot中のtrim、上限、同timestamp／無値、safe整数端点、COMMIT前後5境界のprocess終了、破損・予算・取消・panic cleanupを検証。Astraの実装整合レビューを完了した。全体CIはPRで確認する。

これはHistory query用observationsの期限除去で、再送比較用の`commits.payload_json`には値が残る。物理消去や容量問題の解決ではない。自動日次掃除・時刻跳躍検査・active recorderとの協調・大量削除の進行・receipt GC・WAL／checkpoint／disk-full運用は後続。通常App・上流・S7・実環境には接続していない。

## Historianの容量診断と明示checkpoint（H2c2、2026-11-01）

H2c1は[PR #21](https://github.com/tyaro/temp-scada/pull/21)でマージ済み（`5fe91b593d44e725b4749063c105041844a8eb37`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41282390503)全7job成功。Astra主設計の[H2c2](../design/runtime/historian-maintenance.md)に従い、Rust libraryにDB/WAL診断と明示PASSIVE checkpointを追加した。page数・再利用可能page・論理bytes・実file長・idleを含むreader lease数を区別して返す。SQL page値はread snapshotから取得し、filesystem値は別sampleとして扱う。

checkpointは一度だけ実行し、Complete／Incomplete／Busy／NoWalを返す。busy=0でもreader pinにより未完了となる。WAL物理長64 MiB超はMaintenanceLimitでSQL前に拒否し、診断は可能。協調取消を使うが内部I/Oの硬い期限は保証せず、成功後のlate cancellationだけで成功reportを落とさない。共通cleanup guardをmaintenanceへ集約し、取消解除→rollbackとpanic中の直接NeedsReopenをretentionでも維持する。

Rust workspace190件（新規保守15単体・snapshot競合1単体、child worker含む）、Clippy `-D warnings`／rustfmt、関連Chromium5件が成功。固定DBの事前検査、64 MiB境界、reader pinと再checkpoint、trim後のfree page、SQL/FS別sample、取消・予算・SQL failure・panic cleanup、checkpoint前後のprocess終了と再open後のreceipt／履歴を確認した。Astraレビューで見つかったmain file事前検査不足を回帰で再現・修正済み。全体CIはPRで確認する。

DB format 3・H1 JSON v1・依存・SDK・Project・Banto・TS・通常Appは変更していない。診断値はvolume空き容量や物理消去を意味せず、PASSIVEはファイル縮小を保証しない。自動保持・時刻異常・recorder協調・receipt GC・disk-full運用は後続。上流・S7・実環境には接続していない。

## H2c2のCI再オープン競合修正（2026-11-01）

同じhead `4ac4740` の[push CI](https://github.com/tyaro/temp-scada/actions/runs/41283679980)では、Rustの保守SQL障害テストがstore drop後のテスト用再openでBusyとなった。一方、[PR CI](https://github.com/tyaro/temp-scada/actions/runs/41283706313)は全job成功。64並列の反復4回目に既存の時刻付きsession試験でも同じhelperのBusyを再現したため、H2c2のcheckpoint処理だけの問題ではない。

Unixの複製lock handleを短時間保持する回帰でも即時再openの失敗を再現した。このFD寿命は並列fork→exec中のflock継承と整合するが、CIでfork起因を直接観測したとは断定しない。所有者不在を前提とする再open fixture（成功・形式／identity拒否の検証）だけをBusy限定・最大1秒の有限retryに変更した。製品のopen／排他・reader ownershipの即時拒否試験は維持する。Astraの差分レビューで必須修正はない。修正後は64並列の全Historian単体試験を10回連続で成功し、Rust workspace191件・Clippy・rustfmt・全体Prettierも成功した。修正後CIはPRで確認する。

## HistorianのSQLite容量不足と復旧（H2c3、2026-11-01）

H2c2は[PR #22](https://github.com/tyaro/temp-scada/pull/22)でマージ済み（`1295c7c0bcdb2e4d97d43cd449cbb91ac1165411`）、CI競合修正後の[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41284638650)全7job成功。Astra主設計の[H2c3](../design/runtime/historian-write-failure-recovery.md)に従い、隔離DBのmax_page_countで実SQLite FULLを発生させ、保存・保持の原子性と復旧境界を検証した。

retention／maintenanceで、SQLiteエラー時に取消が立っていればFULLまでControlへ変換する不具合を再現・修正した。共通sqlite_failureはprimary OperationInterruptedだけを取消・期限・仕事量のControlへ変換し、実FULL等は元のSQL原因とNeedsReopenを維持する。新しい公開API・DB format・H1・依存は追加していない。

Rust workspace199件（新規通常書込み／証拠／trim6単体・FULLと取消併発2単体）、Clippy `-D warnings`／rustfmt、関連Chromium5件が成功。通常appendの自然増大によるFULLと、TEMP triggerによる各transaction段階の実FULLを区別し、全member・epoch・frontier・counter・ledger・fenceのrollback、既存readerのraw／minmax不変、再open後のreceiptと新session再開を確認した。trimは同requestで再試行・再送できる。retentionの取消併発はaux SQLiteの実FULLをprivate hookから注入し、本writer trimの実FULL原子性は別に検証した。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

これはSQLite論理page制限の試験で、実filesystemのENOSPC・WAL／checkpointの容量障害・I/O／媒体・電源断を保証するものではない。自動保持・信頼時刻・recorder協調・大量削除・receipt GCも後続。上流・S7・実Hub／PLC／DB・通常Appには接続していない。

## Historianの永続保持jobと段階削除（H2c4、2026-11-01）

H2c3は[PR #23](https://github.com/tyaro/temp-scada/pull/23)でマージ済み（`9fb2baa14c703f95fe36170348c386097b049ebe`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41285704832)全7job成功。Astra主設計の[H2c4](../design/runtime/historian-retention-jobs.md)に従い、明示cutoffの永続job・連番step・状態照会を追加した。各stepは最大1024 tickと既存有限予算で全memberを原子削除する。同時刻1025 tickも1024＋1へ分割でき、再open後も同job／stepのreceiptで続行できる。

job開始は記録停止中に限り、未完了の間は新begin／新tick／単発trimを拒否する。既存receipt再送・query・診断は許可する。削除数をseries／timestampごとにstagingし、残存rawがなくなった時刻だけexpiredへ公開する。完了時に残存対象とpendingがないことを確認し、fence・job状態・step receiptを同transactionで保存する。queryは旧単発trimとjobの証拠をSQLで検証し、連続msを最大256 islandへ集約して読む。従来の1024入力点上限はこのSQL集約へ置き換え、最終coverage256区間は維持する。

format 4へ明示更新し、旧format 1／2／3は非変更拒否。H1 JSON v1・依存・SDK・Project・Bantoは維持。Rust workspace219件（job18単体・query snapshot1単体・共通fixture統合1関数を追加）、Clippy `-D warnings`／rustfmt、TS114ファイル・1,407件、型検査0エラー・0警告、build、関連Chromium6件が成功。実SQLiteの6ケースをRust／TS／ブラウザで共有し、同時刻／連続1025、部分公開、cutoff端点、FULL、予算・取消・panic、COMMIT前後5境界のprocess終了と再送、旧snapshot維持を確認した。

Astraレビューで見つかった最新step参照と過去receiptの上限検査不足を修正し、検索範囲外の最新stepも検証する回帰を追加した。最終レビューに必須修正はない。全体CIはPRで確認する。job取消による途中解放は提供せず、完了まで再開する契約である。自動保持・信頼時刻・recorder調停・receipt GC・物理容量運用は後続。通常App・上流・S7・実環境へ接続していない。

## Historianの同snapshot復旧状態とjob発見（H2c5、2026-11-01）

H2c4は[PR #24](https://github.com/tyaro/temp-scada/pull/24)でマージ済み（`4bd75d08d22880d8e30eace537df7fd84bcb3677`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41289139590)全7job成功。Astra主設計の[H2c5](../design/runtime/historian-recovery-state.md)に従い、Rust libraryへ`recovery_state`を追加した。job IDを保持していない再起動hostでも、同一read snapshotから現在fenceとInitial／SingleTrim／CompletedJobの出典、active記録session ID、未完了jobと直近stepの元request／receiptを取得できる。

全履歴を列挙せず、出典・active候補を小さいLIMITで取得する。jobの型付き検証と実際の最新stepを照合し、active sessionのmetadata／sequence／最新receipt header、出典重複・欠落、jobとの併存をCorruptDataとして拒否する。照会はcounter・fence・jobを変更せず、再送・新stepは既存APIで明示実行する。古い照会結果にも既存のreceipt／Conflict／Sequence規律が働く。

Rust workspace234件（新規15単体、child worker含む）、Clippy `-D warnings`／rustfmt、関連Chromium6件が成功。begin／partial／complete後のprocess終了からIDなし発見、同時刻pending、元request再送、最新出典、stale next_step、同snapshot、全write拒否下の読取、破損参照、予算・取消・SQL failure・panic cleanupを確認した。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 4・H1 JSON v1・依存・SDK・Project・Banto・TS・通常Appは変更していない。snapshot位置は内部観測値で、書込みの予約やcapacity／recorder健全性の保証ではない。自動driver・自動保持・信頼時計・recorder調停・receipt GC・実媒体の容量運用は後続。上流・S7・実環境には接続していない。

## Historianの明示保持候補の時刻安全判定（H2c6、2026-11-01）

H2c5は[PR #25](https://github.com/tyaro/temp-scada/pull/25)でマージ済み（`34bf723b2f24697b3b51da438397abe3fbaf2145`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41290868079)成功。Astra主設計の[H2c6](../design/runtime/historian-retention-clock-guard.md)に従い、純粋関数`assess_retention`を追加した。callerの明示policy・信頼状態付きwall／monotonic sample・復旧状態・候補cutoffから、次のguard stateとactionを返す。

初回sampleはwarmupだけで、二つ目の安定sampleから評価する。時計の逆行・前進差・間隔超過、信頼喪失、policy／epoch変更、sample形式不正ではSuspendedを保持する。後続の正常sampleで自動解除せず、明示rearm後も再warmupする。正常時計でもfuture cutoff・前進上限・初回ceilingを検査し、既存job発見・NoAdvance・記録停止待ちを区別する。guard自体はDB・session・jobを変更しない。

Rust workspace256件（新規22単体、隔離DB統合4件を含む）、Clippy `-D warnings`／rustfmt、関連Chromium6件が成功。全停止理由、境界・広い算術・u64 wrap、full policy比較、不正DTO、無変更性、明示job実行と既存CAS／Busyによるstale拒否を確認した。Astra実装レビューによる累積件数検査を補強し、最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 4・H1・依存・SDK・Project・Banto・TS／通常Appは維持する。proposalは実行権限・leaseではなく、実行直前の再評価が必要。信頼時計adapter、timezone／保持日数、製品policy管理、自動hostとrecorder協調、receipt GC・実媒体保守は後続。上流・S7・実環境へ接続していない。

## Historianの一回分の保持coordinator（H2c7、2026-11-01）

H2c6は[PR #26](https://github.com/tyaro/temp-scada/pull/26)でマージ済み（`7a8b5ee8cb8bfa7948289707b85bea9dc0da2530`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41292835540)成功。Astra主設計の[H2c7](../design/runtime/historian-retention-coordinator.md)に従い、`coordinate_retention_once`で復旧照会・時計判定と明示操作を接続した。

Observeは照会・判定だけで、Beginは今回のproposalとcanonical requestが一致した場合だけjobを開始する。ContinueExistingは同じactive jobへの正確なstep requestを一回渡し、次番号を自動選択しない。DB操作が失敗しても判定済みのnext_state／assessment／復旧snapshotを返す。InvalidInputは自動経路を止めるrearm_requiredを伴う。完了済みjobの正確なreceipt再取得は従来APIへ明示的に戻す。

Rust workspace272件（新規16単体）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。read-only Observe、warmup／duplicate、最大一操作、記録停止待ち、ID／cutoff／fence照合、部分再送と完了発見、取消・競合・実FULL／poison時の状態保持を確認した。Astra実装レビューに必須修正はない。全体CIはPRで確認する。

DB format 4・H1・依存・SDK・Project・Banto・TS／通常Appは維持する。deadline／tokenは共通、予算カウンタは既存各API独立で最大二回分。製品policy・信頼時計・timezone／保持日数、scheduler、recorder停止／再開、receipt GC・実媒体保守は後続。通常App・上流・S7・実環境へ接続していない。

## Historianの明示duration policyとUTC cutoff（H2c8、2026-11-01）

H2c7は[PR #27](https://github.com/tyaro/temp-scada/pull/27)でマージ済み（`4fe56db877c3f43197d24df50c313a8225a907bc`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41294166759)成功。Astra主設計の[H2c8](../design/runtime/historian-retention-duration.md)に従い、明示elapsed durationからUTC cutoffを導出し、guard／coordinatorへ接続した。

RetentionClockPolicyに必須cutoff_ruleを追加し、durationとmodeも全snapshot比較へ含める。同revisionの短縮・延長・mode変更もPolicyChangedへ停止する。candidateはOptionとし、ExplicitCandidateはSome、ElapsedはNoneだけを受ける。安定sampleから内部計算し、範囲外ならCutoffComputationFailedを保持する。Malformed／Untrusted等の時計理由と、既存jobの固定cutoffを維持する。

Rust workspace284件（新規12単体、うち隔離DB統合5件）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。整数境界・不正入力、mode迂回、policy変更、計算停止／rearm、記録停止→明示close→一致Begin→step、cutoff前／同値／後のrawとexpired、既存上限・job継続を確認した。Astra実装レビューに必須修正はない。全体CIはPRで確認する。

DB format 4・H1・依存・SDK・Project・Banto・TS／通常Appは維持する。Rust libraryのpolicy／candidate入力は明示変更した。elapsedの24hは暦日保持の置換ではない。ローカル暦日／timezone、製品policy適用と短縮プレビュー、信頼時計、scheduler／recorder、receipt GC・実媒体保守は後続。上流・S7・実環境には接続していない。

## Historianの保持変更の実データ影響プレビュー（H2c9、2026-11-01）

H2c8は[PR #28](https://github.com/tyaro/temp-scada/pull/28)でマージ済み（`89c46c75486f3601cc0fd5603d239d17f2cd3feb`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41295809874)成功。Astra主設計の[H2c9](../design/runtime/historian-retention-preview.md)に従い、明示elapsed policyの対象件数と変更差分を同snapshotで返す`preview_retention_change`を追加した。

同じ参考UTC時刻で提案・任意比較policyのcutoffを計算し、現存tick／observation／series数と時刻両端、追加対象／対象外化の半開区間をSQL集約する。無値member・同timestamp別tickを含み、既に削除済みのrawやpendingを再計上しない。active session／jobは同snapshotの復旧情報として返す。比較policyはcallerの指定値であり、永続appliedとは扱わない。

Rust workspace298件（新規14単体）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。read-only性、全member構造・参照破損、snapshot競合、境界・差分・active／途中job、1025tick／有限SQL予算、取消・panic・SQLfailure／cleanupを確認した。AstraレビューのNUL検査を補強し、最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 4・H1・依存・SDK・Project・Banto・TS／通常Appは維持する。previewは削除・適用・対象予約を行わず、全JSON内容や実行成功を保証しない。policy永続適用と期待revision、ローカル暦日／timezone、信頼時計、scheduler／recorder、receipt GC・実媒体保守は後続。上流・S7・実環境には接続していない。

## Historianの保持policy原子適用と実applied比較（H2c10、2026-11-01）

H2c9は[PR #29](https://github.com/tyaro/temp-scada/pull/29)でマージ済み（`d5e55fd6219b57fc11a6c64f47e35eaccd2b31d2`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41297414808)成功。Astra主設計の[H2c10](../design/runtime/historian-retention-policy-application.md)に従い、実appliedを比較基準にするpreviewと、revision／preview snapshotの両CASによる原子適用を追加した。

format 5にimmutable policy定義・適用operation／安定receipt・current pointerを保存し、復旧照会で同snapshotに復元する。同ID異内容はConflict、同内容再送は保存receiptを返し、後日のraw削除や新policy適用で過去結果を書き換えない。新規適用はactive job中に拒否し、記録中はmetadataだけを適用する。適用では削除・job開始・fence変更・guard rearmを行わない。

coordinatorの新Beginは実appliedの全文一致を要求し、job開始transaction内でも適用世代を再確認する。job列と内部canonical payloadにpolicy_applied_revisionを保存し、復旧時に照合する。Observe／既存jobの正確な継続・再送、直接保守用job／trimは維持する。

Rust workspace314件（新規16単体、child worker含む）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。CAS、immutable定義、記録中／job中、raw削除後receipt再送、coordinator途中apply競合、容量不足・取消・panic・SQL／rollback poison、COMMIT前後5境界のprocess終了、pointer／receipt／binding破損と旧format4非変更拒否を検証した。Astra指摘の保存receipt内active jobを拒否し、最終レビューに必須修正はない。全体CIはPRで確認する。

旧format 1〜4は自動移行しない。H1・依存・SDK・Project・Banto・TS／通常Appは維持する。製品desired配布／管理認証、ローカル暦日／timezone、信頼時計adapter、scheduler／recorder、receipt GC・実媒体保守は後続。上流・S7・実環境には接続していない。

## Historianの位相固定周期recorder（H3a、2026-11-01）

H2c10は[PR #30](https://github.com/tyaro/temp-scada/pull/30)でマージ済み（`5c9fa8445c7d81877ad67247457beca53bfcc097`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41300113647)成功。ユーザーのS7で「1秒周期でも誤差が積み重なり1時間3600点に届かない」経験を受け、Astra主設計の[H3a](../design/runtime/historian-periodic-recorder.md)を実装した。

単調時計anchor＋n×periodの絶対deadlineで固定groupを記録し、処理完了時刻を次の基準にしない。capture直後の実UTCでslotを決め、飛ばしたslotはsamplingMissedと診断へ残す。slot・実観測・source時刻・連続保存sequenceを分け、過去slotを最新値で水増ししない。mock source／制御時計とstd時計adapterから実SQLiteへ接続する。

仮想1時間試験ではwake jitterとcapture／処理相当時間を加えても3600予定・3600観測・3600commit・missed0となった。Rust workspace330件（新規16単体）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。境界・overrun／horizon、raw／minmaxとgap、無値／source、時計・source異常、overflow、取消、gap成功後FULLとcleanup失敗、std時計待機を確認し、Astra最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 5・H1・依存・SDK・Project・Banto・TS／通常Appは維持する。専用SDK購読、計画配布・複数group・queue、永続slot台帳とgap／tick一括commit、保持との停止再開、製品History／Trendは後続。同期adapter／SQLite I/Oに硬い時間上限はなく、任意UTC正時や実S7の異なる実測3600件を保証しない。上流・S7・実環境には接続していない。

## Historianの専用SDK入力（H3b、2026-11-01）

H3aは[PR #31](https://github.com/tyaro/temp-scada/pull/31)でマージ済み（`41d5a2872294cd168d35a2eb77e8af40bd885b42`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41302448259)成功。Astra主設計の[H3b](../design/runtime/historian-sdk-source.md)を実装し、UIとは別の固定SDK所有者をSnapshotSourceへ接続した。

一回のcaptureでSDK状態を一度だけ参照し、同一generationのcatalog／resolution／valuesから固定group全体を投影する。一時切断は無値、catalog／run／source／identityの変更は再確認まで停止する。値側sourceを使い、SDKが公開しないsource変更を検出できたとは扱わない。記録処理をSDK executorから分離し、mock Hub→固定SDK→recorder→実SQLite→raw／minmaxを検証した。

Rust workspace347件（新規8単体・9統合）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。Good0／false、部分／全未解決、Bad／Stale、切断／再接続、SIM／未知source、固定identity、epoch保存、UI寿命の双方向独立、Unauthorized・shutdown取消・再呼出し・Dropを確認した。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 5・H1・外部依存・固定SDK・Project・Banto・TS／通常Appを維持し、runtime→historianのworkspace依存を追加した。無関係catalog変更でも初期は停止する。計画配布・複数group／queue・保持との停止再開、製品History／Trend・正式host、実媒体運用受入は後続。上流・S7・実環境には接続していない。

## Historianの単一group実行Host（H3c、2026-11-01）

H3bは[PR #32](https://github.com/tyaro/temp-scada/pull/32)でマージ済み（`7a7e45cb74de93f078a669f52189ad1ed0635969`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41304864071)成功。Astra主設計の[H3c](../design/runtime/historian-recording-host.md)を実装し、呼出し側にあった記録反復と所有管理を再利用可能なRecordingHostへ移した。

一つのblocking workerに専用source／recorder／writerを渡し、SDK executorを同期wait・SQLite処理で塞がない。開始受理とDB開始成功、停止要求と終了確認を分ける。joinの取消後も所有を保持し、終了済みでも未joinなら次開始とwriter返却をBusyで拒否する。join後の明示新sessionで差し替え、take_storeで保持処理等へwriterを渡せる。自動再開や削除は行わない。

Rust workspace360件（新規6単体・7統合）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。有限記録→raw照会、SDK稼働、取消・旧通知・最新receipt、static／開始時失敗、Unauthorized／SDK終了失敗、Drop中lockとpanic後Faultedを確認し、Astra最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 5・H1・外部依存・SDK・Project・Banto・通常Appを維持する。単一groupのlibrary Hostであり、製品計画の配布、複数group／queue、保持協調・時計domain再開、History／Trend・正式サービス、実媒体I/O・GC／timezoneは後続。上流・S7・実Hub・実環境へ接続していない。

## Historianの記録pause・保持turn・明示再開（H3d、2026-11-01）

H3cは[PR #33](https://github.com/tyaro/temp-scada/pull/33)でマージ済み（`12ba61ae67ae36f904504329a8266c00dcce8161`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41307592962)成功。Astra主設計の[H3d](../design/runtime/historian-recording-retention.md)を実装し、Hostがwriterを手放さずに記録停止／joinから保持操作へ移れるようにした。

正常ClosedとSDK終了成功のjoin済み記録だけをclean pauseとする。保持workerは最大一回の既存coordinatorを実行し、Hostがguardのnext_stateと失敗停止状態を引き継ぐ。job未完了／不明、未join、異常終了中の再開を拒否する。明示rearmはjob状態を消さず、必要な再照会後に新session・直前と異なるclock epochで再開する。自動rearm・削除ループ・再開は追加しない。

Rust workspace372件（新規7単体・5統合）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。実appliedとの照合、分割削除とexact step再送、clock停止中の既存job完了、rearm／Observe後再開、raw／expiredとpause区間、取消・writer所有・異常時拒否を確認した。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 5・H1・外部依存・SDK・Project・Banto・通常Appを維持する。単一groupの明示library操作であり、製品計画配布・複数group／queue、History／Trend、保持scheduler・信頼時計adapter・実媒体運用等は後続。上流・S7・実環境には接続していない。

## Historianの非同期History読取Host（H4a、2026-11-02）

H3dは[PR #34](https://github.com/tyaro/temp-scada/pull/34)でマージ済み（`38551495fd67680a639f3e5b848d4921530ab6ea`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41309473589)成功。Astra主設計の[H4a](../design/runtime/historian-history-host.md)を実装し、既存SQLite HistoryReaderのraw／minmaxを一要求ずつ非同期に実行できるようにした。

共有8KiB／H1検証を受理前に使い、opaque tokenで古いjoin／cancelを拒否する。未join中はBusyとし、取消・timeout後もreaderと結果の所有を維持する。通常queryエラー後は再利用でき、ReaderUnusable／panicは再利用を拒否する。結果Arc一件とreader leaseを分け、画面要求で記録開始／停止を連動させない。

Rust workspace384件（新規7単体・5統合）・Clippy `-D warnings`／rustfmt・関連Chromium6件が成功。記録中の検索、保持後の同readerでのexpired、raw／minmax・無値・unknownSeries、上限・取消・lease・token／旧結果の保護を確認し、Astra最終レビューに必須修正はない。全体CIはPRで確認する。

DB format 5・H1・外部依存バージョン・SDK・Project・Banto・通常Appは維持する。既存serde_jsonだけをruntime通常依存へ移した。プロセス内library入口であり、製品History transport／認証、画面側配送・共通Trend、計画配布・複数group等は後続。上流・S7・実環境へ接続していない。

## History配送と共通Trend表示（H4b1、2026-11-02）

H4aは[PR #35](https://github.com/tyaro/temp-scada/pull/35)でマージ済み（`3d9db5e931dc73aeff3cec025c465de5114a8992`）、[全体CI](https://github.com/tyaro/temp-scada/actions/runs/41327155603)成功。Astra主設計の[H4b1](../design/runtime/historian-history-presentation.md)を実装し、画面側の要求制御と再利用するTrendViewを追加した。

controllerは一実行＋最新一待機に限定し、旧応答、source変更、取消／dispose、query全文不一致を拒否する。入力は有限plain JSONへ所有を移してH1検証し、結果を凍結する。raw点、minmax範囲、bool離散、無値、coverageを別に保ち、旧値や補間線・bin中点を作らない。

TypeScript全体1,443件（新規36件）・型検査0error／0warning・build・関連Chromium12件（新規6件）が成功。両テーマ、点／無値／未知系列、包絡・混在・expired、旧応答と取消待ち、極端値をfixtureで確認した。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

通常App／Project／main、H1 schema、Rust、DB format 5、依存バージョンは維持する。受入fixtureだけで表示し、通常Appの画面入口・実source接続は追加していない。H4b2以降の正式呼出し／Trend定義・adapter、ChronoGazer還元等は後続。上流・S7・実環境には接続していない。

## 通常Appの履歴検索workspace（H4b2、2026-11-02）

H4b1は[PR #36](https://github.com/tyaro/temp-scada/pull/36)でマージ済み（`9d273aead1814088b34d7149d9d0e72bc3ab9332`）、[全体CI 41362821595](https://github.com/tyaro/temp-scada/actions/runs/41362821595)成功。Astra主設計の[H4b2](../design/runtime/historian-history-workspace.md)を実装した。通常Appの「記録→履歴トレンド」からBanto Modalで系列・UTC範囲・raw／minmax・点数を指定して明示検索できる。既定は未接続を説明し、sample系列や自動検索を作らない。

任意HistoryServiceのcontextは1MiB以下のowned／frozen plain JSONとして検証し、最大256件の一意なopaque系列IDとlabelを受け取る。現在ProjectのID／revision一致に加え、Project object・workspace世代・service identityで表示と取得を守る。form編集・close・Project／service変更で結果を退役し、同じcontrollerをModal開閉の外で保持して、Abort無視のread終了まで物理一枠を空けない。履歴Modal中は背後の編集shortcutを遮断する。H1のID grammar・最終query検証を共用し、UTCはcanonical文字列のround tripで検査する。

TS全体1,482件（新規39件）・型検査0error／0warning・build・関連Chromium32件（新規8件）が成功。通常Appへのservice注入だけで、未接続／不正・不一致・空context、両テーマraw／minmax、条件変更clear、tooManyPoints／partial、取消、close-reopen物理一枠、同source新service、同ID／revisionのファイル置換、Project編集とshortcut遮断、Project書出し不変を確認した。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

Project 0.35.0・SDK固定版・Banto 6.9.0・H1・Rust・DB format 5・依存は維持する。通常mainは未接続で、実SQLite／HistoryHostへのbrowser adapter・transport／認証は未追加。次は永続Trend定義・shape接続を設計し、opaque参照の保存と接続先での解決を分ける。ChronoGazer還元・実媒体受入等も後続。上流・S7・実環境へ接続していない。

## 永続Trend定義と画面参照の採用設計（H4c、2026-11-02）

[PR #37](https://github.com/tyaro/temp-scada/pull/37)はマージ済み（`00d860e8293dc31d269fb11a0a1f144f62901253`）、[全体CI 41416523675](https://github.com/tyaro/temp-scada/actions/runs/41416523675)成功。通常Appの明示履歴検索は提供済みである。次工程の[H4c](../design/runtime/historian-trend-definition.md)をAstra主設計で文書化した。

採用する最初の経路は「ProjectへTrend定義を保存→画面の参照shapeから単一の履歴workspaceを開く」である。ペン・色・表示期間・mode・点数を記録設定から分け、保存したnamespace／opaque系列IDと接続元の明示宣言が一致する場合だけ適用する。namespaceは実DBの検証済みidentityや認証の代わりにはならない。単位・型・由来は過去segment metadataを使い、同名系列や別namespaceへ自動で置き換えない。

設計PR #38は文書だけの変更で、Schema、Rust／TS、Project 0.35.0、通常App、DB format 5、SDK／Banto依存を変更しなかった。Trend保存・配置・色の適用は未実装。H4c1の独立契約、H4c2のProject 0.36.0／静的参照shape、H4c3のcontext v2／preset／画面actionの順に小さいPRで実装する。常時inline chart・liveとのmerge、実History adapter・transport／認証、ChronoGazer還元は後続である。同PRの検証は現行コードとの責務照合・文書整形・参照確認で、実行テストの追加や実Hub／S7／DB接続はない。

## 独立Trend定義の共通検証契約（H4c1、2026-11-02）

[PR #38](https://github.com/tyaro/temp-scada/pull/38)の採用設計はマージ済み（`4203d6d2e7caecd699f7a1f2c900d585aa33b07b`）、[全体CI 41422420597](https://github.com/tyaro/temp-scada/actions/runs/41422420597)成功。Astra主設計の[H4c1](../design/runtime/historian-trend-definition.md)として、独立TrendDefinitions文書の共通Schema、Rust／TS validator、共通fixtureを追加した。

最大128定義・各1〜8pen、namespaceとopaque seriesId、色・期間・mode・点数の有限契約を検証する。IDは同梱H1 resourceを参照し、文字列は明示Unicode空白集合とscalar条件、JSONは整数表記へ正規化したcompact UTF-8値で1MiB／depth32／node250,000に制限する。名前・色の綴り・順序を変えずに所有し、TSの返却snapshotは凍結する。系列実在や接続認証の証明は行わない。

共通85fixtureがRust／TS／browserで一致し、1MiB境界・1byte超過、nativeのfloat表記、Unicode／ID末尾改行、重複と点数予算、namespace分離を確認した。Rust workspace388件（新規4）・TS全体1,578件（新規100）・型検査0error／0warning・build・Clippy／rustfmt・関連Chromium16件（新規2）が成功。Astra最終レビューに必須修正はない。全体CIはPRで確認する。

Project 0.35.0・App／main・DB format 5・H1・SDK／Banto依存は維持する。保存・配置・context v2は未実装。次はH4c2でProject側にも同じresourceと意味検査・予算を使い、参照整合性とSymbol配置禁止を加える。上流・S7・実Hub／DB／設定・資格情報へ接続していない。

## ProjectのTrend保存と静的参照配置（H4c2、2026-11-02）

[PR #39](https://github.com/tyaro/temp-scada/pull/39)はマージ済み（`abff1ec8097630bbd300ebfe78747842685003b8`）、[全体CI 41429814220](https://github.com/tyaro/temp-scada/actions/runs/41429814220)成功。Astra主設計の[H4c2](../design/runtime/historian-trend-definition.md)を実装し、Project 0.36.0へ任意trends配列とtrendId参照shapeを追加した。共通H4c1 resourceと意味検査・独立wrapperの1MiB予算を再利用し、参照存在・Symbol禁止をnative／TSで検査する。旧0.35.0は明示拒否し、現行examplesと既存legacy変換の出力を揃えた。

「挿入→トレンド定義・配置」で定義・ペンを編集し、定義だけ保存／定義と配置の原子保存、共有原本の更新、参照切替、原本の独立コピー、未使用定義削除を提供する。失敗時はProject／Undo不変、管理ModalはProject object／世代／画面の一致を確認し、未保存入力を保護する。静的SVGカードは主画面・埋込み・ミニマップ・独立小窓へ定義名を反映する。カードは「履歴表示は準備中」と示し、検索actionは作らない。

同ownerの配置／配列／画面複製は参照を維持する。system clipboardは依存画面内のTrendも含めてコピー／切り取り／貼付を全拒否する。originやProject ID一致を許可の根拠にしない。参照配置が残る定義の削除を拒否し、配置削除で定義を自動削除しない。汎用の塗り設定をペン色として扱わない。

共通Project fixture18件がnative／TSで一致した。Rust全389件（新規1）・TS全1,604件（新規26）・型検査0error／0warning・build・Clippy／rustfmtが成功。関連Chromium47件（新規6件）が成功。新規6件で両テーマの保存／再読込・一括Undo／Redo・色／別名／順序、draft・shortcut・Project置換、共有編集／独立化／参照切替／削除、clipboard拒否、全SVG表示先を受け入れる。関連回帰も確認し、Astra最終レビューに必須修正はない。全体CIはPRで確認する。

H1／DB format 5／SDK固定版／Banto 6.9.0と外部依存は維持する。通常mainは未接続で、保存したnamespaceや系列の実在確認はまだ行わない。次のH4c3でcontext v2とpresetを既存単一HistoryWorkspaceへ接続し、読取active1を維持する。実adapter・transport／認証・inline chart・ChronoGazer還元は後続。上流・S7・実Hub／DB／設定・資格情報へ接続していない。

## 保存Trendからの明示履歴検索（H4c3、2026-11-02）

[PR #40](https://github.com/tyaro/temp-scada/pull/40)はマージ済み。[修正後の全体CI](https://github.com/tyaro/temp-scada/actions/runs/41453590820)は全7ジョブ成功。H4c3は保存済みTrendを、主画面の表示プレビュー・独立小窓のカードまたは編集Inspectorの「履歴を開く」から既存HistoryWorkspaceへ渡す。終了UTCは毎回空欄から明示入力し、開始は保存期間から計算する。期間・mode・点数・ペン順は定義に従い、手動検索へ移る時は明示解除して結果を消す。

HistoryContext v2は必須namespaceを持ち、Project ID／revisionに加えて定義のnamespaceと全penの系列IDを照合する。v1手動検索を維持し、v1の保存preset利用・別namespace・系列不足は理由を表示して取得しない。alias／色は系列IDへ対応付け、応答segmentの元名称・単位・型・sourceを隠さず、未知系列も既存の部分結果で説明する。

Project object／workspace世代／service／openごとのpresetと起点画面・Popup instanceで結果を所有する。変更・close・起点終了でclearし、Abort非協力の旧Promiseが終わるまで物理一枠を保持する。埋込みとミニマップは静的描画で取得actionを持たない。SVGのキーボード操作とclose後のフォーカス復帰も受け入れる。

TS全1,623件（新規18）・型検査0error／0warning・buildが成功。関連Chromium47件（新規11）が成功し、Astraのread-only実装レビューに通常経路の必須修正はない。全体Prettier検査も成功した。詳細は採用設計のH4c3節を参照。全体CIはPRで確認する。Project 0.36.0／H1／DB format 5／固定SDK／Banto依存を維持し、nativeコードは変更しない。namespaceはcaller宣言の照合で実DB identityや記録済みの証明ではなく、通常mainは未接続である。実adapter・transport／認証、inline常時表示、長期検索、ChronoGazer還元は後続である。

## 独立した記録計画の純粋契約（H5a、2026-11-03）

Astra主設計のH5aとして、単一group・1〜8memberのDesiredRecordingPlan v1 Schema、Rust owned wrapper／validator、TS owned／frozen parserとboolean validatorを追加した。group／plan／memberのID poolを分け、H1 IDの正規grammarを再利用する。disabledでも完全設定を要求し、秘密・deployment設定・永久identity fieldは未知fieldとして拒否する。構造受理はidentity解決やimmutableな配布済み版の証明ではない。

共通fixture139件、所有・非JSON・予算の単体、browser module評価で検証した。Rust全393／TS全1,778、型検査0error／0warning、build、Clippy／fmt、全体Prettier、関連Chromium31件が成功し、Astraレビューに必須修正はない。文字列／compact JSON walkerは既存Trendと共用し、旧入力制限の既定値を維持した。Project 0.36.0・H1・DB format 5・記録Host／SDK・通常Appと依存は変更しない。編集・配布操作はまだ提供せず、次はH5bの永続applied台帳／CAS・receiptを実装する。

## 記録計画の永続台帳（H5b1、2026-11-03）

Astra主設計の[H5b1](../design/runtime/historian-recording-plan-ledger.md)として、native `SqliteStore`へ明示mapping登録、計画の原子的apply、現在状態・request別receipt照会を追加した。mapping／applied／保持版のCAS、同ID再送の結果固定、desired版の不変性、予約系列のHub／incarnation／segment衝突を検査する。計画・予約・receipt・head・commitは同時確定し、未記録の予約系列は履歴検索へ公開しない。

DB formatは6へ更新し、旧5と未知版は移行せず拒否する。`scada-model`へのpath依存と`sha2 = "=0.10.9"`を追加した。Project 0.36.0・H1・固定SDK／Bantoは維持する。managed storeはdisabled計画でも新規手動／時刻付きsessionを共通入口で拒否する。既存session／tickの完全一致再送は維持する。

受入は隔離した一時SQLiteのみ。CAS／再送、8member、active記録／保持job、破損head・hash・first-use、4096版上限、FULL／取消／panic／cleanup失敗、各COMMIT境界のプロセス終了と再起動を検証する。管理照会は同期のidle store APIで、Running中の別readerやSDK activationは追加しない。次はH5b2のsession binding、H5cのsupervisor、H5dのProject編集である。

ローカル受入はRust workspace417件（新規24、process worker含む）、TS1778件／121ファイル、型検査0error／0warning、build、Clippy／rustfmt、関連Chromium27件が成功。Astraの最終read-onlyレビューに追加の必須修正はない。browserは既存契約・検索の回帰で、管理UIや実接続は未追加。全体CIはReady for ReviewのPRで確認する。

PR #44レビューのP2を修正した。異なる8applicationから予約された8memberの同設定再適用を再現し、同一transaction内だけでfirst-use検証根拠を共有する。256行上限と破損検査を維持し、低予算時のrollbackと次operationの再検証も確認する。この修正はPR #44へ反映し、H5b2のactivation bindingとは別の区切りで受け入れる。

追加P2の、重ならない8member群の切替も修正した。さらにseries／segment first-useが異なる32 originsと別々の保持版の正常切替まで回帰し、関連根拠のindexed JOIN取得と共通validatorによって256行上限内へ収めた。検証・bytes／SQL／VM課金は維持し、Astra再レビューに必須修正はない。

## 記録開始と適用計画の原子的な結合（H5b2、2026-11-03）

Astra主設計の[H5b2](../design/runtime/historian-recording-activation.md)として、native専用activation、ID別照会と最新開始の復元照会を追加した。現在applied・mapping・保持版、enabled、保持cutoff、新session／clock epochを照合し、固定specとPlanRefをstoreが生成する。永久metadata・session・timed evidence・安定receipt・headを同一commitへ保存する。開始後のstatusはreceiptから分離し、旧要求の再送はclosed／interruptedでも再開せず元結果を返す。

managedな新規manual beginのgateは維持し、専用入口だけでbindingを作る。再起動は既存規則どおりactiveをinterruptedへ確定し、latest照会で開始根拠を発見できる。欠落した永久metadataや開始証拠を未設定へ降格したり、黙って再生成したりしない。DBは7へ更新し、5／6／未知版は移行せず拒否する。Project0.36・H1・固定SDK／Banto・依存は維持する。

新規20native（process worker含む）で、8memberの同一／異なる8予約元、CAS・再apply・旧再送・保持fence、4,096件容量、破損、FULL＋取消、panic／rollback拒否、COMMIT境界のprocess exit／再起動を受け入れる。開始commitはSDK/workerのRunningを意味しない。次のH5cで、実clock取得点の専用開始戦略、停止前preflight・stop／join・fresh SDK pin・明示activateと再起動制御を接続する。Project/UIはH5dである。

H5b1の追加レビュー修正を取り込んだ最終ローカル受入はRust workspace437件・Clippy／rustfmtが成功。既存契約のChromium8件と整形・文書リンクを確認し、全体CIは後続Ready for Review PRで確認する。Astraの最終read-onlyレビューに必須修正はない。

## 適用済み計画からのRecorder／Host開始（H5c1、2026-11-03）

[H5c1採用契約](../design/runtime/historian-managed-recorder.md)に従い、`Recorder::start_managed`と`RecordingHost::start_managed`を追加した。既存activation IDの流用を拒否し、保存済みの全descriptorとPlanRef、期待版を照合する。同じwriterを保持したまま実clockからanchorを一度だけ取得し、その開始点でnative activationを確定する。activation遅延は既存slot処理で欠測へ投影し、anchorを動かさない。

開始成否が不確かなerrorはActivationUnconfirmedとして区別し、capture/appendや推測cleanupを開始しない。正常開始後はcompletionにreceiptを保持する。manual/managedは同じHostのowner/retention latch/clean-pause gate、SDK shutdown・join処理を使い、callerの取消tokenはrunの停止にも共有する。deadlineは開始専用で、稼働中timerへ転用しない。

新規native13・runtime unit2／integration6でRust全458件、Clippy／fmt、既存契約Chromium8件が成功した。SDK mockの実値保存、join取消/Busy、正常停止後の新domain、Drop/reader lease、実FULL・応答喪失・時計・予定3600slotを受け入れ、Astraレビューに必須修正はない。DB7・Project0.36・H1・SDK/Banto・依存を維持する。通常Appの実接続は追加しない。次はH5c2のRunning中preflight、stop/join/apply/activate supervisorとfresh SDK解決の調整である。
