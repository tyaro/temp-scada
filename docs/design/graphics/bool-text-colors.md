# slot表示Textの「状態の色に従う」指定

状態: **共有Symbol内のbool／state Textに対する保存・編集・描画を実装**。初版は2026-10-20（Project 0.26.0、Text側の`boolColors`3色）。2026-11-12のフロー図 段階1-A A3b（[差分計画](../editor/flow-diagram-gap-2026-11-12.md)）で`boolColors`を廃止し、機器種別のslotの状態の定義に従う`stateColors`へ置き換えた。schemaVersionは0.37.0を据え置く。基準は[統合設計](../scada-integrated-design.md)、状態の定義は[機器種別の状態の定義](../equipment/bool-slot-state.md)とA2・A3aの評価（`lib/slot-state.ts`）。

## 保存と参照

共有Symbol内のTextに、任意の`shape.stateColors`を追加する。

```json
{
  "slotBinding": { "slotName": "running" },
  "stateColors": { "unknownColor": "#d97706" }
}
```

対象slotは同じ共有定義の宣言済み`bool`か`state`でなければならない。保存するのは「状態の色に従う」指定と取得不能の色（`#RRGGBB`）だけで、既知の状態の色は機器種別のslot（boolの`boolDisplay`、stateの`stateDisplay`）だけが持つ。項目不足、余分な項目、静的Text、number、画面直下のText、他種の図形は拒否する。TS／Rustは共通schemaと同じ意味検証を使う。旧`boolColors`は読み込まず、移行も作らない（リリース前で後方互換は不要）。

参照は既存の`slotBinding`が所有し、配色用の別slot参照は作らない。hidden／lockedを含むTextの使用保護・単体clipboard拒否を再利用する。共有定義と配置の複製は指定も保持する。値・Quality・由来はProjectへ保存しない。

## 色の解決

`lib/state-color.ts`の`stateTextColor`が、配置の機器と機器種別のslot（`symbolEquipmentSlot`）から`evaluateSlotState`で状態を評価して決める。

- 既知で色あり（stateの行／otherwise、`boolDisplay`を持つboolのtrue／false、許可された未割付）: その色。配置の単色・定義の静的色より優先する。
- 既知で色なし（`boolDisplay`のないbool）: 通常の色（配置の単色 → 定義の静的文字色）。
- 不明（機器未関連付け、機器種別にslotがない・型が違う、未採用・未割付・未接続・未解決・不正・Bad・Stale・値の型不一致、stateの定義なし）: `unknownColor`。直前の正常色やfalse色を代用しない。定義編集・thumbnailは機器contextがないため取得不能色になる。

文字表示（A3aの状態の文字、取得不能理由、SIM）と由来の詳細は維持する。既存の配置opacityと色αを維持し、動的色によって不透明度を変更しない。メイン・埋込画面・小窓・minimapで同じPrimitiveを利用する。通常Designerは実Host未接続のままで、Good／Quality遷移はテスト入力で検証する。

## 点滅（#310）

2026-12-03 にオーナーが承認した 5 点で、状態の行に点滅を持たせる。現場の仕様書の慣習（故障は 2 色の交互の点滅、進行中の工程は点滅、通信異常は点滅）に合わせ、色だけで状態を分けるより色覚の違いに強くする。

### 保存の形

状態の行（`slotStateLabel`、文字と色の組）に任意の `blink: true` と `blinkColor` を足す。対象は機器種別の slot の `stateDisplay` の各行・`otherwise`、`boolDisplay` の true／false、画面直下の Text の `boolDisplay`（同じ形の表のセルの `boolDisplay` も含む）。

```json
{
  "match": 2,
  "text": "故障",
  "color": "#dc2626",
  "blink": true,
  "blinkColor": "#fde047"
}
```

- `blink` は true のときだけ保存する（`false` は schema で拒否）。`blinkColor` は `#RRGGBB` で、`blink` が無い行には持てない（`dependentRequired`）。
- `blinkColor` 無しは「色 ⇄ 薄い色」、有りは「色 ⇄ `blinkColor`」。薄い色は同じ色の α 0.35（`rgba`）で、透明にはしない（警報の小札の消灯側 `opacity: 0.35` と同じ濃さ）。
- schemaVersion は据え置く（リリース前で旧形式の互換は持たない）。共通の契約は `examples/state-blink-cases.json`（TS は `state-blink.test.ts`、Rust は `shared_state_blink_contract`）。サンプルは `examples/demo-water.project.json` のポンプ・ブロワーの故障の行と P-102 の故障 Text。

