import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import {
  duplicateAutomation,
  isPlaceholderTag,
  newAutomation,
  newBatchHandshake,
} from "./automations";
import {
  batchSignalSheet,
  batchSignalSheetFileName,
  isBatchRecord,
  type BatchRecordAutomation,
} from "./batch-signal-sheet";
import { applyCommand } from "./editor";
import { parseProject } from "./project";

const id = (n: number) =>
  `0199f6a1-0000-7000-8000-${n.toString().padStart(12, "0")}`;
const LINE: BatchRecordAutomation = {
  id: id(1),
  name: "1号機の記録",
  enabled: true,
  trigger: { kind: "risingEdge", tag: "L1.REQ" },
  handshake: {
    done: "L1.DONE",
    ng: "L1.NG",
    errorCode: "L1.ERR",
    requestOffTimeoutMs: 15_000,
  },
  action: {
    kind: "batchRecord",
    command: "batch_log",
    batchId: "L1.LOT",
    values: [
      { column: "speed", tag: "L1.SPEED" },
      { column: "temp", tag: "L1.TEMP" },
    ],
  },
  limit: { perMinute: 12 },
};
const TAGS = [
  ["L1.REQ", "bit"],
  ["L1.DONE", "bit"],
  ["L1.NG", "bit"],
  ["L1.ERR", "i16"],
  ["L1.LOT", "u32"],
  ["L1.SPEED", "f32"],
  ["L1.TEMP", "i16"],
].map(([externalName, type]) => ({ externalName, type }));
const lineOf = (sheet: string, tag: string) =>
  sheet.split("\n").find((line) => line.includes(`| \`${tag}\` |`));

describe("テンプレート「バッチ記録（ハンドシェイク）」", () => {
  it("応答の欄がそろった処理を、無効で作る。続けて足しても検査を通る", () => {
    let project = parseProject(JSON.stringify(sample));
    for (const n of [1, 2]) {
      const automation = newBatchHandshake(project.automations ?? [], id(n));
      project = applyCommand(
        project,
        { type: "add-automation", automation },
        "edit",
      );
    }
    const [first, second] = project.automations!;
    expect(first.enabled).toBe(false);
    expect(first.handshake).toMatchObject({
      done: "TAG.DONE",
      ng: "TAG.NG",
      errorCode: "TAG.ERROR_CODE",
      doneId: "TAG.DONE_ID",
    });
    expect(second.handshake?.doneId).toBe("TAG.DONE_ID2");
    expect(second.name).not.toBe(first.name);
    expect(isBatchRecord(first) && isBatchRecord(second)).toBe(true);
    const copy = duplicateAutomation(project.automations!, first, id(3));
    expect(copy.handshake?.doneId).toBe("TAG.DONE_ID3");
    // 入れた名前はどれも仮の名前と分かる。
    for (const row of [newAutomation([], id(4)), first, second, copy]) {
      const tags = JSON.stringify(row).match(/TAG\.[A-Z_0-9]+/g)!;
      expect(tags.filter((tag) => !isPlaceholderTag(tag))).toEqual([]);
    }
    expect(isPlaceholderTag("PLC.TAG.DONE")).toBe(false);
  });
});

