# 警報の文言の翻訳（#607 L5）

状態: **設計（2026-12-23）。未実装。** [多言語対応の設計](project-localization.md) §4 の「警報の適用版と履歴」を、実装できる形まで決める。警報サーバーとの接続・適用・写しの前提は [警報サーバーとのつなぎ方](alarm-server-connection.md) による。

## 1. 決めたこと

| #   | 決めること                   | 決定                                                                                                                        |
| --- | ---------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| T1  | 訳の置き場（編集）           | Project の警報の定義と限界の行に、原文の隣の `nameTranslations`・`messageTranslations` として持つ                           |
| T2  | 警報サーバーへ送るか         | **送らない**。送る列と hash から訳を除く。訳だけを直しても hash は変わらず、警報の判定・発報回・ACK・上流の履歴に影響しない |
| T3  | 訳の置き場（運転）           | scada-server の profile の `alarm-translations.json` に、適用済みの 1 件だけを持つ                                          |
| T4  | どの訳を使うか               | Hub ID と適用済み定義（Project ID・revision・hash）が、今の写しと全部一致するときだけ使う。違えば原文                       |
| T5  | 接続 ID                      | 適用の前提の照合に使い、**表示の照合には使わない**（§3.3）                                                                  |
| T6  | 誰が適用できるか             | 定義の適用と同じ `alarm.define`。保存の直前に警報サーバーへ権限を問い合わせる（§4.2）                                       |
| T7  | 同時の適用                   | 画面が見た訳の版の ID を添え、今の版と違えば断る。上書きしない                                                              |
| T8  | デスクトップの端末への配り方 | 写しの状態に版の ID だけを載せ、本文は別の口で取る。写しの世代を進めない                                                    |
| T9  | 履歴                         | 原文のまま。言語を切り替えても、訳を直しても変わらない                                                                      |
| T10 | 暫定 Engine                  | 別の保存先を作らず、適用済みの定義の文書に入っている訳を使う（§6）                                                          |

T5 は、多言語対応の設計の「接続 ID を束縛し、接続の切替で原文へ戻す」を改める（2026-12-23 ユーザー決定）。ほかは同じ設計を具体にしたもの。

## 2. Project の形式

```json
{
  "id": "…",
  "name": "ポンプ故障",
  "nameTranslations": { "en": "Pump fault" },
  "message": "1号ポンプが故障しました",
  "messageTranslations": { "en": "Pump 1 has failed" },
  "enabled": true,
  "severity": "high",
  "source": { "kind": "bit", "tag": "P1_FAULT", "activeWhen": true }
}
```

- `nameTranslations` は警報の定義に、`messageTranslations` は bit の定義と上下限の各限界（`limits.hh` など）に置く。上下限の定義の直下の `messageTranslations` は、`message` と同じく受け付けない。
- 値の制約は原文と同じ（名前は 100 文字、メッセージは 200 文字、改行・前後の空白は不可）。空の map、空文字、Project の言語一覧に無い言語、既定言語のキーは断る。`messageTranslations` は `message` があるときだけ置ける。
- 保存版は `0.38.0`。`0.37.0` では訳を受け付けない（画面名の訳と同じ）。リリース前なので、保存版は新しく分けない。
- 名前の重複の検査は原文だけで行う。訳の重複は断らず、編集画面で注意を出す。
- `enabled: false` の定義と、警報サーバーが受けない上下限の定義の訳も Project には保存する。
- 言語の削除・複写・貼付け・Undo は、画面名・図形の文言と同じ経路に載せる。

### 送る列と hash

`scada_server::alarm_sending_list` は、`ackOnSilence` と同じく `nameTranslations`・`messageTranslations` を除いてから hash を計算する。上流は知らない欄を受けない可能性があり、訳だけの変更で hash が変われば revision が進んでしまうため。**訳を Project に保存できるようにする変更と、この除去は同じ PR に入れる**。

## 3. 適用済みの訳

### 3.1 訳の列

保存済みの Project から host（Rust）が作る。webview が送った文言は使わない。

- 対象は送る列に入った定義だけ。キーは写しの condition の `id`。
- 値は言語ごとの `{ name?, message? }`。`message` が未設定の定義では、名前の訳があればそれを `message` にも入れる（原文の補完規則と同じ）。
- 訳が 1 つも無い定義は入れない。
- 照合値 `textsHash` は、この列を定義の hash と同じ RFC 8785 の実装で正規化した SHA-256。

作る関数は `scada-model` の `alarms.rs` に 1 つだけ置き、暫定 Engine（§6）と共用する。

### 3.2 保存形式

`alarm-translations.json`（profile の直下）:

