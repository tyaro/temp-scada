import {
  DEFAULT_PER_MINUTE,
  fitsDoneId,
  INTEGER_RANGES,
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

/** errorCode の値（設計 §3.5）。`told` は済んだ番号（doneId）を使うとき。 */
const errorCodes = (told: boolean) => [
  [
    "1",
    "SCADA の内部の失敗",
    "間を空けて要求し直す。続くときは SCADA の担当者へ知らせる",
  ],
  [
    "2",
    "値を読めない・番号がそろわない・値が記録先の型に入らない" +
      (told ? "・番号が 0" : ""),
    "1 回送り直しても同じなら、値・番号・型を調べる。値を直す前に、受け取り済みでないことを確かめる（4 章）",
  ],
  [
    "3",
    told
      ? "記録先か、番号・応答のタグの設定が変わった"
      : "記録先の設定が変わった",
    "人が直すまで直らない。SCADA の担当者へ知らせる",
  ],
  ["4", "操作禁止の札が掛かっている", "札が外れてから要求し直す"],
  [
    "5",
    "Hub と通信できない・Hub の設定が変わった・記録用の鍵が無い",
    "間を空けて要求し直す。続くときは、待っても直らないことがあるので、SCADA の担当者へ知らせる",
  ],
  [
    "6",
    "同じ番号のバッチを、違う値で前に受け取っている",
    "1 回送り直しても同じなら、送り直すのをやめて、番号が重なったのか、同じバッチの値が後から変わったのかを調べる",
  ],
  [
    "7",
    "SCADA の控えが満杯",
    "間を空けて要求し直す。続くときは SCADA の担当者へ知らせる",
  ],
];

/** 1 日に 1,000 件のとき、16 bit の番号を 1 から使って何日もつか。 */
const PER_DAY = 1000;
/** 32 bit の番号で、通番に使う桁（世代 × これ ＋ 通番）。 */
const SERIALS = 10_000_000;
const number = (value: number) => value.toLocaleString("en-US");

/** 番号に「世代」を付ける形。番号のタグの型で、入る桁が違う。 */
function generations(type: string | undefined, told: boolean): string {
  if (told && type !== undefined && !fitsDoneId(type))
    return "ただし今の番号のタグの型では、`doneId` を使えない。**型を 16 bit か 32 bit の整数に直すまで、番号の形を決めない。**";
  const range = type === "i32" || type === "u32" ? INTEGER_RANGES[type] : null;
  const wide = "1 つの 64 bit 整数なら、世代 × 2^32 ＋ 通番（2^53 − 1 まで）。";
  const narrow = (max: number) =>
    `世代 × ${number(SERIALS)} ＋ 通番（通番は 1〜${number(SERIALS - 1)}、世代は 1〜${Math.floor(max / SERIALS) - 1}）`;
  if (range)
    return `32 bit の整数なら、たとえば ${narrow(range[1])}。世代も通番も、使い切る前に続け方を決める。`;
  if (type === "i16" || type === "u16")
    return "16 bit の整数には、世代を付ける桁が無い。初期化やバックアップの復元で通番が戻ったら、そのまま続けず、新しい信号を割り付ける。";
  if (type !== undefined || !told) return wide;
  return `32 bit の整数なら、たとえば ${narrow(INTEGER_RANGES.i32[1])}。16 bit の整数には、世代を付ける桁が無い。`;
}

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
  const { done, ng, errorCode, doneId } = handshake;
  const told = doneId !== undefined;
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
      "SCADA が値を受け取って控えた。**DB に記録した、ではない**（4 章）",
    ],
    ...(ng === undefined
      ? []
      : [
          [
            "`ng`（失敗）",
            ng,
            "SCADA → PLC",
            "受け取れたことを確かめられない。次へ進まない（4 章）",
          ],
        ]),
    ...(errorCode === undefined
      ? []
      : [["`errorCode`", errorCode, "SCADA → PLC", "失敗の番号（5 章）"]]),
    ...(told
      ? [
          [
            "`doneId`（済んだ番号）",
            doneId,
            "SCADA → PLC",
            "SCADA が控えたバッチの番号。`done` より先に書く。0 に戻さない",
          ],
        ]
      : []),
    [
      "番号",
      action.batchId,
      "PLC → SCADA",
      told ? "バッチの識別。整数（0 を除く）" : "バッチの識別。整数か文字列",
    ],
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
  const [idType, doneIdType] = [action.batchId, doneId ?? ""].map((tag) =>
    types.get(tag),
  );
  const unlike =
    told &&
    idType !== undefined &&
    doneIdType !== undefined &&
    (idType !== doneIdType || !fitsDoneId(idType));
  const untilDone = [
    ...(placeholders.length
      ? [`仮の名前のままのタグがあります: ${placeholders.map(code).join("、")}`]
      : []),
    ...(missing.length
      ? [`Hub のタグ一覧に無いタグがあります: ${missing.map(code).join("、")}`]
      : []),
    ...(unlike
      ? [
          "`doneId` と番号のタグの型が合っていません。同じ型で、16 bit か 32 bit の整数にしてください。",
        ]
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

  const range = Object.hasOwn(INTEGER_RANGES, idType ?? "")
    ? INTEGER_RANGES[idType!]
    : undefined;
  const idRange =
    told && idType !== undefined && !fitsDoneId(idType)
      ? "番号のタグの型では、`doneId` を使えない。16 bit か 32 bit の整数に直すまで、番号の範囲は決まらない。"
      : idType === "string"
        ? "番号は文字列なので、DB の列に入る長さにする。"
        : range
          ? `番号のタグは ${TYPES[idType!]}なので、${told ? 1 : range[0]}〜${range[1]} に収める。使い切る前に、続け方を決める。` +
            (told && (idType === "i16" || idType === "u16")
              ? `1 日 ${number(PER_DAY)} 件なら約 ${Math.floor(range[1] / PER_DAY)} 日で使い切る。使い切ったら、1 へ戻さずに新しい信号を割り付ける。`
              : "")
          : told
            ? "番号は 16 bit か 32 bit の整数にし、1 からタグの型の上限までに収める（16 bit は符号ありで 32767・符号なしで 65535、32 bit は符号ありで 2147483647・符号なしで 4294967295）。使い切る前に、続け方を決める。"
            : "番号が整数なら、タグの型の範囲と、9007199254740991（2^53 − 1）までの両方に収める（16 bit 符号なしなら 65535、32 bit 符号なしなら 4294967295 まで）。";

  // PLC が次のバッチへ進める条件。
  const taken = told
    ? [
        "`done` が 1",
        ...(ng === undefined ? [] : ["`ng` が 0"]),
        "`doneId` が自分の番号と同じ",
      ].join("、")
    : "";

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
    "記録先は、SCADA の担当者が Hub の設定を見て埋めます。",
    table(
      ["記録先", "内容"],
      [
        ["DB Command", code(action.command)],
        ["記録の名前（Hub の設定で確かめる）", "＿＿＿＿＿＿＿＿"],
      ],
    ),
    "同じバッチかどうかは、**Hub・記録の名前・番号**の組で見分けます。DB Command やラインが別でも、記録の名前が同じなら、番号が重ならないように分けてください。",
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
      (told
        ? "2. SCADA: 番号と値を読んで控え、`doneId` に控えた番号を書く。**その書込みが受理されてから**、`done` を 1 にする。受理されなければ、`done` は書かない。"
        : "2. SCADA: 番号と値を読んで控え、`done` を 1 にする。") +
        (failing
          ? `受け取れないときは、${failing}。${told ? "`doneId` は書かない。" : ""}`
          : ""),
      (told
        ? [
            "3. PLC: 次のようにする。",
            `   - **${taken}** の全部がそろったら: このバッチを済みにして、要求を 0 にする。`,
            ...(ng === undefined
              ? []
              : [
                  `   - \`ng\` が 1 なら: 済みにしない。${errorCode === undefined ? "" : "先に `errorCode` を読み、それから"}要求を 0 にして、下の「失敗が返ったとき」へ。`,
                ]),
            `   - \`done\` が 1 でも \`doneId\` が違うなら: 前の要求への古い応答なので、応答と見なさない。要求を 1 のまま待ち、待ち時間を過ぎたら下の「応答が返らないとき」へ。`,
          ].join("\n")
        : `3. PLC: ${answers} が 1 になったら、要求を 0 にする。`) +
        (told || ng === undefined
          ? ""
          : errorCode === undefined
            ? "`ng` なら、次のバッチへ進まず、下の「失敗が返ったとき」へ。"
            : "`ng` なら、要求を落とす前に `errorCode` を読む。次のバッチへ進まず、下の「失敗が返ったとき」へ。"),
      `4. SCADA: ${both} を 0 に戻す。`,
      `5. PLC: ${zero} になってから、次の要求を立てる。` +
        (told
          ? "**次のバッチへ進むのは、手順 3 の条件が全部そろったときだけ。**"
          : "**次のバッチへ進むのは、`done` を見たときだけ。**"),
    ].join("\n"),
    "## 4. 守ること",
    [
      told
        ? "- 要求を立ててから手順 3 の条件が全部そろうまで、番号と値を変えない。`done` でない終わり方をしたときも、要求し直しが済むまで変えない。"
        : `- 要求を立ててから ${answers} が 1 になるまで、番号と値を変えない。`,
      "- 要求の 1 と 0 は、どちらも Hub の収集周期より長く保つ。短いと SCADA が気付かない。",
      `- ${told ? `手順 3 の条件が全部そろったら${ng === undefined ? "" : "（または `ng` が 1 なら）"}` : "応答を見たら"}、要求を ${offSeconds} 秒以内に 0 にする。過ぎると SCADA の側に警告が出る。応答は、要求が 0 になるまで 1 のまま。`,
      "- **番号を使い回さない。** 日付が変わっても、PLC を交換・初期化しても、PLC に古いバックアップを戻しても、前に使った番号に戻さない。",
      `- ${idRange}`,
      ...(told
        ? [
            "- **番号に 0 を使わない。** PLC を初期化すると `doneId` は 0 になるので、0 は「まだ返していない」を表す。",
            "- **この `doneId` に返す番号の全部で、重ならないようにする。** 記録先や処理を変えても同じ。同じ番号の値も、後から変えない。",
            `- ${ng === undefined ? "`done` と `doneId`" : "`done`・`ng`・`doneId`"} は、PLC の側から書かない。要求が無いのに ${answers} が 10 秒ほど 1 のままなら、SCADA が 0 に戻す。`,
            "- 要求・応答・番号のタグと番地は、使うのをやめた後も、別の処理に使わない。古い書込みが遅れて届くことがある。",
            "- 要求・応答・番号のタグの設定（番地・型）を Hub で変えるときは、先に SCADA の担当者に処理を止めてもらい、受付中の実行が終わってから変える。変えた後は、SCADA で適用し直してから再開する。",
          ]
        : []),
      `- 要求は 1 分に ${perMinute} 回まで。超えると SCADA がこの処理を止め、人が再開するまで応答しない。`,
      ...(errorCode === undefined
        ? []
        : [
            ng === undefined
              ? "- `errorCode` は 0 に戻さない。前の失敗の番号が残っていることがある。"
              : "- `errorCode` は `ng` が 1 の間だけ見る。SCADA は 0 に戻さないので、前の番号が残っている。",
          ]),
    ].join("\n"),
    "### `done` の意味",
    (told
      ? "`done` は SCADA が受け取ったことだけを表します。どのバッチを受け取ったかは、`doneId` の番号で見ます。`done` だけを見て次へ進まないでください。前の要求への `done` が、次の要求の途中に遅れて届くことがあります。"
      : "`done` は SCADA が受け取ったことだけを表します。PLC は、`done` を見たら次のバッチへ進めます。") +
      "DB へは SCADA が後から送るので、DB に行があることまでは約束しません。SCADA の管理者が送るのをやめたとき、SCADA の PC のディスクが壊れたとき、SCADA を控えから戻したときは、`done` を返したバッチが DB に無いことがあります。DB に残ったかは、SCADA の画面か DB で確かめます。SCADA を控えから戻した後は、PLC の側の生産の記録と DB を突き合わせます。",
    ...(ng === undefined
      ? []
      : [
          "### 失敗が返ったとき（`ng`）",
          [
            "このバッチを SCADA が受け取ったことを、確かめられていません。**受け取っていない証拠ではありません**。前の要求への `ng` が遅れて届き、今のバッチはもう受け取り済みのこともあります。次のバッチへ進むと、このバッチは記録されないことがあります。",
            "",
            `1. ${errorCode === undefined ? "" : "`errorCode` を読む。それから"}要求を 0 にし、${zero} になるのを待つ。`,
            "2. 番号・値・PLC のバッファの読出し位置は、そのまま残す。",
            "3. **同じ番号・同じ値で**、もう一度要求する。受け取り済みでも 2 行にはならない。",
            errorCode === undefined
              ? "4. また `ng` なら、理由を SCADA の担当者に確かめる。"
              : "4. また `ng` なら、読んだ `errorCode` ごとに、5 章のとおりにする。2・6 は、調べずにくり返し送り直さない。分からないときは、SCADA の担当者に確かめる。",
            "",
            "**値を直すことと、記録をあきらめて次へ進むことは、PLC が自動で決めません。** 先に SCADA の担当者が、この番号を SCADA が受け取っていないことを、SCADA の画面（送る前の控えと DB の記録）で確かめます。受け取り済みなら、値を変えずに同じ番号で要求し直します。あきらめるときに、誰が決めて、どう残すかも先に決めておきます。",
          ].join("\n"),
        ]),
    "### 応答が返らないとき",
    [
      `要求を立ててから ${ANSWER_WAIT_SECONDS} 秒を目安に待ちます（実機で測って決めてください）。SCADA・Hub・通信が止まっている間は、応答は返りません。` +
        (told
          ? "`done` が 1 でも `doneId` が自分の番号と違う間は、返っていないものとして扱います。"
          : "") +
        (ng === undefined
          ? "この処理は `ng` を使わないので、**受け取れなかったときも、応答は返りません**。" +
            (errorCode === undefined
              ? ""
              : "`errorCode` だけで失敗と決めないでください。前の失敗の番号が残っていることがあります。`done` が返らなければ、待ち時間切れとして扱います。")
          : errorCode === undefined
            ? ""
            : "SCADA が `errorCode` を書けなかったときは `ng` も返らないので、待ち時間切れとして扱います。"),
      "",
      `1. 要求を 0 にし、${zero} なのを確かめる。`,
      "2. **同じ番号・同じ値で**、もう一度要求する。",
      told
        ? "3. 手順 3 の条件が全部そろうまで、次のバッチへ進まない。"
        : "3. `done` を見るまで、次のバッチへ進まない。",
      "",
      "SCADA が前の要求で受け取り済みでも、番号と値が同じなら 2 行にはならず、`done` を返します。何度か要求しても返らないときは、SCADA の担当者へ知らせます。" +
        (told
          ? "`doneId` が自分の番号と同じになるまで進まなければ、前の要求への応答が遅れて届いても、取り違えません。"
          : "先に次のバッチへ進むと、まだ受け取っていないバッチを済みと読み違えることがあります。"),
    ].join("\n"),
    ...(told
      ? []
      : [
          "### 済んだ番号を使わないことの制約",
          [
            "この処理には、どの番号を受け取ったかを返す信号（`doneId`）がありません。次の 2 つが残ります。",
            "",
            "- 通信が切れて戻ったときなどに、前の要求への `done` が、次のバッチの要求の途中に遅れて届くことがある。PLC は受け取り済みと読み違え、**そのバッチは記録されない**。まれだが、SCADA からは分からない。PLC の側の生産の記録と DB を、定期に突き合わせる。",
            `- 要求が無いのに ${ng === undefined ? "`done` が" : "`done` か `ng` が"} 1 のまま残っても、SCADA は 0 に戻さない。次の要求を立てずに、SCADA の担当者へ知らせる。`,
            "",
            "避けるには、SCADA の担当者に `doneId` を足してもらいます（番号は 16 bit か 32 bit の整数にします）。",
          ].join("\n"),
        ]),
    "## 5. 失敗の番号（`errorCode`）",
    ...(errorCode === undefined
      ? ["この処理では使いません。失敗の理由は、SCADA の画面で見ます。"]
      : [
          table(["値", "意味", "PLC の側ですること"], errorCodes(told)),
          "DB が止まっているだけなら失敗になりません。SCADA が控え、戻ってから記録します。",
          "要求し直すときも、同じバッチなら番号を変えません。",
          ...(ng === undefined
            ? [
                "この処理は `ng` を使わないので、`errorCode` は理由を調べるための参考です。今の要求の失敗とは限りません。",
              ]
            : []),
        ]),
    "## 6. PLC に溜める場合",
    "SCADA・Hub・通信が止まっている間のバッチも残したいときだけ、PLC にバッファを作ります。要らなければ、この章は読み飛ばしてください。",
    [
      "- 停電保持の領域に、中身を全部書いてから書込み位置を進める。" +
        (told ? "手順 3 の条件が全部そろってから" : "`done` を見てから") +
        "、読出し位置だけを進めて消す。",
      "- 通番だけの番号は、PLC の交換・初期化や古いバックアップの復元で、前の番号に戻って重なる。そのたびに進める「世代」を頭に付ける。バックアップを戻すと世代も戻るので、前に使った最大の世代を PLC の外にも控えておき、それより大きくする。" +
        generations(idType, told),
      "- 溜めた分は、SCADA が付ける時刻が実際より遅くなる。完成した時刻を、記録する値に入れる（年月日と時分秒の整数 2 つなど）。並べ替えには通番を使う。",
      "- 満杯のときに、次のバッチを止めるか、どちらを捨てて何件捨てたかを残すかを、先に決める。",
    ].join("\n"),
    ...(told
      ? [
          "## 7. 使い始める前に確かめること",
          "番号の照合は、次の全部が成り立つときだけ、取り違えを防ぎます。SCADA は自動では確かめられないので、PLC と SCADA の担当者で確かめて印を付けてください。",
          [
            "- [ ] 番号と `doneId` のタグに、Hub でスケーリングを設定していない。",
            "- [ ] `doneId` の番地が、番号やほかの信号の番地と、一部でも重なっていない。",
            ...(idType === "i16" || idType === "u16"
              ? []
              : [
                  "- [ ] 番号が 32 bit（2 ワード）なら、**書込みの途中の値で読まれない**。PLC が `doneId` を比べるときと、SCADA が番号を読むときの両方で、2 つのワードが別々の番号のものにならないことを、実機で確かめる。確かめられなければ、番号の照合で守れているとは扱わない。",
                ]),
            "- [ ] 番号の決め方が、0 を使わず、PLC の交換・初期化の後も、PLC に古いバックアップを戻した後も、前に使った番号に戻らない。",
            [
              "- [ ] 応答が返る前に通信を切って戻したとき、次の順になる。",
              "  1. 要求が 1 のままの間は、途切れる前の要求の結果は返らない（途切れが短く、SCADA が気付かなければ、返ることもある）。PLC は次のバッチへ進まない。",
              `  2. 待ち時間の後に要求を 0 にすると、${zero} になる。`,
              "  3. 同じ番号・同じ値で要求し直すと、手順 3 の条件が全部そろい、DB の行は 1 件だけになる。",
            ].join("\n"),
          ].join("\n"),
        ]
      : []),
  ];
  return `${parts.join("\n\n")}\n`;
}

/** ファイル名に使えない文字は `_` にする。 */
export function batchSignalSheetFileName(name: string): string {
  // eslint-disable-next-line no-control-regex
  const safe = name.replace(/[\\/:*?"<>|\u0000-\u001F]/g, "_").trim();
  return `信号表-${safe || "バッチ記録"}.md`;
}
