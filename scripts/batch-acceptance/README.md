# バッチ記録の受入（S10b B6・E4）

隔離した Hub と PostgreSQL に、SCADA の server の中身（`scada-server`）をつないで試す台本。結果と、まだ試していないことは [受入の記録](../../docs/project/batch-record-acceptance.md)。

- server: `crates/scada-server/examples/batch_acceptance.rs`。製品と同じ読取り・書込み・記録の部品を使い、標準入力の 1 行ずつの指示で動く。画面と、Windows の資格情報ストアは使わない。
- PLC: `plc.mjs`。Hub からは SLMP の PLC に見える。信号表の手順のとおりに要求する。
  - `BATCH_DONE_ID=1` を付けると、処理に `doneId` を足し、PLC も「`done` が 1・`ng` が 0・番号が同じ」で判定する（置き場の名前に `-id` が付く）。付けなければ、`doneId` の無い処理の確かめになる。
  - 書込みを遅らせられる（`holdBack`）。Hub には答えず、後から、その間の書込みの後に届ける。
- 応答を失わせる中継: `relays.mjs`（server と Hub の間、Hub と PostgreSQL の間）。
- Hub と PostgreSQL は、台本ごとに新しく作る。どれも `127.0.0.1` だけで待ち受け、別のプロファイル名（`scada-b6-…`）を使う。今ある Hub・サービス・データベースには触らない。

## 走らせ方（Windows、Git Bash）

Hub の実行ファイル（`banto-hub.exe`。インストーラは動かさない）、PostgreSQL 15 の `bin`、Node.js 24、Python 3 が要る。

```sh
cargo build --release -p scada-server --example batch_acceptance
export BATCH_WORK=D:/…/b6            # 置き場
export BATCH_HUB_EXE=D:/…/banto-hub.exe
export BATCH_PG_BIN=D:/PostgreSQL/15/bin
# v0.3.0-alpha.13 の次の Hub（書込みの可否をグループで決める）だけ
# export BATCH_HUB_WRITES=group
node scripts/batch-acceptance/record.mjs
```

走らせるたびに、置き場の下へ新しいフォルダー（`record-<日時>-<プロセス番号>`）を作り、データ・ログ・結果（`results.json`）をそこだけに置く。今あるものは消さず、上書きもしない（`node --test scripts/batch-acceptance/work.test.mjs`）。1 回で数十〜数百 MB になるので、要らなくなったら手で消す。

名前の違う台本は、同時に走らせてよい（3 つくらいまで）。同じ台本は、Hub の版を変えても同時に走らせない（Hub のプロファイル名がぶつかる）。`load.mjs` は速さを測るので単独で走らせる。1 つでも不合格なら終了コードは 1。

| 台本           | 見ること                                                                                                                         | 目安     |
| -------------- | -------------------------------------------------------------------------------------------------------------------------------- | -------- |
| `record.mjs`   | 256 値の記録、同じ番号の要求、DB の停止と強制終了                                                                                | 1 分     |
| `answers.mjs`  | 応答の喪失、重複の中身、送信中の server の強制終了、保留                                                                         | 1 分     |
| `hub.mjs`      | Hub の強制終了、受付の停止、認めない定義の結果不明、鍵の失効                                                                     | 1 分     |
| `versions.mjs` | 別の表・同じ名前の作り直し・行の移行                                                                                             | 1 分     |
| `restore.mjs`  | 台帳の復元（起動をまたぐ・同じ起動の中）、PC を丸ごとの復元                                                                      | 1.5 分   |
| `clear.mjs`    | PLC へ返事を書く瞬間の Hub の停止と通信の途切れ                                                                                  | 2 分     |
| `chaos.mjs`    | 要求を続けながら無作為に落とす（`BATCH_CHAOS_SECONDS`）。`BATCH_DONE_ID=1` では、書込みも遅らせる                                | 1.5 分〜 |
| `late.mjs`     | 遅れて届く `done`・`ng`・`errorCode`・`doneId`・0、残った 1、`doneId` と `done` の間の server の強制終了（いつも `doneId` あり） | 2.5 分   |
| `numbers.mjs`  | 2 ワードの境をまたぐ番号、番号 0、Hub でのタグの番地の変更、`doneId` の有無での `done` までの時間（いつも `doneId` あり）        | 2.5 分   |
| `load.mjs`     | 10,000 件の台帳での遅れと上限                                                                                                    | 2 分     |
| `list.mjs`     | 200 列の一覧と CSV、共有フォルダー（管理共有 `D$` を使う）                                                                       | 15 秒    |
| `slow.mjs`     | 5 分を超える書き出し                                                                                                             | 7 分     |

`excel.ps1 -Path <CSV>` は、Excel がその CSV をどう見せるかを出す（Excel が要る）。
