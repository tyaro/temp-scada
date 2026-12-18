# 図形の上の文字と単独の文字を、タグの真偽・状態で文言と色ごと替える（#598）

作成: 2026-12-18（日本時間）。状態: **提案（2026-12-18）。未実装**。Issue #598 の「決めること」のうち、文言も替えること・載せ方を両方持つことは 2026-12-18 にオーナーが決めた（下の「決まったこと」）。残りは下の「決めること」で推奨を挙げ、オーナーの選択を待つ。

## 問題と目的

フロー図の工程の箱の文字（「停止」「運転中」「異常」など）を、タグの真偽や状態（STATUS、整数の値）で**文言ごと**替え、**文字色**も替えたい。

- 図形の中の文字（#305 の `label`）は、文言も色（`label.color`）も固定。#343 で塗りは bit のタグで替わるようになったが、文字色は固定のまま（#305 の決定 5、[#343 の決めたこと 4](shape-bit-color.md#決めたこと2026-12-03)）。
- 図枠を持たせたくない文字列もあるので、図形の中の文字とは別に、画面直下の単独の Text でも同じことをしたい。
- 両者で、文言と色の状態の表は同じ形・同じ編集欄にする。

## 今あるもの（実装済み）

grep で確かめた範囲。この設計はこれらを使い回し、足りない所だけを足す。

