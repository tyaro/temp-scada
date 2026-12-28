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
    });
    expect(second.name).not.toBe(first.name);
    expect(isBatchRecord(first) && isBatchRecord(second)).toBe(true);
    const copy = duplicateAutomation(project.automations!, first, id(3));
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
    expect(sheet.match(/^\| [1-7] \| .* \| .* \|$/gm)).toHaveLength(9);
    expect(sheet).not.toContain("渡す前に直すこと");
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
    expect(only).not.toContain("`ng`");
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
