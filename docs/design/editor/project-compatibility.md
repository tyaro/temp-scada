# Project の互換方針と版の照会

状態は [#609](https://github.com/tyaro/temp-scada/issues/609) の先行設計。版の照会を先に提供し、正式リリースの互換開始版と変換の実装は後続で確定する。[#607 の多言語対応設計案](../runtime/project-localization.md)で多言語の保存形式を検討する。

## 互換の方針案

- Project の `manifest.schemaVersion` は保存形式の版、`minRuntimeVersion` は開くために必要な最小 Runtime 版、`projectRevision` は個々の Project の編集履歴の版とする。画像同梱の `.bantoscada` はさらに外側の `profile` と `version` を持つ。
- 正式リリースで互換を開始する Project 版を明記する。その版以降のサポート対象の Project は、新しい SCADA で直接読めるか、提供する変換手順で読めるようにする。サポート対象と変換経路をリリースノートに記載する。
- 形式を壊す変更では `schemaVersion` を更新し、旧版からの変換と検証を用意する。Runtime に新しい機能が必要になる場合は `minRuntimeVersion` も更新する。読めない版は明示的に拒否し、理由と入力の版を利用者に示す。
- Editor は Project 0.38.0 を保存する。0.37.0 と対応する 0.1.0 のファイルを開いた場合、初回の保存先を分けて旧版を保持する。その他の旧い開発版の互換は未保証。正式な互換開始版を決める前に多言語の保存形式を検討する。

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

## 変換 CLI の要件（後続）

- 対応する変換元と変換先を明示し、変換前の入力と変換後の出力をそれぞれ検証する。
- 元ファイルを保存し、別ファイルへ変換結果を書き出す。失敗した変換では有効な出力と誤認させない。
- 変更したフィールドと既定値の追加、情報を維持できない箇所を一覧で返す。暗黙の情報削除を避ける。画像同梱 Project の原本資産と checksum も整合を確認する。
- 一つ前のサポート対象形式から変換して現行 Runtime で開けることを Rust・TS の共通サンプルと実際の読込経路で検証する。