### 評価と描画

- `evaluateSlotState` は既知の状態にだけ行の `blink`（`StateBlink`、2 つめの色）を載せる。取得不能（Bad・Stale・未接続・型不一致など）は点滅せず、取得不能の色を点灯で出す。点滅している状態と取り違えないため。
- 色の解決は `state-color.ts` の `*Paint`（`StatePaint = { color, blink }`）が担い、従来の `*Color` はその色だけを返す。Text の文字・追従する図形の塗り・Polyline の線と矢印・分岐の点・表のセル（`stateTarget: "fill"` なら塗り、それ以外は文字）が、配色元と同じ `blink` を受け取る。状態の文字は「状態の色に従う」指定が無くても、表示している状態が点滅を持てば点滅する。
- 描画は `state-blink.ts` の attachment `stateBlink(property, color, blink)` が、色を塗る要素に `data-state-blink="fill|stroke"` と消灯側の色（`--scada-blink-off`）を付け、`state-blink.css` の CSS animation で `fill`／`stroke` を切り替える。

### 拍と位相

- 周期は警報の小札と同じ 1 秒・`steps(1, end)`（前半が点灯、後半が消灯）。点滅の速さを状態ごとに変えることはしない。
- 拍は端末で 1 つ。`state-blink.ts` が文書に 1 つだけ `animationstart` の監視を置き、名前に `blink` を含む CSS animation が始まるたびに開始時刻を文書の時計の原点（`startTime = 0`）へ揃える。描き始め・状態の変化・編集からプレビューへの切替・動きを減らす設定の解除のどれで始まっても、画面の中の点滅と警報の小札（`alarm-badge-blink`）・未確認の下線（`alarm-value-blink`）が同じ位相になる。

### 止める場面と印

| 場面                                                      | 見え方                                                                                                                  |
| --------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| 運転表示・表示プレビュー（小窓・全画面）                  | 点滅する                                                                                                                |
| 編集画面（本体・ミニマップ、ルートの `data-blink-still`） | 点滅を止めて点灯側の色で出し、破線の枠（`outline`、`#f59e0b`）の印を付ける                                              |
| `prefers-reduced-motion: reduce`                          | 点滅を止めて点灯側の色で出し、同じ枠の印を付ける（警報の小札も点滅を止める）                                            |
| 印刷（`@media print`）                                    | 点灯側で止め、印も出さない                                                                                              |
| 画面写真                                                  | 現時点で画面写真の機能は無い。作るときは点灯側で固定する（CSS animation を含めない SVG の書き出しは自然に点灯側になる） |

編集画面で止める指定は `Renderer` の `blinkStill` で、編集操作の可否（`editable`）とは別に渡す。ミニマップは本体の外の別の `Renderer` で同じ読取を描くため、編集画面では本体と同じく `blinkStill` を渡して止める。

### 編集（第2段）

- 機器種別の編集（`SlotDisplayEditor.svelte`）: state の各行・該当なし、bool の true／false の行の 3 段目に「点滅しない／点滅（色 ⇄ 薄く）／点滅（色 ⇄ 2つめの色）」の選択と、2 色のときだけ 2 つめの色の欄を出す（初期値 `#fde047`）。選択の変換は `slot-display-edit.ts` の `blinkMode`・`blinkPatch`、行の検査（2 つめの色の形式、点滅しない行の 2 つめの色の拒否）は `labelProblem`。
- 画面直下の Text の「bool の表示」と表のセルの状態表示（共有の `BoolDisplayFields.svelte`）: true／false ごとに「点滅」の選択と「2つめの色」の欄（`trueBlink`・`trueBlinkColor` など）。読取は `forms/bool-display.ts` の `parseBoolDisplay`。欄を持たない呼び元では保存済みの点滅を保ち、表のセルの下書きの JSON も点滅を持つので、無関係な欄の適用で点滅は消えない。
- e2e: `e2e/state-blink-edit.spec.ts`（両テーマ。機器種別の行・該当なしの点滅の保存、Text の bool の表示の点滅の保存・選び直しでの復元・解除）。