```json
{
  "version": 1,
  "serviceId": "…",
  "applied": {
    "id": "…",
    "hubId": "…",
    "definitions": { "projectId": "…", "revision": 7, "hash": "…" },
    "source": { "projectRevision": 42, "fileHash": "…" },
    "connectionId": "…",
    "textsHash": "…",
    "texts": {
      "<condition id>": {
        "en": { "name": "Pump fault", "message": "Pump 1 has failed" }
      }
    },
    "appliedAtMs": 0
  }
}
```

- `id` は適用のたびに作る UUID。連番にしないのは、ファイルが失われた後に同じ番号が別の内容を指すのを避けるため。
- `definitions.revision` は警報サーバーの適用の revision、`source.projectRevision` は訳を取り出した Project の revision。別の値なので分けて持つ。
- `source`・`connectionId`・`appliedAtMs` は調べるための記録で、表示の可否には使わない。
- 書込みは `person_locale.rs` と同じ `write_atomically`。1 つのファイルの置き換えなので、訳と版の ID が食い違うことは無い。
- 保存前に、件数（1,000 件）、欄ごとの文字数、言語（`ja`・`en`）、`textsHash` を検査する。ファイルは 4 MiB まで。超えるときは断り、前の版を残す。
- ファイルが壊れている・知らない `version`・別の `serviceId` のときは、起動を止めず、訳なし（原文表示）で動く。Editor には「適用済みの訳を読めません」と出し、適用し直すと置き換える。個人の言語設定と違って置き換えを許すのは、Project から作り直せるため。
- 前の版の履歴は持たない。戻すときは、前の Project から適用し直す。

### 3.3 照合

次が全部一致するときだけ訳を使う。

1. `hubId` と、写しの `hubId`（既存の `same_hub_id`）
2. `definitions` の `projectId`・`revision`・`hash` と、写しの `applied`

接続 ID を条件に入れないのは、接続 ID が設定を保存し直すたびに変わり、読む鍵を更新しただけで訳が消えるため。hash は警報の id・名前・メッセージを含む定義の全体から作るので、一致すれば、別の警報サーバーに替わっていても同じ原文に対する訳になる。

表示は欄ごとに決める。

- 名前: 訳の `name`、無ければ原文の名前、無ければ警報の id。
- メッセージ: 原文が空なら空のまま。原文があれば訳の `message`、無ければ原文。
- 重大度・限界の記号・時刻・状態は訳の対象にしない（状態名などアプリの固定文言は辞書で切り替える）。

## 4. 適用

### 4.1 比較

`server_alarm_definitions_status` の応答に `translations` を足す。

| `translations.comparison` | 意味                                                      | 画面                                       |
| ------------------------- | --------------------------------------------------------- | ------------------------------------------ |
| `same`                    | 照合が成り立ち `textsHash` も同じ。または、双方に訳が無い | 「適用済みと同じ」                         |
| `differs`                 | 定義は同じで訳が違う（追加・変更・全部の削除）            | 「翻訳の変更あり」と「翻訳を適用」         |
| `withDefinitions`         | 定義も違う・未適用・別の Project                          | 定義の適用のときに訳も適用する、と案内する |
| `unreadable`              | 適用済みの訳のファイルを読めない                          | 理由と「翻訳を適用」                       |

応答には、今の版の `id`、これから適用する `textsHash`、訳の件数も入れる。定義と訳の両方が `same` のときだけ「適用済み」と出す。

### 4.2 訳だけの適用

新しい命令 `server_alarm_translations_apply` は Editor だけで使える。引数は `fileId`・`projectId`・`hash`（定義）・`textsHash`・`connectionId`・`hubId`・適用済み定義の版（`revision`・`hash`）・`basis`（画面が見た訳の版の `id`、無しは `null`、読めないは `unreadable`）・`generation`（警報のセッション）。

host と server は次の順で確かめ、1 つでも合わなければ**何も保存しない**。

1. host: 保存済みの Project を読み直し、Project ID・定義の hash・`textsHash` が画面の確認と同じ（違えば `projectChanged`）。
2. host: 画面が見た警報のセッションで、`alarm.define` を持つ（`for_define`）。
3. server: 警報の元が警報サーバーで、接続 ID が今のもの。Hub ID が中継中の Hub と同じ。
4. server: そのトークンで `GET /api/auth/identity` を読み、`alarm.define` が**今も**ある。401 は `alarm_session_expired`、権限が無ければ `alarm_permission_denied`。届かなければ保存しない。
5. server: `GET /api/v1/definitions/{hubId}` を読み、適用済みの Project ID・revision・hash が要求と同じ（違えば `alarm_definitions_changed`）。
6. server: 設定のロックの中で接続 ID と Hub ID をもう一度照合し、`basis` が今の版と同じ（違えば `alarm_translations_changed`）。ロックを持ったまま書き込み、版の ID を知らせる。

