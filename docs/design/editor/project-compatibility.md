# Project の互換方針と版の照会

状態は [#609](https://github.com/tyaro/temp-scada/issues/609) の設計。版の照会と変換 CLI は実装済み。正式リリースの互換開始版は **0.38.0**（2026-12-23 オーナー決定）。[#607 の多言語対応設計案](../runtime/project-localization.md)で多言語の保存形式を検討する。

## 互換の方針

- Project の `manifest.schemaVersion` は保存形式の版、`minRuntimeVersion` は開くために必要な最小 Runtime 版、`projectRevision` は個々の Project の編集履歴の版とする。画像同梱の `.bantoscada` はさらに外側の `profile` と `version` を持つ。
- **互換開始版は 0.38.0**（2026-12-23 オーナー決定）。正式リリース以降の SCADA は、0.38.0 以降の Project を直接読めるか、提供する変換で読めるようにする。正式リリースまでに形を壊すときも、`schemaVersion` を上げ、0.38.0 からの変換を付ける。対象の版と変換経路はリリースノートに記載する。
- **0.38.0 の保存形式は、最初にリリースした時点で固まる**。それまでは、既存の 0.38.0 の Project がそのまま読める追加（任意の欄・新しい種類）に限り、版を上げずに 0.38.0 へ含める。追加を使った Project は、追加より前の開発ビルドでは、版が同じでも検証で拒否される（黙って捨てることはない）。未リリースのビルド間のこの組合せは互換の対象外で、manifest の版の照合だけでは見分けられない。LEAPS などの外部連携は、リリースした版どうしで照合する。リリースの後は、同じ追加でも `schemaVersion` と `minRuntimeVersion` を上げる。
  - 該当する追加: 警報の訳（#607 L5a）、画面切替ボタンの行き先 `print`（#314）、[画面のひな形](screen-template.md)の `template` と、行き先 `nextPage`・`previousPage`、[画面の一覧](../graphics/page-list.md) `pageList`（#536）、[Symbol の配置ごとの文言](../graphics/symbol-text-argument.md)の `textArguments`・`textArgument`・`textValues`（#345）、[警報の種別・表・区分](../runtime/alarm-labels.md)の `alarms.classes`・`tables`・`labelKeys` と定義の `labels`（#480）。
- **0.37.0 以前は約束の対象外**。今の版は 0.37.0 と 0.1.0 を読め、下の CLI で 0.38.0 へ移せるが、後の版で外すことがある。0.37.0（配布した試験版 v0.37.0-i8.1 の保存版）で作った Project は、読めるうちに 0.38.0 へ変換しておく。
- 形式を壊す変更では `schemaVersion` を更新し、旧版からの変換と検証を用意する。Runtime に新しい機能が必要になる場合は `minRuntimeVersion` も更新する。読めない版は明示的に拒否し、理由と入力の版を利用者に示す。
- Editor は Project 0.38.0 を保存する。0.37.0 と対応する 0.1.0 のファイルを開いた場合、初回の保存先を分けて旧版を保持する。その他の旧い開発版は開けない。

## 外部連携の照会

`scada-model manifest <file>` は JSON と `.bantoscada` の保存時の版を、標準出力の JSON 1 件として返す。例えば現行の画像同梱 Project は次の形になる。

```json
{
  "format": "package",
  "product": "banto-scada",
  "schemaVersion": "0.37.0",
  "minRuntimeVersion": "0.37.0",
  "packageProfile": "banto-scada.image-project",
  "packageVersion": 1
}
```

JSON 単体は `format` が `json`、`packageProfile` と `packageVersion` が `null` になる。版はファイルが宣言した値をそのまま返すため、旧版や未対応の Project 版も照会できる。認識できない外側の package profile と version、読み取れないファイル、版の欠落はエラー（標準エラーと非ゼロ終了）になる。ファイル全体は 80 MiB まで、JSON と ZIP 内の manifest は 1 MiB までとする。

利用側はこの応答を案件のメタデータとの照合に使う。照会は保存形式の宣言を読む操作で、全文・資産・checksum の検証や変換は含まない。Runtime で開けることは現在の Project 検証と読込経路で確認する。

## 変換 CLI

`scada-model convert <入力> <新しい出力>` は、開ける旧版の Project を今の保存版（0.38.0）へ移し、別のファイルに書く。`.json` と `.bantoscada` の両方を受け、出力の拡張子は入力と同じにする。

| 変換元         | 変わるところ                                                                               |
| -------------- | ------------------------------------------------------------------------------------------ |
| 0.38.0         | なし（検査した写し）                                                                       |
| 0.37.0         | `schemaVersion` と `minRuntimeVersion` だけ                                                |
| 0.1.0          | 上の 2 つと、画面の背景・図形の塗り・文字の体裁・回転などの欄の追加（Editor の読込と同じ） |
| それ以外（※1） | 変換しない。入力の版と、開ける版を示して断る                                               |

※1 Editor・Runtime の読込も、同じ文で断る。

- どの版でも、Text と図形の文字の改行（CR・CRLF・U+2028・U+2029）は、Editor の読込と同じく LF に揃える。変わったところは一覧に出る。
- 変換前の入力をその版として、変換後の内容を今の版として検査する。書いた後に読み直し、変換した内容と同じことも確かめる。
- 元のファイルには書かない。出力先に既にファイルがあれば断る。失敗したときは標準出力に何も出さず、非ゼロで終わり、出力のファイルを残さない。書込みの途中で電源が切れたときは、途中までのファイルが残ることがある（開けない）。
- 画像同梱の Project は、外側の `manifest.json` に知らない欄がある、または `project.json` にも `manifest` があるときに断る（Editor と同じ。宣言を黙って捨てないため）。checksum と、画像の名前・宣言の hash・大きさが中身と合うことを確かめ、原本のバイト列をそのまま移す。画像の復号（寸法・種類）は確かめない。画像を宣言した JSON 単体は、Editor と同じく断る。
- `projectId` と `projectRevision` は変えない。JSON の欄の並び順と字下げは変わることがある。

標準出力は JSON 1 件で、`input`・`output` は `manifest` の応答と同じ形、`changes` は変わったところの全部。`path` は Project の文書（画像同梱では manifest を戻したもの）の中の JSON Pointer。

```json
{
  "changes": [
    {
      "kind": "changed",
      "path": "/manifest/schemaVersion",
      "before": "0.37.0",
      "after": "0.38.0"
    }
  ]
}
```

`kind` は `added`（`after`）・`removed`（`before`）・`changed`（両方）。`removed` は、その場所から無くなった値で、別の場所へ移した場合は `added` に出る（0.1.0 の `fill` → `shape/paint`）。今の変換に、値を捨てるところは改行の種類のほかに無い。捨てる変換を足すときも、この一覧に前の値が残る。

共通の見本は `examples/legacy-converted.project.json` と `examples/symbol-image-converted.bantoscada`（CLI の出力）。Rust の CLI の試験と、Editor の読込の試験の両方で照合する。

### 保存版を上げるとき

1. `scada-model` の `CURRENT_VERSION` と `SAVED_VERSIONS`、TypeScript の `SAVED_VERSIONS` を直す。形が変わるなら、旧版をその版として検査してから移す処理を Rust と TypeScript の両方に足す。
2. 上の表と見本を直し、リリースノートに変換できる版を書く。
