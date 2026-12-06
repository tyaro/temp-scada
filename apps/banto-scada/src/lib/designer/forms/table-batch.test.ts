import { describe, expect, it } from "vitest";
import sample from "../../../../../../examples/instrument-faceplate.project.json";
import { applyCommand } from "../../editor";
import { parseProject, type TableShape } from "../../project";
import {
  tableActionBand,
  tableActionBoxes,
  tableCellBoxes,
  tableGridHeight,
  tableSelectableRows,
} from "../../table";
import { objectFormValues } from "../numeric-properties";
import { objectFormCommand } from "./object-form";
import {
  TABLE_BATCH_FIELD,
  parseTableBatch,
  readTableBatchDraft,
  tableBatchColumnOptions,
  tableBatchSlotOptions,
  type TableBatchDraft,
} from "./table-batch";

// #312 W4b（screen-write-entry §6）: 画面直下の表の「行を選んで一括」の欄と描画の位置。

const BATCH_TABLE = "0199f900-0000-7000-8000-000000000602";

function sampleTable() {
  const project = parseProject(JSON.stringify(sample));
  const object = project.screens[0].objects.find((o) => o.id === BATCH_TABLE)!;
  return { project, object, shape: object.shape as TableShape };
}

function formOf(draft: TableBatchDraft, values: Record<string, string>) {
  const data = new Map(Object.entries(values));
  data.set(TABLE_BATCH_FIELD, JSON.stringify(draft));
  return {
    get: (key: string) => data.get(key) ?? null,
    has: (key: string) => data.has(key),
  };
}

describe("table batch fields (#312 W4b)", () => {
  it("reads the sample's select and actions into the draft", () => {
    const { object } = sampleTable();
    const values = objectFormValues(object, false);
    expect(readTableBatchDraft(values[TABLE_BATCH_FIELD])).toEqual({
      column: "0",
      actions: [
        { label: "MAN にする", slotName: "mode", buttonIndex: "0" },
        { label: "AUTO にする", slotName: "mode", buttonIndex: "1" },
      ],
    });
    // Symbol 定義の表には欄を出さない。
    expect(objectFormValues(object, true)[TABLE_BATCH_FIELD]).toBeUndefined();
  });

  it("applies an edited draft and drops both when the column is cleared", () => {
    const { project, object } = sampleTable();
    const context = {
      screenId: project.screens[0].id,
      definition: false,
      selected: object,
    };
    const values = objectFormValues(object, false);
    const shapeAfter = (draft: TableBatchDraft) =>
      applyCommand(
        project,
        objectFormCommand(formOf(draft, values), context),
        "edit",
      ).screens[0].objects.find((o) => o.id === BATCH_TABLE)!
        .shape as TableShape;
    const edited = shapeAfter({
      column: "0",
      actions: [{ label: " 手動 ", slotName: "mode", buttonIndex: "0" }],
    });
    expect(edited.select).toEqual({ column: 0 });
    expect(edited.actions).toEqual([
      { label: "手動", slotName: "mode", buttonIndex: 0 },
    ]);
    const cleared = shapeAfter({
      column: "",
      actions: [{ label: "手動", slotName: "mode", buttonIndex: "0" }],
    });
    expect(cleared.select).toBeUndefined();
    expect(cleared.actions).toBeUndefined();
    // 値のある列は W4a の検査で拒まれる。
    expect(() =>
      shapeAfter({
        column: "2",
        actions: [{ label: "手動", slotName: "mode", buttonIndex: "0" }],
      }),
    ).toThrow("表の選択の列のセルにはタグ・slotを持てません");
  });

  it.each([
    [{ column: "0", actions: [] }, "一括のボタンを1つ以上足してください"],
    [{ column: "3", actions: [] }, "行を選ぶ列が表の外です"],
    [
      {
        column: "0",
        actions: [{ label: "  ", slotName: "mode", buttonIndex: "0" }],
      },
      "一括のボタン1の見出しを入力してください",
    ],
    [
      {
        column: "0",
        actions: [
          { label: "あ".repeat(17), slotName: "mode", buttonIndex: "0" },
        ],
      },
      "16文字まで",
    ],
    [
      {
        column: "0",
        actions: [{ label: "A", slotName: "", buttonIndex: "0" }],
      },
      "一括のボタン1のslotを選択してください",
    ],
    [
      {
        column: "0",
        actions: [{ label: "A", slotName: "mode", buttonIndex: "4" }],
      },
      "一括のボタン1のボタンを選択してください",
    ],
  ] as [TableBatchDraft, string][])("rejects %j", (draft, message) => {
    expect(() => parseTableBatch(formOf(draft, {}), 3)).toThrow(message);
  });

  it("lists columns with a reason and the slots that have write buttons", () => {
    const { project, shape } = sampleTable();
    expect(tableBatchColumnOptions(shape)).toEqual([
      { column: 0, label: "1列目" },
      { column: 1, label: "2列目", reason: "機器の行のセルに文字があります" },
      { column: 2, label: "3列目", reason: "タグ・slotのセルがあります" },
    ]);
    expect(tableBatchSlotOptions(shape, project)).toEqual([
      {
        slotName: "mode",
        label: expect.stringContaining("mode"),
        buttons: ["MAN", "AUTO", "CAS"],
      },
    ]);
  });

  it("draws the action band inside the placement under the grid", () => {
    const { object, shape } = sampleTable();
    if (!("width" in object)) throw new Error("table has a size");
    const band = tableActionBand(shape, object.height);
    expect(band).toBe(14 * 2 + 6);
    expect(tableGridHeight(shape, object.height)).toBe(object.height - band);
    const cells = tableCellBoxes(shape, object.width, object.height);
    const bottom = Math.max(...cells.map((box) => box.y + box.height));
    expect(bottom).toBe(object.height - band);
    const actions = tableActionBoxes(shape, object.width, object.height);
    expect(actions.map((a) => a.label)).toEqual(["MAN にする", "AUTO にする"]);
    for (const action of actions) {
      expect(action.y).toBeGreaterThanOrEqual(bottom);
      expect(action.y + action.height).toBe(object.height);
      expect(action.x).toBeGreaterThanOrEqual(0);
      expect(action.x + action.width).toBeLessThanOrEqual(object.width + 1e-9);
    }
    expect(tableSelectableRows(shape)).toEqual([false, true, true]);
    // 一括のボタンの無い表は帯を持たない。
    const { actions: _, select: __, ...plain } = shape;
    expect(tableActionBand(plain, object.height)).toBe(0);
    // 帯は配置の高さの半分まで。
    expect(tableActionBand(shape, 40)).toBe(20);
  });
});
