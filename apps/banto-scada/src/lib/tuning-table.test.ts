import { describe, expect, it } from "vitest";
import type { EquipmentSlot } from "./equipment";
import type { SlotPresentation } from "./slot-presentation";
import type { EquipmentContext } from "./symbol-slots";
import { equipmentTuningTable, isBasicTuningSlot } from "./tuning-table";

// チューニングの窓の項目の表（instrument-faceplate §3、#311 F5a）。
const slot = (
  name: string,
  type: EquipmentSlot["type"],
  extra: Partial<EquipmentSlot> = {},
): EquipmentSlot => ({ name, type, direction: "read", ...extra });
const slots: EquipmentSlot[] = [
  slot("status", "state", {
    description: "運転の状態",
    stateDisplay: {
      source: "value",
      rows: [{ match: 0, text: "正常", color: "#16a34a" }],
      otherwise: { text: "異常", color: "#dc2626" },
    },
  }),
  slot("pv", "number", {
    label: "PV",
    description: "測定値",
    scale: { min: 0, max: 200, unit: "℃", decimals: 1 },
  }),
  slot("p", "number", {
    write: { label: "比例帯", input: { min: 0, max: 999 } },
  }),
  slot("diag", "number"),
  slot("unused", "number", { scale: { min: 0, max: 1 } }),
];
function good(value: number): SlotPresentation {
  return {
    state: "good",
    label: "Good",
    text: String(value),
    value: { type: "number", value },
    provenance: {
      catalogRevision: 1,
      runId: 1,
      collectionMode: "configured",
      valueSource: "real",
      sourceTimestampMs: 0,
    },
  };
}
function context(
  typeSlots: EquipmentSlot[],
  values: Record<string, number> = {},
): EquipmentContext {
  return {
    equipmentTypes: [{ id: "t", name: "計器", slots: typeSlots }],
    equipment: [
      {
        id: "e",
        typeId: "t",
        code: "TIC-1",
        name: "温度",
        bindings: typeSlots
          .filter((item) => item.name !== "unused")
          .map((item) => ({
            slotName: item.name,
            externalName: item.name === "diag" ? null : `tag.${item.name}`,
          })),
      },
    ],
    readSlot: (_id, slotName) =>
      slotName in values ? good(values[slotName]) : unavailable(),
  };
}
function unavailable(): SlotPresentation {
  return { state: "disconnected", label: "未接続", text: "取得不能" };
}

describe("equipmentTuningTable", () => {
  it("基本は scale と write.input を持つ採用 slot、全体は採用した全 slot を宣言の順で出す", () => {
    const table = equipmentTuningTable(
      "e",
      context(slots, { status: 0, pv: 12.345, p: 30 }),
    )!;
    expect(table.initialTab).toBe("basic");
    expect(table.basic.map((row) => [row.no, row.name])).toEqual([
      [1, "pv"],
      [2, "p"],
    ]);
    expect(table.all.map((row) => row.name)).toEqual([
      "status",
      "pv",
      "p",
      "diag",
    ]);
    const [status, pv, p, diag] = table.all;
    expect(status).toMatchObject({ value: "正常", description: "運転の状態" });
    expect(pv).toMatchObject({ label: "PV", value: "12.3", unit: "℃" });
    expect(p.label).toBe("比例帯");
    expect(p.unit).toBeUndefined();
    expect(diag).toMatchObject({ label: "diag", state: "unassigned" });
    expect(diag.description).toBeUndefined();
  });
  it("Good でない値は表示の規則のまま、単位を付けない", () => {
    const table = equipmentTuningTable("e", context(slots))!;
    const pv = table.all.find((row) => row.name === "pv")!;
    expect(pv).toMatchObject({ value: "取得不能", state: "disconnected" });
    expect(pv.unit).toBeUndefined();
  });
  it("scale を持つ slot が無い機器は全体が既定", () => {
    const table = equipmentTuningTable(
      "e",
      context([slot("run", "bool"), slot("count", "number")]),
    )!;
    expect(table.initialTab).toBe("all");
    expect(table.basic).toEqual([]);
    expect(table.all).toHaveLength(2);
  });
  it("機器が無ければ undefined", () => {
    expect(equipmentTuningTable("missing", context(slots))).toBeUndefined();
  });
  it("isBasicTuningSlot", () => {
    expect(isBasicTuningSlot(slots[0])).toBe(false);
    expect(isBasicTuningSlot(slots[1])).toBe(true);
    expect(isBasicTuningSlot(slots[2])).toBe(true);
    expect(isBasicTuningSlot(slots[3])).toBe(false);
  });
});
