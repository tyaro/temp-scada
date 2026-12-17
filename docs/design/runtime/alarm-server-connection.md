# 警報サーバーとのつなぎ方（#480 P6b）

I8ap の Runtime では ACK の成立が配信されると対象の警報が各端末の鳴動対象から外れる。他の未確認警報は維持する。「ブザー停止」は既定でその端末だけを消音する。[警報別の自動 ACK](alarm-stage3-design.md#6-ack-とブザー停止) を有効にした場合だけ、対象の回へ通常の ACK を送る。[ブラウザ運転端末の権限](access-policy.md) は案 A 段階 4 の要件。

I8 で参加済みのサーバーは [共通認証と登録端末による ACK](access-policy.md) を使う。以下の P6b の個人セッションによる ACK は未参加環境の動作。

状態: **設計（P6b-0、2026-12-10 作成。同日のユーザー指示で、端末は scada-server 経由に揃えた（§3）。§9 の Q2〜Q11 も同日に推奨どおりで決定）**。アプリの実装はまだ無い。

#480 の第 1 段階（P6b）で、temp-scada を banto-industrial の警報サーバー（`banto-alarm-server`、上流 #1439）につなぐ形を決める。[段階3 警報の設計](alarm-stage3-design.md)の host の Engine（暫定）を、表示・ACK・定義の適用の側から警報サーバーへ置き換える。認証の考え方は[アクセス方針](access-policy.md)の「Hub と警報サーバーの認証」を受け、その「未決」をここで決める（§9）。

## 1. 範囲

P6b でやること（#480 の 2026-12-10 の申し送り）:

1. Project の警報定義の編集と、適用先（Hub の設置・適用した版）の確認。適用は警報サーバーへ。
2. 通常 Runtime の一覧・履歴・ブザーを警報サーバーにつなぐ。評価不能（condition 単位、`changedWhileUnavailable`）も出す。
3. ACK は表示中の回（`occurrence`・`recurrence`）を指定し、押す人が警報サーバーにログインしたセッションで送る。temp-scada 自身はログイン不要のまま。
4. 仮想 PLC → Hub → 警報サーバー → 通常 Runtime の一巡の受入（§8）。

範囲外: 警報サーバーのインストーラへの同梱（#534）、上下限の警報の判定（上流が `unsupported` で断る。§9 の Q7）、Shelve・latch、ブラウザの端末（案 A 段階 4）、帳票、警報サーバーの冗長化、temp-scada 自身の認証の再開。

## 2. 上流の契約の要点

正本は上流の `docs/alarm-server/alarm-server-design.md` §6 の「P4a〜P7c で決めたこと」（banto-industrial main `16fec37b`、2026-12-09 に読んだ）と #480 の 2026-12-09 のコメント 2 件。ここには temp-scada の作りに効く点だけを写す。形の細部は実装の段で上流の試験と突き合わせる。

| 口                                          | 認可                                                        | temp-scada での使い道                                                                                                                              |
| ------------------------------------------- | ----------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /api/v1/status`                        | 無し（`version`・`engine.state` だけ）                      | 接続の設定の「つながるか」の確かめ                                                                                                                 |
| `GET /api/v1/status/detail`                 | `alarm.read`                                                | `hub_id`・`history_id`・`session`・`hub`（接続の状態・観測した `hub_id`）・Engine の状態・評価不能の数・`tls` の指紋（大文字のコロン区切り）と期限 |
| `GET /api/v1/alarms/snapshot`               | `alarm.read`                                                | 一覧・小札・帯・ブザーの元                                                                                                                         |
| WebSocket `/api/v1/alarms/stream`           | `alarm.read`                                                | `snapshot` → `change`・`status` → `resync`（`gap`・`lagged`）                                                                                      |
| `POST /api/v1/alarms/ack`                   | `alarm.ack` の**ログインのセッション**だけ                  | ACK                                                                                                                                                |
| `GET /api/v1/alarms/history`                | `alarm.read`                                                | 履歴の窓（新しい順、`before` のカーソル）                                                                                                          |
| `GET /api/v1/alarms/events`                 | `alarm.read`                                                | 古い順の追いつき（`gap` と `reset` を区別）                                                                                                        |
| `GET` / `PUT /api/v1/definitions/{hubId}`   | GET は `alarm.read`、PUT は `alarm.define` のセッションだけ | 適用済みの版の確かめと適用                                                                                                                         |
| `POST /api/v1/definitions/{hubId}/takeover` | `alarm.define` のセッションだけ                             | 別の Project への引き継ぎ                                                                                                                          |

- **認証**: API キー（`al_…`、スコープ `alarm.read`）か banto のログインのセッション。セッションの要求には CSRF の `X-Banto-Client` が要る。WebSocket は `Authorization: Bearer`（Rust の host から送る）。セッションはメモリだけで、通常 8 時間・無操作 1 時間、警報サーバーの再起動で切れる（Hub の「ログインしたままにする」7 日は無い）。権限（`alarm.read`・`alarm.ack`・`alarm.define`）はロールからは出ず、アカウントごとに付ける。開いたままの配信は 15 秒ごとに資格を確かめ直し、無効なら close 1008。
- **つなぎ方**: 平文の `listen`（既定 `127.0.0.1:8725`）はループバックだけ。別の PC からは TLS の `tls_listen`（例 `0.0.0.0:8726`）で、証明書は **SHA-256 の指紋（DER）で固定**する（CA の検証ではない）。証明書を作り直すと指紋が変わる。
- **配信の順序**: snapshot と `change`・`status` は `generation`・`session_id`・`seq`・`version` を持つ。世代が小さければ捨てる、大きければ取り直す。同じ世代で `seq` が今以下は捨て、+1 は当て、飛びは取り直す。`status` は `version` が今以下なら捨てる。遅い受け手は `resync`（`lagged`）と close 1013、送る前に飛びを見つけたときも `resync`（`gap`）の後に close 1013 で閉じる（上流 `alarms.rs`）。`change` は変わった `conditions` のほかに `removed`（終えた condition）・`events`（この確定で書いたイベント）・適用のときだけ `applied` を持つ。
- **condition の欄**: `id`・`display`（`normal`・`pending`・`active_unacked`・`active_acked`・`returned_unacked`）・`active`・`acked`・`occurrence`・`recurrence`・`unavailable`・`order_key`・`occurred_at_ms`・`name`・`message`・`severity`（`high`・`medium`・`low`）など。Engine は `engine.state`（`not_applied`・`reconciling`・`running`・`unavailable`＋`reason`）、`store_error`、`unavailable_conditions`（理由ごとの数）。ブザーの状態は API に無く、端末が未確認の回の集合から鳴らす（上流 A9）。ほかに `delay`（`on_delay`・`off_delay`）・`awaiting_reoccurrence`・`order_key`（`{generation, seq}`）。`engine.reason` は `disconnected`・`receive_lost`・`hub_mismatch`、ほかに `pending_reconcile`。`changedWhileUnavailable`（評価不能の間に変わった印）は condition ではなく、イベント（`occurred`・`reoccurred`・`returned`）の `detail` に `"changedWhileUnavailable": true` として載る（P6b-1a で上流 `16fec37b` のソースで確かめた）。snapshot・`change` の `applied` は `{project_id, revision, hash, applied_at_ms, applied_by, alarms}` で、`apply_generation` は定義の `GET` にだけある。
- **ACK**: 本文 `{"items":[{"id","occurrence","recurrence"}]}`（1〜1000 件、知らない欄は 400）。結果は項目ごとに `accepted`・`other_occurrence`・`already_acknowledged`・`not_found`・`store_error`・`engine_stopped`・`hub_mismatch`・`internal_error`。押した人はセッションからだけ取り、本文の名前は受けない。認証なしは 401、API キー・`alarm.ack` の無い利用者・CSRF の印の無いセッションは 403（権限は要求ごとに読み直すので、ログインの後に外しても 403）。項目は 1 件ずつ別に確定する。`other_occurrence` は発生していない警報も含む。
- **履歴と追いつき**: `history` は新しい順で `next_before`（`more` は無い）。絞り込みは `from`（以上）・`to`（未満、どちらも UNIX のミリ秒）・`kind`・`alarm`・`project`・`before`・`limit`（既定 100・最大 1000）だけで、知らない欄・`limit` の 0 と超過・`from > to` は 400。`events` は `after=<履歴の id>:<通番>` で古い順、`gap: {from,to}`（消えた通番）と `reset`（`history_changed`・`cursor_ahead`）は別の欄、`more` に従ってたどる。
- **定義の適用**: 本文 `{"project_id","revision","hash","definitions"}`。`definitions` は temp-scada の `AlarmDefinition` の列そのまま。hash は RFC 8785 で正規化した `definitions` の SHA-256（小文字 16 進 64 桁、上流の見本の値あり）。`ETag` は `"<履歴の id>-<適用の世代>-<hash 先頭16>"`。最初は `If-None-Match: *`、以後は `If-Match`（無ければ 428、違えば 412 と `current_etag`）。同じ revision で別の hash は 409 `revision_reused`、別の Project は 409 `other_project`（引き継ぎの口へ）。上下限（`source.kind = "threshold"`）は 400 の `unsupported`。未適用の `GET` は 404 `not_applied`、`hubId` が設定と違えば 404 `unknown_hub`、`If-Match: *` は 400、同じ版の `PUT` は 200 で `unchanged: true`、hash の不一致は 400 `hash_mismatch`、保存できない・判定の task が止まっているは 503（`store_error`・`engine_stopped`）。引き継ぎは未適用なら 409 `not_applied`、`from_project_id` が違えば 409 `from_project_mismatch`、同じ Project なら 400 `same_project`、`If-None-Match: *` は 400。名前・文言・優先度だけの変更では回を終えず、タグ・発報極性・遅延・ACK の種類の変更・無効化・削除は回を終える（`ended`）。`PUT`・takeover の 200 の本文は `unchanged`・`applied`（版。`apply_generation` を含む）・`added`・`changed`・`removed`・`display_changed`・`ended`（どれも警報の id の列）、`invalid_definitions` の `problems` は `index`・`id`・`field`・`code`・`message`、takeover の本文は `PUT` の本文に `from_project_id` を足したもの（2026-12-10 P6b-4a で上流 `apply.rs` で確かめた）。
- **暫定 Engine からの切替**（上流 §8、案の段）: 状態は引き継がない、旧い DB は読むだけで残す、`hub_id` ごとに運転の正本は 1 つ、切替の前に未確認を残さない。検証だけの `?validate=only` と適用の解除の `DELETE` は上流でも案で、まだ口が無い。切替の保留中は「判定停止」と断定せず「切替保留・判定状態未確認」と出す（オーナーの申し送り）。

## 3. 構成

### 3.1 誰がつなぐか

**scada-server が警報サーバーにつなぎ、端末は scada-server の口だけを使う**（2026-12-10 ユーザー決定。§9 の Q1）。読取り・ACK・定義の適用のどれも経由に揃え、端末から警報サーバーへ直接つなぐ道は作らない。

- 理由: 案 A（[端末のつなぎ方](scada-server-terminal-connection.md)）を選んだ理由は Hub に限らない。直接つなぐと、警報サーバーの TLS の口・防火壁の規則・端末ごとの指紋の手入力・端末ごとの読む鍵の発行が要り、A5 で外した手作業が戻る。警報サーバーは Hub・scada-server と同じ PC に置くのが普通で、そのときは server からループバックの平文と読む鍵 1 本で済み、警報サーバーを LAN に出さない。ブラウザの端末（案 A 段階 4）は指紋の固定も別オリジンへのトークンの送信もしにくく、どのみち中継が要る。
- 「読取りは経由、ACK だけ直接」の折衷は取らない（ACK のために全部の端末に TLS と指紋が要り、経由の利点が消える）。
- 埋め込みの端末と Editor も同じ口を in-proc の `ServerClient` で使い、別の挙動にしない（案 A の値の中継と同じ）。
- 定義の `GET`・`PUT`・takeover の中継は Editor だけが使うので（Editor は server の PC だけ。案 A §7.1 の 1）、in-proc の `ServerClient` だけに置き、共有の端末向けの LAN の口には出さない。ログイン・ログアウト・ACK・履歴・配信の口は LAN にも出し、どれも端末の鍵を要る。
- 案 A §7.1 の 4（共有の端末は暫定の警報 Engine を動かさない、警報は #480 で扱う）を、この形で満たす。

### 3.2 持つ物と通る道

| 項目                                    | 持つ人・通る道                                                                                            |
| --------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| 警報サーバーの URL・指紋・読む鍵 `al_…` | **scada-server が 1 組**。server の端末で設定し、鍵は資格情報ストア（§3.4）。共有の端末は持たない         |
| 一覧・小札・帯の元（snapshot・配信）    | server が警報サーバーへ WebSocket を 1 本張り、写しを持つ。端末へは server の口（端末の鍵）で配る（§5.1） |
| 履歴・定義の GET・status                | server が読む鍵で要求ごとに中継する                                                                       |
| ログイン                                | 端末の host → server → 警報サーバーの `/api/auth/*`。**トークンは端末の host のメモリだけ**、端末に 1 人  |
| ACK・定義の PUT・takeover               | 端末の host がトークンを要求ごとに載せ、server は `X-Banto-Client` を付けて素通しする                     |
| ブザー                                  | 今のまま端末だけ（写しの未確認の回から鳴らす）                                                            |

### 3.3 server が人のセッションを通すときの決まり

- server は人のトークンとパスワードを**保存しない・ログに出さない・解釈しない**。要求ごとに受けて警報サーバーへ渡すだけ。応答のトークンは端末へ返すだけで控えない。
- 押した人は警報サーバーがセッションから取る（上流 A8）。server は本文を読まず・足さず、上流の 400（知らない欄など）をそのまま返す。
- 人のトークンは、端末から server へはヘッダーだけで運ぶ。URL・誤りの文・tracing の span・`operations.db`・中継の記録に載せない。端末の host のログと webview へ返す誤りの文も同じ。
- 札の掛け外しの利用者の証明（`scada-server-core.md` §3 の 7）など、ほかの用途に警報サーバーのセッションを使わない。temp-scada の認証は延期のまま。
- 端末と server の間の鍵（案 A の端末の鍵）は「どの登録済みの端末から来たか」の確かめで、人の確かめではない。server は ACK・適用の中継の記録に端末の id を残してよい（押した人の正本は警報サーバーのイベント）。
- 経路は案 A の TLS（指紋で固定）か同じ PC の中で、パスワードとトークンが平文で LAN に出ない。server は既に Hub の書き用キーを持つ信頼の中心なので、信頼の形は変わらない。
- **接続の切替をまたがない**: server は警報サーバーの接続の設定（URL・指紋・読む鍵）を保存し直すたびに、新しい**接続の id** を振る（§3.4）。端末から見た scada-server が同じでも、宛先の警報サーバーは変わりうるため。
  - ログイン・snapshot（写し）・定義の `GET`（適用の確かめと差分）は、server が返すときにその時の接続の id を付ける。端末の host は人のセッションを、ログインした時の接続の id と組で持つ。
  - ACK・定義の `PUT`・takeover・ログアウトの要求には、端末が拠った接続の id を付ける（ACK は写しの、`PUT`・takeover は直前の `GET` の、ログアウトはセッションの id）。server は**転送の前に**今の接続の id と比べ、違えば警報サーバーへ送らずに `alarm_connection_changed` で断る。遅れて届いた要求・開いたままの確認画面からの操作も同じ規則で断る。
  - 端末は接続の id が変わったのを見たら（写しの取り直し・`alarm_connection_changed`）、その id の人のセッションを捨て、古い写し・開いている確認画面を今のものとして扱わず閉じる。「警報サーバーの接続が変わりました。表示とログインからやり直してください」と出す。古い宛先へのログアウトは送らない（古い宛先は無操作 1 時間で切れる）。
- **ログインの締め出し（2026-12-10 に Banto v11.6.0 の `banto-server` の `auth/policy.rs`・`state.rs` で確かめた）**: 失敗は 2 つの軸で数える。接続元の IP と利用者名の組で 5 回、接続元の IP だけで 20 回で、どちらも 60 秒締め出す。同じ IP から同時に確かめるのは 4 件まで。`X-Forwarded-For` などの見出しは読まない。セッションは IP に結び付かない。中継ではどの端末も server の IP に見えるので、利用者ごとの 5 回はそのまま効き、IP の 20 回は全部の端末で合わせて数える（60 秒の間に全部の端末で 20 回間違えると、全員が 60 秒ログインできない）。閉じた網の運転の人数では許すことにし、締め出し（429）は「ログインの失敗が続いたため、しばらく待ってからやり直してください」と出す。困るようになったら上流へ中継の扱いを頼む。
- **権限の調べ方（同じく確かめた）**: `POST /api/auth/login` の応答は `{success, token}`（誤りは 200 の `{success:false, error}`、締め出しは 429）で、権限は載らない。ログインの後に `GET /api/auth/identity`（`permissions` を返す、Banto #697）で `alarm.ack`・`alarm.define` を調べる。警報サーバーの Banto の版がこの口を持つことは P6b-3 で上流の試験と突き合わせる。

### 3.4 webview と host の境界・server の設定

- トークン・パスワードは端末の host だけが扱う。webview にはログイン中の利用者名・状態だけを返す。パスワードはログインの命令の引数で一度だけ渡し、host は保存しない。今の `AlarmFeed`（`project-file-service.ts`）の形を保ち、元が server の写しに替わるだけにする。画面の導出（`alarm-view.ts`・`alarm-list.ts`・`alarm-banner.ts`）は流用し、欄の対応は §5.1。
- 警報サーバーの接続の設定（URL・指紋・接続の id）は **server の設定**に持つ。接続の id は設定を保存し直すたびに新しく振り（§3.3 の「接続の切替をまたがない」）、鍵の名前にも使う。読む鍵は Windows の資格情報ストア、サービス `temp-scada-alarm-read`、アカウントは接続の id（§9 の Q4）。設定の画面は server の端末（Editor）の server の設定の節に置く。
- URL は、同じ PC なら `http://127.0.0.1:8725`、別の PC なら `https://<host>:<port>` と指紋（必須）。指紋は、実際の待ち受けに使う証明書のもの（別の PC のときだけ、server の 1 か所に手で入れる）。警報サーバーの管理者が、サービスを起動した後に、サービスと同じ構成で `banto-alarm-server tls-fingerprint` を実行して出した値を使う（#534 の新規の手順と同じ）。`prepare-tls` が出す値は置き場の自己署名証明書のもので、管理者が `[tls]` で別の証明書を指定した構成では違うので使わない。合わなければ断り、「証明書が変わりました。警報サーバーの管理者に新しい指紋を確かめてください」と出す。`status/detail` の `tls.expires_soon`・`expired` を server の状態に出す。
- ブラウザ版（host が無い）は今と同じく「デスクトップ版だけ」と理由を出す（案 A 段階 4 で server の口を使う形にする）。

## 4. 定義の編集と適用（Editor）

- 編集は今の「警報の定義」の作業タブのまま（正本は Project）。
- **「警報の元」が `alarmServer` のときだけ適用・引き継ぎできる**。`provisional` のときは断り、切替（§7）へ案内する（暫定 Engine が動いたまま適用すると二重の判定になる）。
- **適用先の確かめ**: 定義の作業タブに「警報サーバー」の節を置き、server 経由の `GET /api/v1/definitions/{hubId}` で、適用先の Hub（`hub_id`）・適用済みの Project・revision・hash・適用した人と時刻を出し、今の Project の定義の hash と同じかを「同じ」「違う（未適用の変更あり）」「別の Project」「未適用」で示す。`hubId` は server が中継している Hub の `hub_id` を使い、警報サーバーの `status/detail` の `hub_id` と違えば適用を止めて理由を出す。
- **送る列**: 保存済みの Project の `alarms.definitions` から、警報サーバーが受ける定義（今は `source.kind = "bit"` だけ。Q7）を元の順のまま抜き出した列を先に決める。各要素は保存済みの JSON をそのまま使い、TS の側で作り直さない。**hash・適用済みとの比較（上の「同じ」「違う」）・差分の確認・`PUT` の本文は、すべてこの同じ列から作る**（全定義の hash で比べると、上下限が残る Project は適用の後も「違う」のままになり、全定義を送れば `unsupported` になるため）。抜き出しは host（Rust）が行う。送る列が 0 件なら適用を断る（空の列を上流が受けるかは P6b-4 で確かめる）。
- **hash** は送る列を Rust で RFC 8785 に従って計算する（上流の見本の値を契約の試験にする）。計算は端末の host で行い、server は素通しする（警報サーバーが計算し直して照合する）。
- **revision** は Project に持たせない。適用のたびに今の版を読み、同じ Project で hash が違えば `revision + 1`、同じなら送らない（「適用済みと同じ」）。未適用・別の Project なら 1 から（§9 の Q6）。
- **適用の操作**: 「警報サーバーへ適用」を押すと、ログインの小窓（§6.1）→ 差分の確認（追加・変更・削除と、回を終える警報の数。終える規則は §2 の上流のまま）→ `PUT`（`If-Match` は直前の `GET` の `ETag`）。412 は「ほかで適用されました」と出して読み直し、自動で送り直さない。400 の `invalid_definitions` は `problems` の `index`・`field` を定義の行に結んで出す。
- **別の Project**（409 `other_project`）: 今の適用の Project id と名前を出し、確認の後に `takeover`（`from_project_id` と `If-Match`）。今の回がすべて終わることを確認の文に書く。
- **応答の読み分け**（`PUT`・takeover、server は上流の状態と `kind` をそのまま返す）:

  | 応答                                                                    | 画面                                                                                       |
  | ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
  | 200 `unchanged: false`                                                  | 適用した版と追加・変更・削除・終えた回を出す                                               |
  | 200 `unchanged: true`                                                   | 「適用済みと同じです」                                                                     |
  | 404 `not_applied`（`GET`）                                              | 「未適用」。最初の適用は `If-None-Match: *`                                                |
  | 404 `unknown_hub`                                                       | 「この警報サーバーは別の設備（Hub）用です」。適用しない                                    |
  | 400 `invalid_definitions`                                               | `problems` を定義の行に結ぶ                                                                |
  | 400 `hash_mismatch`・`bad_request`・`same_project`                      | 作りの誤りとして `kind` と文を出す（試験で起きないこと）                                   |
  | 409 `revision_reused`                                                   | 読み直して revision を取り直す（自動で送り直さない）                                       |
  | 409 `other_project`・`from_project_mismatch`・`not_applied`（takeover） | 読み直して今の適用を出す                                                                   |
  | 412 `precondition_failed`                                               | 「ほかで適用されました」。読み直す                                                         |
  | 401・403                                                                | §6.2 の `alarm_session_expired`・`alarm_permission_denied`                                 |
  | 503 `store_error`・`engine_stopped`                                     | 「警報サーバーが保存できない／判定が止まっているため適用できませんでした」。版は変わらない |

- **応答が来ないとき**: 自動で送り直さない。`GET` を読み直し、Project・revision・hash が送ったものと同じなら「適用済み」と出す。違えば未適用として、操作員がもう一度押す。
- **上下限の定義**: 送る列に入れず（上の「送る列」）、上下限の定義は確認の画面に「警報サーバー未対応のため適用しません」と一覧で出す（§9 の Q7）。上流が上下限を受けたら全部送る。

## 5. 通常 Runtime の表示

### 5.1 server の写しと端末への配信

- server は警報サーバーへ読む鍵で WebSocket を 1 本張り、最初の `snapshot` から写しを作る。順序の規則（`generation`・`session_id`・`seq`・`version`）は §2 の上流のまま server が当てる。`resync`・close 1013・1001・切断は、待ってからつなぎ直す（1 秒から倍々で 30 秒まで）。close 1008（鍵の失効・権限の取り外し）と、つなぐときの 401・403 はつなぎ直さず、server の状態に `alarm_key_invalid` と出す。読む鍵か接続の設定を保存し直したときだけつなぎ直す。履歴・定義の `GET` の中継で読む鍵が 401・403 になったときも `alarm_key_invalid`。
- **`hub_id` の照合**: snapshot の `hub_id` が server の中継している Hub の `hub_id` と違えば、写しを配らず server の状態に `alarm_hub_mismatch` を出す（別の設備の警報を出さない）。
- 端末へは server の口で配る。上流の `generation`・`session_id`・`seq`・`version` は値のまま渡し、server の `instanceId` を足す（値の中継と同じ型）。server は判定も並べ替えもしない。**写しの世代**: server は写しを作り直すたび（つなぎ直し・`resync`・`session_id` の変化・接続の設定の変更）に写しの世代（値の中継の `hubGeneration` と同じ型）を 1 進める。端末は (`instanceId`, 写しの世代) が変われば無条件で snapshot から取り直し、同じときだけ上流の順序の規則を当てる（警報サーバーの `restore` などで上流の `generation` が下がっても捨て続けないため）。
- **遅い端末**: server も連番を飛ばして送り続けない。溢れた端末には取り直しを送る（上流の `lagged` と同じ。`status` は `seq` を進めないので、落とすと端末が気づけない）。今の値の配信（`crates/scada-server/src/core.rs` の `Lagged` を読み飛ばす作り）に載せるなら、この規則を先に入れる。載せるか別の口にするかは P6b-1b で決める。
- server は `change` の `events` を落とさず端末へ渡す（ブザーの一度鳴らし、§5.2）。
- **ACK の種類を添える**: 上流の condition に `ackMode` は無いので、server は適用済みの定義を読む鍵の `GET /api/v1/definitions/{hubId}` で読み、配る condition ごとに `ackMode`（Project の定義と `crates/scada-alarm` の `AckMode` の全部: `manual`・`autoOnReturn`・`none`・`noneWithSound`。無ければ `manual`）を、定義の値のまま添える。読み直すのは、つないだ時と、snapshot・`change` の `applied` が変わった時。読み終えるまでは写しを配らない（`ackMode` の無い写しで鳴らし方を誤らないため）。
  - **同じ版から取る**: 配信で版 A を受けてから `GET` するまでに版 B が適用されると、`GET` は B を返す。そのまま警報の id だけで結ぶと、同じ id の `none` と `noneWithSound` が入れ替わったときに A の発生を誤って鳴らす・鳴らし損ねる。そこで server は、接続の id と、写しの `applied` の Project・revision・hash が `GET` の版と一致したときだけ `ackMode` を添えて配る。一致しなければ配らずに写しを取り直し（snapshot から）、もう一度 `GET` して照らす。
  - 写しの `applied` が null で `GET` が 404 `not_applied` の組は、読取りの障害ではなく正常な「未適用」として配る（condition は無い）。片方だけ未適用なら一致しない扱い。読めなければ server の状態に理由を出し、つなぎ直しと同じ待ちで読み直す。
- 欄の対応: `display` を今の condition の表示（`conditionDisplay`）へ、`severity` をそのまま、`name`・`message` を表示の文言へ。小札・数値の色の `alarmId` は condition の `id` で引く。上下限の小札（`<id>:hh` など）は「警報サーバー未対応」と出す。
- **評価不能**: condition の `unavailable`（理由）を今の評価不能の行・理由のラベルに載せる。`changedWhileUnavailable` はイベントの `detail` の印なので（§2）、一覧の行には `change` の `events` から付け、server は `events` を落とさず配る。画面が写しを再取得しても表示できるよう、server は受け取った印を `MirrorCondition.changedWhileUnavailable` にも保持する。同じ発報回・再発報回で発生状態と確認状態が同一の間だけ引き継ぐ。警報サーバーから新たに全件を取得した時点で印をリセットする。Engine の `reconciling` は「初期値の照合中」、`unavailable` は理由つき、`not_applied` は「定義が未適用」、`store_error` は「履歴に書けません」。
- **つながらない間**（理由を 2 段に分ける）: 「scada-server に接続できません」と「scada-server から警報サーバーに届きません（最終受信 hh:mm:ss）」。後者の理由は `alarm_key_invalid`「警報サーバーの読む鍵が無効です」、指紋の不一致「警報サーバーの証明書が変わりました」、`alarm_hub_mismatch`「警報サーバーは別の設備（Hub）用です」、接続の設定なし「警報サーバーの設定がありません」に分けて端末にも出す。どちらも最後に受けた写しを残し、古い写しを今の状態のように見せない（今の「監視できていない」の表示を流用）。ブザーは鳴らしていた状態を保ち、切断そのものを知らせる。
- **server が止まると共有の端末の警報も見えない**（警報サーバーが生きていても）。値と書込みも同じで、逃げ道の直接の接続は案 A §7.1 の 2 と同じ理由で作らない。手当て: 切断を端末で大きく知らせる。埋め込みの server を持つ端末を閉じるときの確認の文に「ほかの端末の警報の表示も止まります」を足す。根本の手当てはサービスの host（S12b）と冗長化（範囲外）。
- **`provisional` のときの共有の端末**: 暫定 Engine は server の PC だけで動き、中継しないので、共有の端末は「警報は scada-server の PC で確認してください」と出す。
- **切替の保留**: server の「警報の元」の切替が保留のとき（§7）は、Engine の状態の代わりに「切替保留・判定状態未確認」を出す。「判定停止」とは書かない。
  - 共有の端末へは、server が写しの状態（`MirrorStatus.provisionalGate`）で server の PC の扱いを届け、共有の端末も同じ文を出す（#480 P6b-5c、2026-12-11 オーナー決定）。共有の端末は文だけで、「確かめ直す」「暫定に戻す」は server の PC の操作として出さない。`provisional` の案内は保留の知らせの下に残す。

### 5.2 ブザー

- 今の `Buzzer`（未確認の回の集合・停止・一度鳴らし）を流用する。集合は今と同じく発生中で未確認（`active_unacked`）の (id, occurrence, recurrence) だけで、復帰の後の未確認は鳴らさない。一度鳴らし（`noneWithSound`）は `change` の `events` の発生と、写しの condition に server が添えた `ackMode`（§5.1）から決める。端末は定義の `GET` を使わない（共有の端末にはその口が無い）。取り直し（snapshot）では一度鳴らしをしない。ブザー停止は端末だけの操作で、server・警報サーバーへは何も送らない。

### 5.3 履歴

- 履歴の窓は server 経由の `GET /api/v1/alarms/history` を読む（期間・種類・警報の id の絞り込みは今の窓の条件を口の `from`・`to`・`kind`・`alarm` へ）。server は §2 の欄だけを通し、上流の 400 をそのまま返す。警報の id で絞るときは今の適用の `project` も付ける（引き継ぎをまたぐと同じ id が別の警報になる）。`project_id` が null・別の行は「別の Project／不明」と出す。新しい種類（`ended`・`definitionsApplied`・`engineUnavailableStarted`・`engineUnavailableEnded`・`autoAcked` など）の表示名は P6b-2 で表にする。警報サーバーが記録しているので、画面を閉じていた間のイベントもここで見える。
- ページをたどる間に応答の `history_id` が変わったら、たどりを止めて「警報サーバーの履歴が作り直されました（復元など）」と出し、最初から読み直す。
- ACK のイベントの `actor` は警報サーバーが検証した利用者名として出す。
- 古い順の追いつき（`/events`）は、P6b では server の部品と試験（`gap`・`reset` の読み分け）だけ作る（§9 の Q8）。

## 6. ログインと ACK

### 6.1 ログインの小窓

- Banto v11.6.0 の公開パッケージ（`@banto/ui`・`@banto/admin-core`）には、別のサーバーへログインする小窓の部品が無い（`admin-core` のセッションはアプリ自身の backend 用）。小窓は Banto の `Modal` と標準の入力で作る（§9 の Q2）。
- 小窓は利用者名とパスワードだけ。端末の host が server のログインの中継の口へ送り、server が警報サーバーの認証の口（`/api/auth/*`、Hub と同じ部品）へ素通しする。成功したらトークンを端末の host のメモリに持つ。webview には利用者名と、そのセッションが `alarm.ack`・`alarm.define` を持つかだけ返す。要る権限が無ければ小窓の中で「この利用者には ACK の権限がありません」と出し、セッションは捨てる（ログアウトの要求も送る）。権限はログインの後の `GET /api/auth/identity` で調べる（§3.3）。ログイン拒否には定型文を使う。上流のエラー本文に送信したパスワードまたはセッショントークンの平文が含まれる場合は、HTTP 状態を保持し、転記する本文を破棄する。
- ログイン・ログアウトの中継も再送しない（締め出しの回数を増やさない）。ログインの結果が分からないときは失敗として出す。ログアウトは一度だけ短い待ちで送り、届かなくても host のトークンは捨てる（警報サーバーの側は無操作 1 時間で切れる）。
- 人のセッションは端末の host に **1 つだけ**で、Editor と埋め込みの Runtime が共有する。表示は「警報サーバー: ログイン中 〈名前〉」とし、ACK・適用のボタンは持つ権限で出し分ける。ログアウトは Runtime の一覧の窓の上と、Editor の定義の作業タブの「警報サーバー」の節に置く。時間は警報サーバーの規則（8 時間・無操作 1 時間）に任せ、延命の要求は送らない。端末の表示も、最後に使った時刻から 1 時間・ログインから 8 時間で消す（切れたのに「ログイン中」と出し続けないため）。最後の窓を閉じたときとアプリの終了でログアウトする（§9 の Q3）。

### 6.2 ACK

- ACK の操作は今の一覧の窓・フェースプレートのまま。送るのは画面に出している回だけ（「すべて ACK」も今見えている未確認の回の列）。
- 人のセッションが無ければ、ACK を押すとログインの小窓を出す。**ログインの後に ACK を自動で送らない**。小窓を閉じたら写しを取り直し、操作員がもう一度押す（#531 オーナーの受入）。
- **符号の読み分け**（server が返す）: 人のトークンを載せた要求の 401 だけを `alarm_session_expired` にする（端末の鍵の誤り `unknown_terminal` などと別の符号）。人のトークンを載せた要求の 403 は `alarm_permission_denied`（セッションは残し「この利用者には権限がありません」）。読む鍵の要求の 401・403 は `alarm_key_invalid`（§5.1）。そのほかは上流の状態と `kind` をそのまま返す。
- `alarm_session_expired`（警報サーバーの再起動・期限切れ）のときは、端末はセッションを捨て「ログインが切れました」と出し、送れなかった ACK は捨てて写しを取り直す。server の読む鍵の配信は人のセッションと別なので止まらない。
- server は ACK・PUT・takeover を**再送しない**。応答が来ない・途中で切れたときは、端末は「結果不明」として写しを取り直し、まだ未確認の回を画面に残す。自動で送り直さない（上流は同じ回の送り直しを安全としているが、操作員が見直してから押す規則に揃える）。
- 結果の文: `accepted` は何も出さず写しの変化で示す、`other_occurrence`「別の回になっていました。もう一度確かめてください」、`already_acknowledged`「既に確認済みです」、`not_found`「警報が見つかりません（定義が変わりました）」、`store_error`「警報サーバーが履歴に書けないため確認できませんでした」、`engine_stopped`「定義が未適用か、判定が止まっています」（切替の保留中にも出るので「判定停止」と断定しない）、`hub_mismatch`「警報サーバーが別の Hub を検出しています」、`internal_error`「警報サーバーの内部の誤り」。

## 7. 暫定 Engine との関係

- 案 A の後、共有の端末は Hub を直接読まないので暫定 Engine を動かさない（案 A §7.1 の 4）。暫定 Engine が動きうるのは server の PC（埋め込みの端末・Editor）だけで、二重の判定の相手はそこだけになる。
- server の設定に「警報の元」（`provisional`＝今の host の Engine / `alarmServer`）を持つ。既定は `provisional`（今の動きを変えない）。`alarmServer` のとき、server の PC の暫定 Engine・警報 DB は起動せず、写しは警報サーバーから作る。共有の端末は server の口を読むだけなので、端末ごとの切替は要らない。
- **二重の正本を避ける**: `provisional` のとき、警報サーバーの接続の設定があれば、起動のときと適用のときに `GET /api/v1/definitions/{hubId}` を確かめ、同じ `hub_id` に適用済みの版があれば暫定 Engine を起動しない（「警報サーバーが判定しています」と出し、「警報の元」の切替へ案内する）。`GET` の振り分け: 200 は適用済み（起動しない）、404 `not_applied` は未適用（起動する）、404 `unknown_hub`・401・403・つながらないは確かめられない側（起動せず「切替保留・判定状態未確認」、§9 の Q9）。確かめられなかったときは、server と警報サーバーがつながった時と、画面の「確かめ直す」で確かめ直す。警報サーバーの接続の設定が無ければ今のまま起動する。
- **切替の手順**（上流 §8 の検証だけの口・解除の口がまだ無いので、手での手順にする）: ① server の「警報の元」を `alarmServer` にする（暫定 Engine が止まる）② **止めた後に**暫定 Engine の未確認が 0 かを確かめ、残っていれば `provisional` に戻して切替を断る（止める前に 0 を見ると、その間の発報が旧い側に未確認で残るため）③ Editor から警報サーバーへ適用する ④ 各端末の表示を確かめる。① の後 ③ が済むまでは「切替保留・判定状態未確認」を出す。server の PC が前に別の Project を監視していた（`alarm-terminal.json` の `monitored`）ときは、③ の後も適用済みの Project と合わないので保留が続く。抜けるには、保存済みの運転用 Project であることと、この PC に未確認の警報が残っていないかを確かめてから、Editor 上端の「警報を適用」で監視先の切替を確かめる（警報サーバーの節の「警報サーバーへ適用」とは別のボタン）。**替わるもの**: この PC の監視先とローカルの警報 DB。切替先の DB に定義を適用し、切替元の監視記録を終える。どちらかに未確認があれば、終える前に件数の確認が出る。**替わらないもの**: 暫定 Engine は再開せず、警報サーバーの定義は送り直さない。次の確かめで監視先と適用済みの Project が合えば保留が解ける（2026-12-17 に MSI-A13 で起き、実機では設定ファイルの指定を外して直した。この操作での復旧は実機で未確認）。画面の案内にも出す。③ が失敗したときは、`GET` が `not_applied` と確かめられたときだけ `provisional` に戻してよい。応答が来ない・確かめられないときは保留のまま `GET` で確かめ直す（戻すと二重の判定になりうる）。上流に `?validate=only`・`DELETE` が入ったら自動の手順に置き換える。
- 埋め込みの端末の暫定 Engine は、端末の保存済みの Hub の記録（`alarm.rs` の `hub_context`、端末の読む鍵）で Hub を直接読み、server の中継は通らない（P6b-5a で確かめた）。server の Hub の接続とは別の経路なので、二重の判定は server の `GET` で避ける。
- 旧い警報 DB は消さない。`alarmServer` のときに読むだけで開く画面は P6b の範囲外。

## 8. 受入

以下の試験機情報は旧 P6b の記録。共通認証では[配備前の確認と受入手順](../../project/i8-service-acceptance.md)に従い、対象と資格を確認し直す。

上流の試験機（P6b 用に入れ直した警報サーバー、`127.0.0.1:8725`、適用済み `p7c3-project/1`、利用者 `p7c3admin`・`p7c3admin2`・`eng`。上流 `docs/testing/real-machine-test-alarm-server-p7c3.md` §13.2）を、同じ PC の scada-server からつなぐ。読む鍵（id 2・3）は期限切れの見込みなので作り直す。

1. 仮想 PLC の bit で発報 → 埋め込みの端末と共有の端末（VM `temp-scada-B`）の両方で一覧・小札・帯・ブザー、復帰、ACK（押した人の名前が履歴に出る。共有の端末からの ACK も server 経由で届く）。
2. 定義の適用: 未適用の変更あり → 適用 → 同じ、412（別のセッションで先に適用。上流の試験の手順で）、`other_project` の引き継ぎ、`provisional` のときは適用できない。
3. Hub の通信断と再接続（condition の評価不能と `changedWhileUnavailable`）。警報サーバーと server の切断と再接続、server と端末の切断と再接続（理由の 2 段の表示、写しの取り直し）。
4. 画面を閉じている間の発報・復帰が、開いた後の履歴に出る。
5. 警報サーバーの再起動後は配信をつなぎ直す。旧 P6b では ACK が `alarm_session_expired` になり再ログインする。共通認証では警報サーバーだけの再起動で端末の個人 ACK 資格は失効しない。端末の接続を失って再購読した場合は個人ログインをやり直す。いずれも**前の ACK は自動で送られない**。最新の回を取り直して押し直す。
6. 人のセッションが切れても、一覧・購読・履歴は止まらない。
7. 切替の保留中は「切替保留・判定状態未確認」と出て、「判定停止」と出ない。
8. server が止まったとき、共有の端末が「scada-server に接続できません」と出し、古い写しを今の状態に見せない。埋め込みの server の端末を閉じるときの確認の文。
9. server と端末の host のログ・画面の誤りの文に、人のトークン・パスワードが出ない。
10. 別々の人が 2 台に同時にログインし、片方のログアウトがもう片方に効かない。ログアウトが届かないまま窓を閉じても端末のトークンは消える。
11. 読む鍵を失効 → `alarm_key_invalid` → 作り直して保存し直すと戻る。`alarm.ack` を外した後の ACK は `alarm_permission_denied`。
12. 接続の切替: 警報サーバー A で警報の回か適用の差分を出す → server の設定を B に替える → 旧い画面の ACK・適用は中継されず `alarm_connection_changed` → B の表示とログインからやり直す。
13. server の再起動で端末が写しを取り直す。警報サーバーの `hub_id` が違うと写しを配らず `alarm_hub_mismatch`。

## 9. 決めたこと（2026-12-10 ユーザー）

| #   | 決めること                                                                   | 決定                                                                                                                                                                                                                                                                                                  |
| --- | ---------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Q1  | 誰が警報サーバーにつなぐか                                                   | **決定（2026-12-10 ユーザー）: scada-server 経由に揃える**（§3）。人のトークンは端末の host が持ち、server は素通し                                                                                                                                                                                   |
| Q2  | ログインの小窓に Banto の共通部品を使えるか（access-policy 未決 1）          | 使える部品が無いので、Banto の `Modal` と入力で作る。上流 Banto に部品ができたら置き換える                                                                                                                                                                                                            |
| Q3  | ログインしたままにする時間・複数の人での切り替え・ログアウトの置き場（#480） | 時間は警報サーバーの規則に任せる（端末の表示も同じ期限で消す）。人のセッションは端末の host に 1 つで Editor と Runtime が共有し、一覧の窓と定義の作業タブに「ログイン中 〈名前〉」と「ログアウト」。別の人が押すときはログアウトしてから入る。最後の窓を閉じたときとアプリの終了でログアウト（§6.1） |
| Q4  | 鍵の置き場の規則を揃えるか（access-policy 未決 4）                           | 揃える: Windows の資格情報ストア、用途ごとのサービス名（`temp-scada-hub-read`・書く鍵・`temp-scada-server-terminal`・新しい `temp-scada-alarm-read`〔server が持つ〕）、アカウントは接続の id。人のトークンは保存しない                                                                               |
| Q5  | 証明書の固定の持ち方を揃えるか（access-policy 未決 5）                       | 揃えない。警報サーバーは指紋（別の PC のときだけ、server の 1 か所。scada-server の端末と同じ型 `CertificateFingerprint`）、Hub は今の PEM のまま                                                                                                                                                     |
| Q6  | 適用の revision                                                              | Project に持たせず、適用のたびに警報サーバーの今の版 + 1                                                                                                                                                                                                                                              |
| Q7  | 上下限の定義（上流は `unsupported`）                                         | bit の定義だけを送り、上下限は「警報サーバー未対応のため適用しません」と明示。上下限の小札は「警報サーバー未対応」                                                                                                                                                                                    |
| Q8  | 古い順の追いつき（`/events`）を使うか                                        | P6b の履歴の窓は `/history` で足りる。`/events` は server の部品と試験だけ作り、控え・帳票で使う                                                                                                                                                                                                      |
| Q9  | 暫定 Engine を起動するかを警報サーバーで確かめられないとき                   | 起動しないで「切替保留・判定状態未確認」（二重の判定を避ける側に倒す）。接続の設定が無ければ今のまま                                                                                                                                                                                                  |
| Q10 | Hub への書込みを人ごとにするか（access-policy 未決 2）                       | P6b では変えない（端末の鍵と自己申告の名前のまま）。認証の再開のときに決める                                                                                                                                                                                                                          |
| Q11 | 自己申告の名前と検証済みの名前を区別するか（access-policy 未決 3）           | 区別する。ACK の名前は警報サーバーが検証した名前、運転操作の記録の名前は自己申告のまま。運転操作の履歴に「自己申告」と出すのは認証の再開のとき                                                                                                                                                        |

## 10. 段の分け方

PR を小さく分ける。各段で契約の試験とブラウザの確かめを揃える。

| 段     | 内容                                                                                                                                                                                                             | 終わりの条件                                                                                                                                                                                                                                                                                                                                                                                                            |
| ------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P6b-0  | この設計書と未決の回答                                                                                                                                                                                           | §9 の回答を反映してマージ                                                                                                                                                                                                                                                                                                                                                                                               |
| P6b-1a | 警報サーバーのクライアント（scada-server から使う場所に置く）: 接続の設定・指紋の固定・読む鍵、`status`・`snapshot`・WebSocket の順序の規則、`history`・`events` の `gap`・`reset` の読み分け。RFC 8785 の hash  | 偽の警報サーバー（試験の中の axum）で順序・`resync`・1008・1013・`gap`・`reset` が通る。hash は上流の見本の値と一致                                                                                                                                                                                                                                                                                                     |
| P6b-1b | server の写しと端末への口（配信・履歴・status の中継）、`ServerClient` の 2 実装。写しの世代・遅い端末の取り直し・`hub_id` の照合・`alarm_key_invalid`・接続の id（転送の前の照合と `alarm_connection_changed`） | 契約の試験で、上流の順序の値と `instanceId`・写しの世代が届き、server の再起動・上流の `resync`・上流の `generation` の後戻りで端末が取り直す。溢れた端末が取り直す。`hub_id` 違いで配らない。古い接続の id の ACK・`PUT`・takeover が警報サーバーへ届かない。WebSocket の接続の成功と最初の snapshot の受信を分け、上流の ping も見て、変化が無いだけの正常と、無応答で古い写ししか無い状態を区別する（#541 オーナー） |
| P6b-2  | 通常 Runtime の表示: server の設定の画面（接続の設定・読む鍵・「警報の元」。§3.4）、一覧・小札・帯・ブザー・履歴の窓を写しへ。評価不能・理由の 2 段・切替の保留の表示                                            | 偽の feed での e2e と単体の試験。`provisional` の動きは変わらない。P6b-4 までは `alarmServer` にしても ACK・適用ができないので開発用。取り直し（lagged）の後は鳴らさず、見逃した短い `noneWithSound` は履歴で確かめられ、次の発報は両方の端末で 1 回だけ鳴る（#543 オーナー）                                                                                                                                           |
| P6b-3  | ログインの小窓・人のセッション・ログインと ACK の中継（401・403 の符号の読み分け、再送しない、トークンをログに出さない、ログインの表示の期限）                                                                   | 偽の警報サーバーで、401 の後に ACK が自動で送られない・配信が止まらない・server のログにトークンが無い                                                                                                                                                                                                                                                                                                                  |
| P6b-4  | 定義の適用（確かめ・差分・`PUT`・412・`takeover`・上下限の扱い）                                                                                                                                                 | 偽の警報サーバーで §4 の応答の表の各経路と応答が来ないとき。上流の `problems.index` は送った列の番号なので、上下限を除く前の Project の行に戻して出す（#540 オーナー）。`provisional` では断る                                                                                                                                                                                                                          |
| P6b-5  | 暫定 Engine を起動しない条件と切替の表示（§7）                                                                                                                                                                   | 適用済みの版があると暫定 Engine が起動しない、確かめられないと保留の表示、止めた後の未確認で切替を断る、③ の失敗の戻り先                                                                                                                                                                                                                                                                                                |
| P6b-6  | 試験機での受入（§8）                                                                                                                                                                                             | 記録を `docs/project/` に残す                                                                                                                                                                                                                                                                                                                                                                                           |