4 が要るのは、訳だけの適用では警報サーバーへの PUT が無く、権限を外された人や切れたセッションを上流が断る機会が無いため。5 と 6 の間に別の適用が入っても、訳は確かめた版に結び付いているので、新しい定義には使われず原文になる。

`textsHash` が今の版と同じで照合も成り立つときは、保存せず `unchanged` を返す。訳を全部消したときは、空の `texts` を新しい版として保存する。

警報サーバーへの PUT、Engine の停止・再設定、ACK、ブザーの操作は行わない。

### 4.3 定義と一緒の適用

「警報サーバーへ適用」と引き継ぎは、利用者の 1 回の操作で定義、訳の順に行う。

1. 既存の PUT・takeover を 1 回だけ送る。
2. 結果が適用済みと確かめられたとき（200、または応答なしの後の `GET` で一致）だけ、その版に結び付けて §4.2 の 3〜6 を行う。応答の適用済み定義が送った hash と同じことも確かめる。
3. 結果に `translations`（`applied`・`unchanged`・`failed` と理由）を足す。

訳だけ失敗したときは、定義の適用を成功として出し、「翻訳は適用できていません。警報は原文で表示します」と「翻訳を適用」を出す。自動では送り直さない。定義の適用が失敗・不明なら訳は触らず、前の版と前の訳が引き続き一致する。

既存の適用と引き継ぎの命令にも `textsHash` と `basis` を足し、画面で確認した訳だけを適用する。定義が既に適用済みだったとき（`alreadyApplied`）は PUT を送らず、訳だけを続ける。`basis` は、画面が見た版のまま使う。定義の適用の間に別の窓が訳を適用していれば `failed` になる。

### 4.4 口

書込みは定義の適用と同じく in-proc（`InProcessClient`）だけに置き、LAN・ブラウザの口には出さない。読取りだけを配る。

## 5. 配信と表示

### 5.1 デスクトップの端末

- `MirrorStatus` に `alarmTexts: { id } | null`（`serde(default)`）を足す。適用のたびに状態を配り直し、写しの世代は進めない。`provisionalGate` の変更と同じ扱い。
- 本文は新しい口 `GET /api/v1/alarms/texts`（端末の鍵が要る）で取る。応答は `{ id, hubId, definitions, texts }`。人の情報、`source`、`connectionId` は載せない。埋め込みの端末は同じ形を in-proc で取る。
- 端末は知らされた `id` を持っていなければ 1 回取り、メモリにだけ持つ。取り直しは 5 秒から倍々で 30 秒まで。取れるまで、および失敗の間は原文を出し、警報の一覧・ブザー・ACK は止めない。
- 応答の `id` が知らされたものと違うときも、§3.3 の照合が成り立てば使ってよい。待っている間に別の接続先へ替わった応答は捨てる。

本文を状態に載せないのは、状態が接続の変化のたびに配られ、訳が最大で 1 MB 程度になるため。新しい写しとして配らないのは、世代が進むと端末が取り直しになり、`changedWhileUnavailable` の印と一度鳴らしの扱いに影響するため。古い端末は知らない欄を読み飛ばし、古い server では欄が無いので、どちらも原文表示になる。

### 5.2 ブラウザ運転端末

- server が標本を作るとき（`http/browser/samples.rs`）に §3.3 の照合を行い、一致した訳だけを `alarmDisplay` の condition と `overview` の行に `texts`（言語ごとの `{ name?, message? }`）として添える。原文の `name`・`message` はそのまま残す。
- 標本には既に全 condition の原文が入っていて差分で配るので、別の口は作らない。端末ごとの言語の選択は画面で行い、server は言語を受け取らない。

### 5.3 画面

- `AlarmSnapshot.applied` の `displays` は**原文のまま**にし、訳は `texts` として別に持つ。履歴の行（`alarmHistoryRow`）が今の `displays` から名前を引くため、`displays` を訳で置き換えると履歴が書き換わって見える。
- 「現在」の一覧と帯だけが、言語を受け取る純関数 1 つを通して訳を選ぶ。言語は `appLanguage` で、埋め込みは呼出し側の指定。
- ACK の要求は警報の id・発報回・再発報回だけで、訳を使わない。選択や ACK の結果の対象も id で持ち、言語を切り替えても選択が外れない。
- 並び順は変えない。一覧の並びに名前は使っていない。
- 訳した文には `lang` を付ける。長い英語で折り返す・省略するときは、全文を title と読み上げで出す。