| 仕組み                                    | 置き場所                                                                         | 文言           | 色                       | 状態（整数）           | 設計                                               |
| ----------------------------------------- | -------------------------------------------------------------------------------- | -------------- | ------------------------ | ---------------------- | -------------------------------------------------- |
| 画面直下の Text の `boolDisplay`（A6-2）  | タグを結合した Text（`$defs/textBoolDisplay`）                                   | 真・偽で替わる | 真・偽・取得不能         | 無い                   | [screen-bool-display.md](screen-bool-display.md)   |
| 表のセルの `boolDisplay`・`stateTarget`   | 画面の表のセル（同じ `$defs/textBoolDisplay`、編集は `BoolDisplayFields`）       | 真・偽で替わる | 文字か塗り               | 無い                   | [table.md](table.md#状態の小表issue-303)           |
| Symbol 定義の中の Text の `stateColors`   | slot を結合した Text。文言と色は機器種別の slot の `boolDisplay`・`stateDisplay` | slot の定義    | slot の定義・取得不能    | ある（`stateDisplay`） | [bool-text-colors.md](bool-text-colors.md)         |
| 図形・線の `binding`＋`boolColor`（#343） | 画面直下の矩形・楕円・多角形・Polyline                                           | ―              | 塗り・線（文字色は固定） | 無い                   | [shape-bit-color.md](shape-bit-color.md)           |
| 点滅（#310）                              | 状態の行（`$defs/slotStateLabel`）の `blink`・`blinkColor`                       | ―              | 点滅                     | ―                      | [bool-text-colors.md](bool-text-colors.md#点滅310) |

つまり、**単独の Text の真偽（bit）は、今の `binding`＋`boolDisplay` ですでに文言と色が替わる**。足りないのは次の 3 つ。

1. 図形の中の文字（`label`）の文言と色を、タグで替えること。
2. 画面直下で、状態（整数の値ごと）の表で文言と色を替えること（Text・図形の中の文字の両方）。画面直下の多値は、A6 では「機器を介して使う」として対象外にしていた（[screen-bool-display.md の対象外](screen-bool-display.md#対象外)）。この設計はその対象外を外す提案を含む。
3. 両者で同じ形・同じ編集欄にすること（今の Text の「bool の表示」の欄を、状態の表にも広げて図形の中の文字でも使う）。

## 決まったこと（オーナー 2026-12-18）

| #   | 項目       | 決定                                                                           |
| --- | ---------- | ------------------------------------------------------------------------------ |
| 1   | 替えるもの | 文言と文字色の両方を、真偽・状態で替える                                       |
| 2   | 載せ方     | 両方持つ: 図形の中の文字（`label`）と、図枠なしの単独の固定の Text（画面直下） |
| 3   | 表の形     | 両者で状態の表は同じ形・同じ編集欄                                             |
| 4   | タグ       | 単独の Text は自分でタグを持つ（今の Text の `binding`）                       |

## 決めること（オーナーに選んでもらう）

### D1. 図形の中の文字のタグ

| 案  | 内容                                                                                                  | 良い点                                                                       | 悪い点                                                                                                                                                         |
| --- | ----------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A   | 図形のタグ（#343 の `shape.binding`）に従う。文字はタグを持たない                                     | タグが 1 つで、参照・置換も今のまま                                          | #343 の `binding` と `boolColor` は両方あるか両方ないかなので、文字だけ替えたい箱にも塗りの色が要る。塗りは bit だけなので、状態（整数）のタグを文字に使えない |
| B   | 文字が自分のタグ `label.binding` を持つ。Inspector に「図形と同じタグ」の操作を置き、図形のタグを写す | 塗りは bit・文字は STATUS のように別のタグにできる。図形の塗りと独立に外せる | 参照の一覧・置換・読取の抽出に 1 か所足す                                                                                                                      |
| C   | `label.binding` は任意で、無ければ図形のタグに従う                                                    | 同じタグなら 1 回の指定で済む                                                | 図形のタグを外すと文字の見え方も黙って変わる。暗黙の参照が置換・参照の一覧の説明を難しくする                                                                   |

**推奨: B。** Issue の例（「停止」→「運転中」→「異常」）は 3 状態で、bit 1 つの塗り（#343）とは別のタグになりやすい。明示の参照にして、参照の一覧・置換の説明を単純に保つ。

### D2. 共有の Symbol の中の固定の Text・図形の中の文字

| 案  | 内容                                                                                      | 理由                                                                                                                        |
| --- | ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| A   | 対象に入れない（画面直下だけ）                                                            | Symbol の中は、slot を結合した Text が機器種別の `stateDisplay` の文言と色ですでに替わる。#343 も Symbol 定義の中を拒否した |
| B   | Symbol 定義の中の `label` に `slotBinding` を許し、文言と色は機器種別の slot の定義に従う | 箱の中の文字を slot で替えられる。ただし `label` に slot の参照の保護・使用箇所の一覧を足す必要がある                       |
| C   | Symbol 定義の中で、定義ごとの文言と色の表を持つ                                           | 状態の定義が機器種別と Symbol の 2 か所に分かれ、「状態の定義は機器種別の slot に従う」方針と合わない                       |

**推奨: A。** 今の slot の Text で足りる。B は必要が出たら別 Issue にする。

### D3. 取得不能のときの文言と色、止める場面

| 案  | 取得不能の文言                                                                                                                           | 理由                                                                                                                    |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| A   | 今の `boolDisplay` と同じく、理由の文字（「-- · 未接続」「-- · 型不一致」など）と `unknownColor`。読取の無い所（編集画面・縮小図）も同じ | 今の Text・表のセルと同じ。色だけに頼らない                                                                             |
| B   | 元の文言（`label.text`・Text の `text`）を `unknownColor` で出し、理由は `<title>` と #343 の「!」の印                                   | 箱の名前が残る。ただし実行中に「元の文言」が正常の文言に見え、取得不能が色と小さな印だけになる                          |
| C   | 実行中は A、読取の無い所（編集画面・Symbol の縮小図・Inspector の見本）は元の文言を `unknownColor` で出す                                | 実行中は A の分かりやすさ。50〜80 個の箱を並べる編集画面で、全部が「-- · 未接続」になって箱を見分けられない問題を避ける |

**推奨: C。** 編集中に箱の名前が見えないと配置の作業ができない。実行中は今の Text・表と同じ見え方にそろえる。C は今の Text の `boolDisplay` の編集画面の見え方も変える（同じ関数を通すため）。リリース前なので変えてよいが、変えるかはオーナーに確かめる。

止める場面は #310・#343 にそろえる（新しい規則は作らない）。

| 場面                         | 見え方                                                                   |
| ---------------------------- | ------------------------------------------------------------------------ |
| 運転表示・表示プレビュー     | 状態の文言と色。点滅する                                                 |
| 編集画面（本体・ミニマップ） | 点滅を止めて点灯側の色、`#f59e0b` の破線の枠の印（#310）。文言は D3 の案 |
| 動きを減らす設定             | 点滅を止めて点灯側、同じ枠の印（#310）                                   |
| 印刷                         | 点灯側で止め、印は出さない（#310）                                       |
| 取得不能                     | 点滅しない（#310）。図形の塗りの取得不能の破線の印は #343 のまま         |

### D4. 点滅

| 案  | 内容                                                                                       |
| --- | ------------------------------------------------------------------------------------------ |
| A   | 状態の行（`$defs/slotStateLabel`）の `blink`・`blinkColor` をそのまま持つ（#310 と同じ形） |
| B   | 点滅は入れない（色と文言だけ）                                                             |

**推奨: A。** 行の型を使い回すので、評価（`evaluateSlotState`）・描画（`stateBlink`）・編集欄（`BoolDisplayFields` の点滅の欄）をそのまま使える。新しく作るものが無い。

### D5. 今の「値を出す Text」の `boolDisplay` との関係

| 案  | 内容                                                                                                                                                                     | 理由                                                                                                                  |
| --- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------- |
| A   | 型を使い回す。真偽は今の `$defs/textBoolDisplay`、状態は新しい `$defs/textStateDisplay`。Text は今の `boolDisplay` に `stateDisplay` を足し、`label` にも同じ 2 つを足す | 単独の Text の真偽はすでに今の仕組みで動く。表のセル・Text・図形の中の文字で同じ型・同じ編集欄になる                  |
| B   | 固定の文字用に別の欄（例: `stateText`）を作り、値を出す Text の `boolDisplay` とは分ける                                                                                 | 「値を出す Text」と「固定の文言の Text」を保存の形で分けられるが、同じ見え方の 2 つの形ができ、片方への移し替えが要る |

**推奨: A。** 「値を出す Text に bool の表示を付ける」ことと「固定の文言を bit で替える」ことは、保存の形も見え方も同じ。Inspector では区別を見出しで見せる: タグを結合した Text の「表示」の選択を「値（書式）／真偽で文言と色／状態で文言と色」の 3 つにする（今の「数値の書式」と「bool の表示」の排他を 1 つの選択にまとめる）。図形の中の文字は「値」を持たないので「使わない／真偽／状態」。

### D6. 状態（STATUS、整数の値ごと）の表の形と真偽との切替

| 案  | 内容                                                                                                                                                                            |
| --- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A   | 機器種別の `$defs/slotStateDisplay`（`source`・`rows`・`otherwise`）と同じ形に `unknownColor` を足した `$defs/textStateDisplay`。`boolDisplay` と `stateDisplay` はどちらか一方 |
| B   | 真偽も状態の表の 1 つの形（`match: 0／1`）にまとめる                                                                                                                            |
| C   | 画面直下では状態を扱わず、機器を介す（A6 の対象外のまま）                                                                                                                       |

**推奨: A。** 行と `otherwise` の型、`source: "value" | "bits"`、行の上限（64）、行の検査（`slot-display-edit.ts` の `labelProblem`）、評価（`evaluateSlotState` の state の規則）を使い回せる。B は bit のタグ（bool で読む）と整数のタグで型の規則が分かれ、今の `boolDisplay` を作り直すことになる。C ではフロー図の工程の箱 1 つのために機器と Symbol を作ることになり、#343 の「タグを選ぶだけ」の手数と合わない。A を選ぶと A6 の対象外「画面直下の多値（ワード）の表示」を外すので、[screen-bool-display.md](screen-bool-display.md#対象外) も直す。

真偽か状態かは、タグの型では自動で決めない（タグ一覧の無い Project もあるため）。Inspector の選択で決め、合わないタグの型は実行中に「-- · 型不一致」と `unknownColor`（今の `boolDisplay` の数値のタグと同じ）。

## 保存の形（推奨の案で書く）

図形の中の文字（矩形・楕円・多角形の `label`）:

```json
{
  "type": "rectangle",
  "paint": {
    "fill": {
      "enabled": true,
      "paint": { "type": "solid", "color": "#334155", "alpha": 1 }
    },
    "stroke": null
  },
  "label": {
    "text": "加熱",
    "style": {
      "fontSize": 16,
      "fontWeight": "normal",
      "align": "center",
      "wrap": "word"
    },
    "color": "#ffffff",
    "binding": { "externalName": "conn.group.heat_status" },
    "stateDisplay": {
      "source": "value",
      "rows": [
        { "match": 0, "text": "停止", "color": "#cbd5e1" },
        { "match": 1, "text": "運転中", "color": "#4ade80" },
        {
          "match": 2,
          "text": "異常",
          "color": "#f87171",
          "blink": true,
          "blinkColor": "#fde047"
        }
      ],
      "otherwise": { "text": "不明", "color": "#fbbf24" },
      "unknownColor": "#d97706"
    }
  }
}
```

単独の Text（画面直下。真偽は今の形のまま、状態は新しい `stateDisplay`）:

```json
{
  "type": "text",
  "text": "ポンプ1",
  "binding": { "externalName": "conn.group.pump1_status" },
  "stateDisplay": {
    "source": "value",
    "rows": [
      { "match": 0, "text": "停止", "color": "#64748b" },
      { "match": 1, "text": "運転", "color": "#16a34a" }
    ],
    "otherwise": { "text": "異常", "color": "#dc2626", "blink": true },
    "unknownColor": "#d97706"
  }
}
```

- 新しい `$defs/textStateDisplay`: `slotStateDisplay` の `source`・`rows`・`otherwise`（行の形・`bits` のときの `match` の範囲・`blink` の規則を含めて同じ）と `unknownColor`（`#RRGGBB`）。`additionalProperties: false` を保つため、`allOf` で `slotStateDisplay` を参照せず、各項目を `$ref` で並べる（`slotStateDisplay` の行の書き方と同じ）。
- `label` に任意の `binding`（`$defs/tagBinding`）・`boolDisplay`（`$defs/textBoolDisplay`）・`stateDisplay`（`$defs/textStateDisplay`）を足す。`binding` と「`boolDisplay` か `stateDisplay` のどちらか」は両方あるか両方ないか。`boolDisplay` と `stateDisplay` は同時に持てない。`label.text`・`label.color` は今のまま必須（D3 の C で読取の無い所に出す文言、表示を外したときの文言と色）。
- Text に任意の `stateDisplay` を足す。条件は今の `boolDisplay` と同じ（`binding` が要る、`format`・`slotBinding`・`stateColors`・`equipmentProperty`・`alarmColor` と同時に持てない）に、`boolDisplay` との排他を足す。
- 画面の直下の配置だけ。Symbol 定義の中の `label` の `binding`・表示と、Symbol 定義の中の Text の `stateDisplay` は、TS・Rust の検査で理由つきで拒否する（D2 の A）。
- 保存の検査で、`unknownColor` が真・偽の色（状態なら行と `otherwise` の色）と同じなら拒否するかは #343 にそろえて拒否する（大文字小文字を区別しない）。ただし今の Text の `boolDisplay` はこの検査を持たないので、同じ検査を足すかは S1 で決める（足すと既存のサンプルの見直しが要るかを grep で確かめる）。
- schemaVersion は 0.37.0 のまま（任意の項目の追加。リリース前の Project は後方互換を保証しない、AGENTS.md 2026-10-18）。旧形式の読込・移行は作らない。現行形式の TS 型（`project.ts` の `ShapeLabel`・Text の shape）・Rust（`scada-model`）・schema・サンプル・検査をそろえる。
- 共通の契約ケースは新しい `examples/state-text-cases.json`（TS・Rust の両方で通す）。受理: 文字の真偽・状態、Text の状態、`bits` の状態、点滅の行。拒否: `binding` だけ・表示だけ、`boolDisplay` と `stateDisplay` の両方、Text の `format` との同時、Symbol 定義の中、行の `match` の重複（機器種別の `stateDisplay` と同じ検査）、`blinkColor` だけ。

## 読取

- Rust の `Project::text_bindings` に `label.binding` を足す（画面直下の Text・図形の `binding`・表のセルと同じ経路で購読に入る）。
- TS の `shapeTagBindings`（`shape-bindings.ts`）に `label.binding` を足す。参照の一覧（`binding-references.ts`）・タグの置換（`binding-replacement.ts`）・レイヤー検索・貼り付けがこれを通る。図形の `binding` と `label.binding` が同じタグなら、参照の一覧では 2 件（「塗り」「文字」）に分けて出す。
- 状態の表示には、画面直下の Text の数値の読取（`NumericReading` の `numericValue`）をそのまま使う。真偽は今の `boolValue`（A6-1）。

## 描画

解決の順（Text・図形の中の文字で同じ）:

1. 表示（`boolDisplay`／`stateDisplay`）が無ければ、今のまま（Text は値か固定の文字、`label` は `label.text` と `label.color`）。
2. 読取の無い所（編集画面・Symbol の縮小図・Inspector の見本）: D3 の C なら元の文言と `unknownColor`。
3. 真偽は今の `presentScreenBool`。状態は新しい `presentScreenState`（`screen-bool-display.ts` に置く。`evaluateSlotState` を state の slot として使い、`NumericReading` を state の `SlotPresentation` に変える。整数でない値・bool の値は「-- · 型不一致」）。どちらも `{ text, color, blink }` を返す。
4. 文字色は表示の色。配置の単色・`label.color`・`stateColor` の追従より優先する（今の Text の `boolDisplay` と同じ）。`alarmColor` とは同時に持てない。

- 文言の折返しと省略: 解決した文言を、今の文字の計測（`fitStaticLines`、`label` は文字の領域、Text は枠）にそのまま通す。行の `text` の改行は `normalizeTextNewlines` で正規化して保存し、複数行を許す（`label.text` と同じ）。省略したときの全文の `<title>` は、解決した文言の全文にする。
- 文字の自動の色（#305 L2・#343 の「編集」の既定の文字色）との関係: 表示を持つ文字の色は行が決めるので、自動の色は表示を外したときの `label.color` の既定にだけ使う。Inspector の見本で、各行の文字色を塗りの色（#343 の真・偽・取得不能の塗りがあればそのすべて）の上に置いて見せ、コントラスト比が低い組（4.5 未満）に注記を出す（保存は拒否しない）。
- 取得不能の印: 図形の塗りの破線の印と「!」は #343 のまま（塗りの `binding` の取得不能だけ）。文字の取得不能は、理由の文字（D3）と配置の `<title>` の「取得不能: 理由」で示す。塗りと文字の両方が取得不能なら `<title>` に 2 行で並べる。
- 点滅は `stateBlink` を文字の `fill` に付ける（今の Text と同じ）。
- 通す画面は `label`・Text と同じ（`Primitive.svelte`）: 主画面・表示プレビュー・運転表示・小窓・埋め込み・ミニマップ。
- 反転・回転は #305 のまま（文言が替わっても読める向き）。

## 編集

- 共有の欄の部品: 今の `BoolDisplayFields.svelte`（真・偽の文言・色・点滅と取得不能の色）に、状態の表の欄（行の追加・削除・並べ替え、`match`・文言・色・点滅、該当なし、`source`）を足した部品を作る。状態の表の行の欄は機器種別の `SlotDisplayEditor.svelte` と `slot-display-edit.ts`（`blinkMode`・`blinkPatch`・`labelProblem`）を使い回す。表のセル（#303）は真偽のまま使う。
- Text の Inspector: タグを結合した Text で、「表示」の選択（値（書式）／真偽で文言と色／状態で文言と色）。今の「数値の書式」と「bool の表示」の排他を 1 つの選択にまとめる（D5）。`alarmColor` を持つ Text では真偽・状態を選べない（今の排他のまま。理由を出す）。
- 図形の中の文字: 今の「文字」フォーム（`ShapeLabel.svelte`）の後ろに「文字の状態表示」の節を足す。欄はタグ（今のタグの選択の窓と「図形と同じタグ」）、表示の選択（使わない／真偽／状態）と上の共有の欄。`label` が無い図形では出さない（先に文言を入れる）。
- 適用で 1 履歴（1 回の Undo）。単一 object の更新の patch の `label` を丸ごと置く今の流儀に、`binding`・表示が乗る。タグを外すと表示も同じ履歴で外す（Text の `boolDisplay` と同じ）。`label` の文言を空にして `label` を消すと、表示も消える。
- 未適用の入力の保護（draft guard）と他フォームとの一括の事前検証は、「文字」フォームと同じ仕組みに載せる。
- 複製・配列複製・コピー貼付け（同じ・別の Project）・JSON と package の往復で、`label.binding` と表示を保つ。ほかの配置を参照しないので単体の clipboard も拒否しない。
- 参照の一覧・タグの置換は「読取」のとおり。
- 複数選択の一括編集は初回は入れない。

## 試験

- 契約: `examples/state-text-cases.json` を TS（`state-text-contract.test.ts`）と Rust（`scada-model` の共有の契約の試験）で通す。
- vitest: `presentScreenState`（行・`otherwise`・`bits`・取得不能・型不一致・点滅・取得不能で点滅しない）、解決の順（読取の無い所の元の文言、単色・`label.color` より優先）、`shapeTagBindings` が `label.binding` を返すこと、Inspector の読取（表示の選択・行の検査・タグを外したときの除去）。
- e2e（両テーマ）: 工程の箱の文字が `0 → 1 → 2 → Bad → 0` で「停止」「運転中」「異常（点滅）」・理由の文字と色に替わる。単独の Text の真偽・状態。編集画面で点滅が止まり、元の文言が出る。Inspector で設定 → 適用 → Undo → 保存・再読込。図形の塗り（#343）と文字が別のタグで同時に動く。参照の一覧・一括の置換。
- サンプル: `examples/shape-label-flow.project.json` の工程の箱 1 つに、文字の状態表示（停止・運転中・異常）を足す。`e2e/shape-label-flow-tags.spec.ts` で確かめる。

## 実装の区切り（1 区切り 1 PR）

| 区切り | 内容                                                                                                                                                                                      |
| ------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| S1     | `$defs/textStateDisplay` と Text の `stateDisplay` の保存形式（schema・TS 型と検査・Rust）、共通の契約ケース。評価の純関数 `presentScreenState` と vitest。描画・Inspector はまだ出さない |
| S2     | Text の `stateDisplay` の描画と、Text の Inspector の「表示」の選択（共有の欄の部品の状態の表）。D3 の読取の無い所の見え方。両テーマの e2e                                                |
| S3     | `label` の `binding`・`boolDisplay`・`stateDisplay` の保存形式と検査、契約ケースの追加、`text_bindings`・`shapeTagBindings`（参照の一覧・置換が出すこと）                                 |
| S4     | `label` の表示の描画（解決の順、折返し・省略・`<title>`・点滅・取得不能）と vitest・両テーマの e2e                                                                                        |
| S5     | 図形の「文字の状態表示」の Inspector（「図形と同じタグ」、見本とコントラストの注記）、両テーマの e2e                                                                                      |
| S6     | フロー図のサンプルの工程の箱、操作ガイド（`docs/guides/user-guide.md`）、実装状況と code-map の更新                                                                                       |

## 対象外

- Symbol 定義の中の Text・`label` の文言と色の表（D2 の A）。slot の Text を使う。
- 表のセルの状態（整数）の表示（#303 は真偽のまま）。
- 文字の大きさ・太さ・位置・背景を状態で替えること。
- 式・複数のタグの組み合わせ・ワードのビットの取出し（`source: "bits"`＝ワード内のビットが立っている行を上から選ぶ形は、機器種別と同じく持つ）。
- 文字の縁取り、塗りに合わせて文字色を自動で替えること。
- 複数選択の一括編集、キャンバス上のその場編集。
