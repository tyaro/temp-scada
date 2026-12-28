import {
  DEFAULT_PER_MINUTE,
  isPlaceholderTag,
  type Automation,
} from "./automations";

/**
 * バッチ記録の処理から、PLC の担当者へ渡す信号表（Markdown）を作る。別のベンダーが
 * この 1 枚で PLC の側を作れるようにする。
 * 仕様: docs/design/runtime/batch-record-queue.md §5.2（S10b B4-6）
 */
export type BatchRecordAutomation = Automation & {
  handshake: NonNullable<Automation["handshake"]>;
  action: Extract<Automation["action"], { kind: "batchRecord" }>;
};
export function isBatchRecord(row: Automation): row is BatchRecordAutomation {
  return row.action.kind === "batchRecord" && row.handshake !== undefined;
}

/** PLC が応答を待つ時間の目安。実機で測って直す。 */
export const ANSWER_WAIT_SECONDS = 90;

const TYPES: Readonly<Record<string, string>> = {
  bit: "bit",
  i16: "16 bit 整数（符号あり）",
  u16: "16 bit 整数（符号なし）",
  i32: "32 bit 整数（符号あり）",
  u32: "32 bit 整数（符号なし）",
  i64: "64 bit 整数（符号あり）",
  u64: "64 bit 整数（符号なし）",
  f32: "32 bit 実数",
  f64: "64 bit 実数",
  string: "文字列",
};

/** errorCode の値（設計 §3.5）。 */
const ERROR_CODES = [
  ["1", "SCADA の内部の失敗", "間を空けて要求し直す"],
  [
    "2",
    "値を読めない・番号がそろわない・値が記録先の型に入らない",
    "値と番号を確かめる。同じ値では直らないことがある",
  ],
  [
    "3",
    "記録先の設定が変わった",
    "人が直すまで直らない。SCADA の担当者へ知らせる",
  ],
  ["4", "操作禁止の札が掛かっている", "札が外れてから要求し直す"],
  ["5", "SCADA が Hub と通信できない", "間を空けて要求し直す"],
  [
    "6",
    "同じ番号のバッチを、違う値で前に受け取っている",
    "番号の付け方を確かめる",
  ],
  ["7", "SCADA の控えが満杯", "間を空けて要求し直す"],
] as const;

/** 文の中の名前。Markdown の記号と HTML として読まれないようにする。 */
const plain = (text: string) => text.replace(/[\\`*_[\]#|<>~&]/g, "\\$&");

/** 表の中のタグ・列の名前。書いたとおりの文字で出す。 */
function code(text: string): string {
  const runs = text.match(/`+/g) ?? [];
  const fence = "`".repeat(Math.max(0, ...runs.map((run) => run.length)) + 1);
  const pad = /^[ `]|[ `]$/.test(text) ? " " : "";
  const note = text.trim() === text ? "" : "（前後の空白も名前の一部）";
  return `${fence}${pad}${text.replaceAll("|", "\\|")}${pad}${fence}${note}`;
}
const table = (head: readonly string[], rows: readonly (readonly string[])[]) =>
  [head, head.map(() => "---"), ...rows]
    .map((row) => `| ${row.join(" | ")} |`)
    .join("\n");

/**
 * `tags` は Hub のタグ一覧（読めていなければ null）。型はここからだけ取り、
 * 無いタグは推測しない。
 */