### 5.4 履歴

履歴の窓とブラウザの ACK 履歴は今と同じ規則で、原文を出す。警報サーバーの履歴の行には警報名が無いので、窓は適用中の定義と同じ Project の行を今の原文の名前で引き、ブラウザは revision も同じ行だけを引く（暫定 Engine の行は記録された名前）。この規則は L5 では変えない。運転の言語が原文の言語と違うときは「履歴の警報名は原文で表示します」と案内する。履歴の訳は L6 で、上流が適用版ごとの訳を保存できるようになってから扱う。

## 6. 暫定 Engine

- 適用済みの定義の文書（`AppliedDefinitions.definitions`）は保存した JSON をそのまま持つので、訳も入る。適用の記録の置き換えは既存の 1 つのトランザクションで済み、`alarm-translations.json` は使わない。
- 訳は文書から §3.1 の関数で取り出し、`displays` と別に snapshot へ載せる。**`ConditionDisplay` には足さない**。イベントに書き込まれ、履歴の内容が変わるため。
- 上下限は `<id>:<限界>` ごとに持つ。メッセージが未設定なら「名前の訳 + 限界の記号」を使う。
- `compare_with_applied` と未適用の表示の変更（`pendingDisplayChanges`）の比較に訳を足す。評価の hash には入れない。訳だけの適用は既存の適用の操作で行い、発報中の回と ACK を保つ。
- 適用の権限と画面は今のまま。

## 7. 受入

契約の試験:

- 共通 fixture: 訳の受理・拒否（言語一覧に無い、既定言語、空、長すぎ、`message` なし、上下限の直下、`0.37.0`）を Rust と TypeScript の両方で。
- 訳だけ違う 2 つの Project で、送る列と hash が一致し、`textsHash` だけが違う。
- 保存: 書込みの失敗で前の版が残る。壊れたファイル・知らない版・別の service は原文で動き、適用し直すと直る。
- 照合: Hub・Project・revision・hash のどれか 1 つでも違えば原文。接続 ID だけの違いでは訳が残る。
- 認可: `alarm.define` なし、ログイン後に権限を外された、セッション切れ、identity に届かない、Runtime モードからの呼出しは、どれも保存されない。LAN とブラウザの口に書込みが無い。
- 競合: 2 つの窓が同じ版を見て適用したとき、後の方が断られる。identity・`GET` の応答待ちの間の接続の切替・定義の適用・訳の適用。定義の適用は成功し訳だけ失敗したときの表示と、やり直し。
- 配信: 訳の適用で写しの世代が変わらない。止めたブザーが鳴り直さない。取得の遅れ・失敗・順序の逆転。新旧の端末と server の組合せ。

通しの試験（外部警報サーバーの試験用 server を含む）:

- 発報中で未確認の警報の英訳だけを直す。適用前・失敗時・成功後の表示を、日本語の端末と英語の端末（デスクトップの共有端末とブラウザ運転端末）で比べる。
- 適用の前後で、警報サーバーが受けた PUT の数、適用の revision・hash、発報回、ACK の状態、履歴の件数と内容が変わらない。
- 英語の表示のまま ACK し、送った id と履歴の記録が日本語のときと同じ。
- 上流の警報サーバー本体と 2 台の実 PC での確認は、機材がそろったときに行う。それまでは未確認と記録する。

## 8. 段の分け方

| 段    | 中身                                                                           | 主な場所                                                                          |
| ----- | ------------------------------------------------------------------------------ | --------------------------------------------------------------------------------- |
| L5a   | Project の形式と検査、送る列からの除去、警報の設定画面での入力、言語の削除など | `scada-model`、`alarm_server/sending.rs`、`designer/AlarmSettings.svelte`         |
| L5b-1 | 訳の列、保存、比較、訳だけの適用と定義と一緒の適用、Editor の画面              | `scada-server`、`server_alarm_apply.rs`、`AlarmServerApplySection.svelte`         |
| L5b-2 | デスクトップへの配信と、「現在」の一覧と帯の表示                               | `alarm_server/mirror.rs`、`http.rs`、`server-alarm-feed.ts`、`alarm-list.ts` ほか |
| L5b-3 | ブラウザ運転端末の表示                                                         | `http/browser/`、`browser-alarms.ts`                                              |
| L5c   | 暫定 Engine の表示と未適用の比較                                               | `scada-host/src/alarm_project.rs`、`alarm_service.rs`                             |

L5a の後は、訳を入力できるが運転には出ない。Editor の警報の設定画面に、運転の表示は次の段からと案内を出し、L5b-2 で外す。