### 入れないもの

- 1 つの bit から「進行中は点滅、完了は点灯」を作ること（別の bit か多値の状態で受け、状態の行で分ける）。
- 状態ごとの速さ、音、画面全体や画面切替ボタンの点滅。

### 検証

- `state-blink.test.ts`: 契約、行ごとの点滅、取得不能で点滅しないこと、画面直下の Text・追従する配管と分岐の点・表のセルの点滅、薄い色。
- `e2e/state-blink.spec.ts`（両テーマ）: 編集モードで止めて印、表示プレビューで 4 つの点滅の開始時刻が 0 に揃うこと、animation を止めて点灯側（0ms）・消灯側（500ms）の色、取得不能で点滅せず取得不能の色、動きを減らす設定で止めて印、印刷で点灯側。編集画面のミニマップも止まること。先に点滅を始めた警報の小札と、遅れて始めた状態の点滅が、同じフレームで点灯側／消灯側にそろうこと。`e2e/alarm-badge.spec.ts` は小札の点滅の開始時刻が 0 になることを確かめる。

## 操作とUndo

共有定義を編集し、bool／state slotへ割り当てたTextを選択すると、プロパティに「状態の色に従う」が現れる。使用の有無と取得不能の色を設定し、「状態の色に従う指定を適用」で確定する。「使用しない」を適用すると指定を解除し、通常の単色／定義色へ戻る。Undoで復帰できる。

読取slotを静的Text／機器情報／numberへ変更する際は、指定の解除も同じ適用・Undo単位で行う。bool／stateの間の切替は指定を保持する。直接コマンドに不整合な組合せが渡された場合は、自動修復せず原子的に拒否する。

未適用入力・対象世代・所有者・選択・現在のbool／state宣言を検査する。slotを静的／numberへ変える入力と指定フォームの入力が両方未適用なら、一部だけ確定しないよう事前に拒否して両方の入力を保持する。

## 検証と実画面

共通`symbol-slot-cases.json`は項目必須・bool／state制約・対象所有者・色形式をTS／Rustで確認する。`state-text-color.test.ts`は保存、編集、解除、slot変更との一括Undo、state slotへの切替での保持、原子的拒否、既存参照保護、フォームの世代・選択境界を確認する。`state-color.test.ts`は色の解決規則（stateの行・otherwise、boolDisplayのないboolの通常色、不明の取得不能色）を確認する。

`e2e/state-text-color.spec.ts`は両テーマの編集・draft・解除・Undo・slot変更・保存と、二重draftの一部確定防止を確認する。`e2e/slot-state-color.spec.ts`はモックの読取でstateの行の色、boolDisplayの色、取得不能の色と図形の追従を確認する。`e2e/read-slot-session.spec.ts`は同一mountのメイン／埋込／小窓でtrue／false／SIM／Quality劣化／切断／不正／reset、配置の単色と定義色、既存opacity×色αの維持を確認する。

![状態別文字色の編集・ライト](../../assets/frontend-ux/bool-colors-light.png)

![状態別文字色の編集・ダーク](../../assets/frontend-ux/bool-colors-dark.png)

上の画像は0.26.0時点の旧フォーム（true／false／取得不能の3色）である。撮影は`scripts/capture-state-text-color.mjs`（旧`capture-bool-colors.mjs`）で1920×1080に行う。暗い定義canvasに合わせて撮影入力の静的Text色を設定する。画像加工は行わない。

0.26.0時点の最終ローカル検証は型0エラー／0警告・TS852件・Rust46件・Clippy・Rust fmt・本番build・全体整形・CLIサンプル検証が成功。関連ブラウザ11件に加え、二重draftと定義色／αの追加後に4件を再確認した。Astraの最終静的レビューで追加の必須修正なし。全体CIはPush後に確認する。

後続のProject 0.27.0では[共有図形・配管の状態色追従](../equipment/state-color-following.md)を追加した。この文書の初回範囲と区別する。