export function batchSignalSheet(
  row: BatchRecordAutomation,
  tags: readonly { externalName: string; type: string }[] | null,
): string {
  const { handshake, action, trigger } = row;
  const request = "tag" in trigger ? trigger.tag : "";
  const { done, ng, errorCode } = handshake;
  const types = new Map(tags?.map((tag) => [tag.externalName, tag.type]));
  const typeOf = (tag: string) => {
    const type = types.get(tag);
    if (type !== undefined) return TYPES[type] ?? plain(type);
    return tags ? "**タグ一覧に無い**" : "未確認";
  };
  const signals = [
    ["要求", request, "PLC → SCADA", "1 にすると、SCADA が値を読む"],
    [
      "`done`（完了）",
      done,
      "SCADA → PLC",
      "SCADA が値を受け取って控えた（DB への記録は、この後に SCADA が行う）",
    ],
    ...(ng === undefined
      ? []
      : [["`ng`（失敗）", ng, "SCADA → PLC", "SCADA は値を受け取っていない"]]),
    ...(errorCode === undefined
      ? []
      : [["`errorCode`", errorCode, "SCADA → PLC", "失敗の番号（5 章）"]]),
    ["番号", action.batchId, "PLC → SCADA", "バッチの識別。整数か文字列"],
  ];
  const used = [
    ...signals.map(([, tag]) => tag),
    ...action.values.map((value) => value.tag),
  ];
  const placeholders = [...new Set(used.filter(isPlaceholderTag))];
  const missing = tags
    ? [...new Set(used.filter((tag) => !types.has(tag)))].filter(
        (tag) => !placeholders.includes(tag),
      )
    : [];
  const untilDone = [
    ...(placeholders.length
      ? [`仮の名前のままのタグがあります: ${placeholders.map(code).join("、")}`]
      : []),
    ...(missing.length
      ? [`Hub のタグ一覧に無いタグがあります: ${missing.map(code).join("、")}`]
      : []),
    ...(tags
      ? []
      : [
          "この表を作ったとき、Hub のタグ一覧を読めていませんでした。型は、SCADA の担当者に確かめてください。",
        ]),
  ];
  const answers = ng === undefined ? "`done`" : "`done` か `ng`";
  const both = ng === undefined ? "`done`" : "`done` と `ng`";
  const zero = ng === undefined ? "`done` が 0" : "`done` と `ng` が両方 0";
  const failing = [
    ...(errorCode === undefined ? [] : ["`errorCode` を書く"]),
    ...(ng === undefined ? [] : ["`ng` を 1 にする"]),
  ].join("。続けて ");
  const offSeconds = handshake.requestOffTimeoutMs / 1000;
  const perMinute = row.limit?.perMinute ?? DEFAULT_PER_MINUTE;

  const parts = [
    `# バッチ記録の信号表: ${plain(row.name)}`,
    "PLC がバッチの値を置いて要求を立て、SCADA がそれを読んで DB に 1 行ずつ記録するための取り決めです。PLC の担当者に渡します。",
    ...(untilDone.length
      ? [
          `**渡す前に直すこと**\n\n${untilDone.map((text) => `- ${text}`).join("\n")}`,
        ]
      : []),
    "## 1. 信号",
    table(
      ["信号", "タグ", "向き", "型", "意味"],
      signals.map(([signal, tag, direction, meaning]) => [
        signal,
        code(tag),
        direction,
        typeOf(tag),
        meaning,
      ]),
    ),
    "- タグは Hub での名前です。PLC の番地との対応は、Hub の設定で決めます。\n- 要求・番号・記録する値は、同じ PLC に置いてください。",
    "## 2. 記録する値",
    `向きはすべて PLC → SCADA です。全部で ${action.values.length} 個です。`,
    table(
      ["No.", "タグ", "型", "DB の列"],
      action.values.map(({ column, tag }, index) => [
        String(index + 1),
        code(tag),
        typeOf(tag),
        code(column),
      ]),
    ),
    "## 3. 手順",
    [
      `1. PLC: ${zero} なのを確かめ、番号と値を全部置く。**最後に**要求を 1 にする。`,
      "2. SCADA: 番号と値を読んで控え、`done` を 1 にする。" +
        (failing ? `受け取れないときは、${failing}。` : ""),
      `3. PLC: ${answers} が 1 になったら、要求を 0 にする。` +
        (ng === undefined
          ? ""
          : errorCode === undefined
            ? "`ng` なら、このバッチはまだ受け取られていない。"
            : "`ng` なら、要求を落とす前に `errorCode` を読む。このバッチはまだ受け取られていない。"),
      `4. SCADA: ${both} を 0 に戻す。`,
      `5. PLC: ${zero} になってから、次の要求を立てる。`,
    ].join("\n"),
    "## 4. 守ること",
    [
      `- 要求を立ててから ${answers} が 1 になるまで、番号と値を変えない。`,
      "- 要求の 1 と 0 は、どちらも Hub の収集周期より長く保つ。短いと SCADA が気付かない。",
      `- 応答を見たら、要求を ${offSeconds} 秒以内に 0 にする。過ぎると SCADA の側に警告が出る。応答は、要求が 0 になるまで 1 のまま。`,
      "- **番号を使い回さない。** 日付が変わっても、PLC を交換・初期化しても、前に使った番号に戻さない。番号が整数なら、9007199254740991（2^53 − 1）まで。",
      `- 要求は 1 分に ${perMinute} 回まで。超えると SCADA がこの処理を止め、人が再開するまで応答しない。`,
      ...(errorCode === undefined
        ? []
        : [
            ng === undefined
              ? "- `errorCode` は 0 に戻さない。前の失敗の番号が残っていることがある。"
              : "- `errorCode` は `ng` が 1 の間だけ見る。SCADA は 0 に戻さないので、前の番号が残っている。",
          ]),
    ].join("\n"),
    "### 応答が返らないとき",
    [
      `要求を立ててから ${ANSWER_WAIT_SECONDS} 秒を目安に待ちます（実機で測って決めてください）。SCADA・Hub・通信が止まっている間は、応答は返りません。`,
      "",
      `1. 要求を 0 にし、${zero} なのを確かめる。`,
      "2. **同じ番号・同じ値で**、もう一度要求する。",
      "3. `done` を見るまで、次のバッチへ進まない。",
      "",
      "SCADA が前の要求で受け取り済みでも、番号と値が同じなら 2 行にはならず、`done` を返します。先に次のバッチへ進むと、まだ受け取っていないバッチを済みと読み違えることがあります。",
    ].join("\n"),
    "## 5. 失敗の番号（`errorCode`）",
    ...(errorCode === undefined
      ? ["この処理では使いません。失敗の理由は、SCADA の画面で見ます。"]
      : [
          table(["値", "意味", "PLC の側ですること"], ERROR_CODES),
          "DB が止まっているだけなら失敗になりません。SCADA が控え、戻ってから記録します。",
          "要求し直すときも、同じバッチなら番号を変えません。",
        ]),
    "## 6. PLC に溜める場合",
    "SCADA・Hub・通信が止まっている間のバッチも残したいときだけ、PLC にバッファを作ります。要らなければ、この章は読み飛ばしてください。",
    [
      "- 停電保持の領域に、中身を全部書いてから書込み位置を進める。`done` を見てから、読出し位置だけを進めて消す。",
      "- 通番だけの番号は、PLC の交換・初期化で 1 に戻って重なる。初期化のたびに変わる「世代」を頭に付ける。1 つの 64 bit 整数なら、世代 × 2^32 ＋ 通番（2^53 − 1 まで）。",
      "- 溜めた分は、SCADA が付ける時刻が実際より遅くなる。完成した時刻を、記録する値に入れる（年月日と時分秒の整数 2 つなど）。並べ替えには通番を使う。",
      "- 満杯のときに、次のバッチを止めるか、どちらを捨てて何件捨てたかを残すかを、先に決める。",
    ].join("\n"),
  ];
  return `${parts.join("\n\n")}\n`;
}

/** ファイル名に使えない文字は `_` にする。 */
export function batchSignalSheetFileName(name: string): string {
  // eslint-disable-next-line no-control-regex
  const safe = name.replace(/[\\/:*?"<>|\u0000-\u001F]/g, "_").trim();
  return `信号表-${safe || "バッチ記録"}.md`;
}