describe("PLC 向けの信号表", () => {
  it("処理のタグ・列・設定が、そのまま載る", () => {
    const sheet = batchSignalSheet(LINE, TAGS);
    expect(sheet).toContain("# バッチ記録の信号表: 1号機の記録");
    for (const { externalName } of TAGS)
      expect(lineOf(sheet, externalName), externalName).toBeDefined();
    expect(lineOf(sheet, "L1.REQ")).toMatch(/要求 .* PLC → SCADA \| bit/);
    expect(lineOf(sheet, "L1.DONE")).toMatch(/done.* SCADA → PLC \| bit/);
    expect(lineOf(sheet, "L1.ERR")).toContain("16 bit 整数（符号あり）");
    expect(lineOf(sheet, "L1.TEMP")).toBe(
      "| 2 | `L1.TEMP` | 16 bit 整数（符号あり） | `temp` |",
    );
    expect(sheet).toContain("15 秒以内");
    expect(sheet).toContain("1 分に 12 回まで");
    expect(sheet).toContain("| DB Command | `batch_log` |");
    expect(sheet.match(/^\| [1-7] \| .* \| .* \|$/gm)).toHaveLength(9);
    expect(sheet).not.toContain("渡す前に直すこと");
  });

  it("ng と errorCode の有無ごとに、失敗した後の動きを書く", () => {
    const { done, ng, errorCode, requestOffTimeoutMs } = LINE.handshake;
    const sheetOf = (use: { ng?: string; errorCode?: string }) =>
      batchSignalSheet(
        { ...LINE, handshake: { done, requestOffTimeoutMs, ...use } },
        TAGS,
      );
    const all = sheetOf({ ng, errorCode });
    const flag = sheetOf({ ng });
    const code = sheetOf({ errorCode });
    const none = sheetOf({});
    for (const sheet of [all, flag, code, none]) {
      expect(sheet).toContain("次のバッチへ進むのは、`done` を見たときだけ");
      expect(sheet).toContain("DB に行があることまでは約束しません");
    }
    for (const sheet of [all, flag]) {
      expect(sheet).toContain("### 失敗が返ったとき");
      // 遅れて届いた前の `ng` かもしれないので、未受付と決めず、値も変えさせない。
      expect(sheet).toContain("受け取っていない証拠ではありません");
      expect(sheet).not.toContain("このバッチを受け取っていません");
      expect(sheet).toContain("読出し位置は、そのまま残す");
      expect(sheet).toContain("3. **同じ番号・同じ値で**、もう一度要求する");
      expect(sheet).toContain("受け取り済みなら、値を変えずに");
      expect(sheet).not.toContain("受け取れなかったときも、応答は返りません");
    }
    expect(all).toContain("2・6 は、調べずにくり返し送り直さない");
    expect(all).toContain("`ng` も返らないので、待ち時間切れ");
    expect(flag).toContain("理由を SCADA の担当者に確かめる");
    expect(flag).not.toContain("5 章のとおり");
    for (const sheet of [code, none]) {
      expect(sheet).not.toContain("失敗が返ったとき");
      expect(sheet).toContain("受け取れなかったときも、応答は返りません");
    }
    expect(code).toContain("`errorCode` だけで失敗と決めないでください");
    expect(code).toContain("今の要求の失敗とは限りません");
    expect(none).not.toContain("だけで失敗と決めない");
  });

  it("番号の範囲は、番号のタグの型に合わせる", () => {
    const sheetOf = (type: string | null) =>
      batchSignalSheet(
        LINE,
        type === null
          ? null
          : TAGS.map((tag) =>
              tag.externalName === "L1.LOT" ? { ...tag, type } : tag,
            ),
      );
    expect(sheetOf("u16")).toContain("0〜65535 に");
    expect(sheetOf("u32")).toContain("0〜4294967295 に");
    expect(sheetOf("i16")).toContain("-32768〜32767 に");
    expect(sheetOf("u64")).toContain("0〜9007199254740991 に");
    expect(sheetOf("string")).toContain("番号は文字列なので");
    expect(sheetOf(null)).toContain("タグの型の範囲と、9007199254740991");
  });

  const withDoneId = (
    type: string | null,
    use: { ng?: string; errorCode?: string } = {
      ng: "L1.NG",
      errorCode: "L1.ERR",
    },
  ) =>
    batchSignalSheet(
      {
        ...LINE,
        handshake: {
          done: "L1.DONE",
          doneId: "L1.DONE_ID",
          requestOffTimeoutMs: 15_000,
          ...use,
        },
      },
      type === null
        ? null
        : [
            ...TAGS.filter((tag) => tag.externalName !== "L1.LOT"),
            { externalName: "L1.LOT", type },
            { externalName: "L1.DONE_ID", type },
          ],
    );

  it("済んだ番号を使うと、番号が合うまで次へ進まないと書く", () => {
    const sheet = withDoneId("u32");
    expect(lineOf(sheet, "L1.DONE_ID")).toMatch(
      /doneId.* SCADA → PLC \| 32 bit 整数（符号なし）/,
    );
    expect(sheet).not.toContain("渡す前に直すこと");
    expect(sheet).toMatch(
      /2\. SCADA: .*`doneId` に控えた番号を書く。\*\*その書込みが受理されてから\*\*、`done` を 1/,
    );
    expect(sheet).toContain("先に `errorCode` を読み、それから要求を 0 に");
    expect(sheet).toContain("1. `errorCode` を読む。それから要求を 0 に");
    // 番号の違う古い `done` を、応答と読ませない。
    expect(sheet).not.toContain("応答を見たら");
    expect(sheet).toContain("（または `ng` が 1 なら）、要求を 15 秒以内");
    expect(sheet).toContain(
      "**`done` が 1、`ng` が 0、`doneId` が自分の番号と同じ** の全部",
    );
    // 番号を見ないで進める書き方が残っていない。
    expect(sheet).not.toContain("`done` を見たときだけ");
    expect(sheet).not.toContain("`done` を見たら次のバッチへ進めます");
    expect(sheet).not.toContain("`done` を見るまで");
    expect(sheet).not.toContain("`done` を見てから");
    expect(sheet).not.toContain("済んだ番号を使わないことの制約");
    for (const text of [
      "番号に 0 を使わない",
      "番号の全部で、重ならない",
      "同じ番号の値も、後から変えない",
      "書込みの途中の値で読まれない",
      "スケーリングを設定していない",
      "一部でも重なっていない",
      "・番号が 0",
      "PLC に古いバックアップを戻しても",
      "DB の行は 1 件だけ",
      "0 に戻す",
    ])
      expect(sheet, text).toContain(text);
    // `ng` を使わない処理では、条件にも出さない。
    const only = withDoneId("u32", {});
    expect(only).toContain("**`done` が 1、`doneId` が自分の番号と同じ**");
    expect(only).not.toContain("`ng` が");
    expect(only).not.toContain("失敗が返ったとき");
  });

  it("済んだ番号の範囲と世代は、型に入る形で書く", () => {
    expect(withDoneId("u32")).toContain("1〜4294967295 に");
    expect(withDoneId("u32")).toContain("世代は 1〜428）");
    expect(withDoneId("i32")).toContain("世代は 1〜213）");
    expect(213 * 10_000_000 + 9_999_999).toBeLessThanOrEqual(2 ** 31 - 1);
    expect(428 * 10_000_000 + 9_999_999).toBeLessThanOrEqual(2 ** 32 - 1);
    expect(withDoneId("u16")).toContain("約 65 日で使い切る");
    expect(withDoneId("i16")).toContain("約 32 日で使い切る");
    expect(withDoneId("i16")).not.toContain("2 ワード");
    for (const type of ["i16", "u16", "i32", "u32", null])
      expect(withDoneId(type)).not.toContain("2^32");
    expect(withDoneId(null)).toContain("16 bit か 32 bit の整数にし");
    for (const type of ["i64", "string"]) {
      const sheet = withDoneId(type);
      expect(sheet).toContain("型が合っていません");
      expect(sheet).toContain("直すまで、番号の範囲は決まらない");
      expect(sheet).toContain("直すまで、番号の形を決めない");
      expect(sheet).not.toMatch(/2\^32|10,000,000|9007199254740991/);
    }
  });

  it("済んだ番号を使わない処理には、残る取り違えを書く", () => {
    const sheet = batchSignalSheet(LINE, TAGS);
    expect(sheet).toContain("### 済んだ番号を使わないことの制約");
    expect(sheet).toContain("**そのバッチは記録されない**");
    expect(sheet).not.toContain("## 7.");
  });

  it("使わない応答の信号は、手順にも出さない", () => {
    const only = batchSignalSheet(
      {
        ...LINE,
        handshake: { done: "L1.DONE", requestOffTimeoutMs: 1500 },
        limit: undefined,
      },
      TAGS,
    );
    expect(only).not.toContain("受け取れないときは");
    expect(only).toContain("この処理では使いません");
    expect(only).toContain("1.5 秒以内");
    expect(only).toContain("1 分に 60 回まで");
    const { errorCode: _, ...noCode } = LINE.handshake;
    const flag = batchSignalSheet({ ...LINE, handshake: noCode }, TAGS);
    expect(flag).toContain("受け取れないときは、`ng` を 1 にする。");
    expect(flag).not.toContain("`errorCode` を読む");
  });

  it("仮の名前・一覧に無いタグ・一覧を読めないことを、渡す前に言う", () => {
    const row = newBatchHandshake([], id(1));
    if (!isBatchRecord(row)) throw new Error("not a batch");
    const blank = batchSignalSheet(row, null);
    expect(blank).toContain("仮の名前のままのタグがあります: `TAG.REQUEST`");
    expect(blank).toContain("タグ一覧を読めていませんでした");
    expect(lineOf(blank, "TAG.DONE")).toContain("未確認");
    const short = batchSignalSheet(LINE, TAGS.slice(0, -1));
    expect(short).toContain("タグ一覧に無いタグがあります: `L1.TEMP`");
    expect(lineOf(short, "L1.TEMP")).toContain("タグ一覧に無い");
  });

  it("名前の記号で、表や見出しを壊さない", () => {
    const sheet = batchSignalSheet(
      {
        ...LINE,
        name: "<b>#1|A</b>",
        action: {
          ...LINE.action,
          values: [
            { column: "a", tag: "A|B" },
            { column: "b", tag: "C`D" },
            { column: "c", tag: "E " },
          ],
        },
      },
      null,
    );
    expect(sheet).toContain("\\<b\\>\\#1\\|A");
    expect(sheet).toContain("| `A\\|B` |");
    expect(sheet).toContain("| ``C`D`` |");
    expect(sheet).toContain("| ` E  `（前後の空白も名前の一部） |");
    expect(batchSignalSheetFileName('1/2: "A"')).toBe("信号表-1_2_ _A_.md");
    expect(batchSignalSheetFileName(" ")).toBe("信号表-バッチ記録.md");
  });
});
