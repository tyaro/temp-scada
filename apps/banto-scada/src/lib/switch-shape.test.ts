import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import cases from "../../../../examples/switch-cases.json";
import { parseProject, serializeProject, type Project } from "./project";
import type { EquipmentSlot } from "./equipment";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import { switchPlan } from "./switch-shape";
import { canFlip } from "./flip";
import { shapeSlotNames } from "./shape-bindings";
import { applyCommand } from "./editor";
import { objectFormCommand } from "./designer/forms/object-form";
import { objectFormValues } from "./designer/numeric-properties";

it.each(cases)("switch contract: $name", ({ target, valid, object }) => {
  const value = structuredClone(sample),
    node = target
      .split("/")
      .slice(1)
      .reduce((node, key) => node[key], value as any);
  node.push(object);
  if (valid)
    expect(
      parseProject(serializeProject(parseProject(JSON.stringify(value)))),
    ).toEqual(value);
  else expect(() => parseProject(JSON.stringify(value))).toThrow();
});

const good = (value: boolean | number) =>
  ({
    state: "good",
    label: "",
    text: String(value),
    value:
      typeof value === "boolean"
        ? { type: "bool", value }
        : { type: "number", value },
  }) as unknown as SlotPresentation;

const mode: EquipmentSlot = {
  name: "mode",
  type: "state",
  direction: "read",
  write: {
    label: "運転モード",
    buttons: [
      { label: "手動", value: 0 },
      { label: "自動", value: 1 },
      { label: "カスケード", value: 2 },
    ],
  },
} as EquipmentSlot;
const shape = {
  slotBinding: { slotName: "mode" },
  direction: "row" as const,
};

describe("switchPlan", () => {
  it("divides the rectangle into equal buttons along the direction", () => {
    const row = switchPlan(shape, 300, 30, mode, good(1));
    expect(row.kind).toBe("buttons");
    if (row.kind !== "buttons") return;
    expect(row.cells.map((cell) => [cell.x, cell.y, cell.width])).toEqual([
      [0, 0, 100],
      [100, 0, 100],
      [200, 0, 100],
    ]);
    const column = switchPlan(
      { ...shape, direction: "column" },
      60,
      90,
      mode,
      good(1),
    );
    if (column.kind !== "buttons") throw new Error("buttons");
    expect(column.cells.map((cell) => [cell.y, cell.height])).toEqual([
      [0, 30],
      [30, 30],
      [60, 30],
    ]);
  });

  it("lights the button whose value is the Good value", () => {
    const plan = switchPlan(shape, 300, 30, mode, good(1));
    if (plan.kind !== "buttons") throw new Error("buttons");
    expect(plan.cells.map((cell) => cell.label)).toEqual([
      "手動",
      "自動",
      "カスケード",
    ]);
    expect(plan.cells.map((cell) => cell.lit)).toEqual([false, true, false]);
    expect(plan.unavailable).toBe(false);
    expect(plan.heading).toBe("運転モード");
  });

  it("lights nothing when the Good value matches no button", () => {
    const plan = switchPlan(shape, 300, 30, mode, good(7));
    if (plan.kind !== "buttons") throw new Error("buttons");
    expect(plan.cells.some((cell) => cell.lit)).toBe(false);
    expect(plan.unavailable).toBe(false);
  });

  it("lights nothing and marks unavailable when the value is not Good", () => {
    for (const display of [slotPresentation("stale"), undefined]) {
      const plan = switchPlan(shape, 300, 30, mode, display);
      if (plan.kind !== "buttons") throw new Error("buttons");
      expect(plan.cells.some((cell) => cell.lit)).toBe(false);
      expect(plan.unavailable).toBe(true);
    }
  });

  it("matches a bool slot by its boolean value", () => {
    const run: EquipmentSlot = {
      name: "run",
      type: "bool",
      direction: "read",
      write: {
        label: "運転",
        buttons: [
          { label: "運転", value: true },
          { label: "停止", value: false },
        ],
      },
    } as EquipmentSlot;
    const plan = switchPlan(
      { slotBinding: { slotName: "run" }, direction: "row" },
      100,
      20,
      run,
      good(false),
    );
    if (plan.kind !== "buttons") throw new Error("buttons");
    expect(plan.cells.map((cell) => cell.lit)).toEqual([false, true]);
  });

  it("shows only the heading without equipment or write.buttons", () => {
    expect(switchPlan(shape, 300, 30, undefined, undefined)).toEqual({
      kind: "placeholder",
      heading: "mode",
    });
    const readOnly = { ...mode, write: undefined };
    expect(switchPlan(shape, 300, 30, readOnly, good(1))).toEqual({
      kind: "placeholder",
      heading: "mode",
    });
    const inputOnly = {
      ...mode,
      write: { label: "運転モード", input: { min: 0, max: 2 } },
    };
    expect(switchPlan(shape, 300, 30, inputOnly, good(1))).toEqual({
      kind: "placeholder",
      heading: "運転モード",
    });
  });
});

describe("switch editing", () => {
  const definitionId = sample.symbols[0].id;
  const project = () => parseProject(JSON.stringify(sample)) as Project;

  it("is placed only inside a Symbol definition on a bool or state slot", () => {
    const next = applyCommand(
      project(),
      {
        type: "add",
        kind: "switch",
        screenId: sample.screens[0].id,
        definitionId,
      } as never,
      "edit",
    );
    const placed = next.symbols[0].objects.at(-1)!;
    expect(placed.shape).toEqual({
      type: "switch",
      slotBinding: { slotName: "running" },
      direction: "row",
      style: { fontSize: 12, fontWeight: "normal" },
    });
    expect(() =>
      applyCommand(
        project(),
        {
          type: "add",
          kind: "switch",
          screenId: sample.screens[0].id,
        } as never,
        "edit",
      ),
    ).toThrow();
  });

  it("keeps reading direction and declares its slot", () => {
    const shape = {
      type: "switch",
      slotBinding: { slotName: "running" },
      direction: "row",
      style: { fontSize: 12, fontWeight: "normal" },
    } as const;
    expect(canFlip({ shape })).toBe(false);
    expect(shapeSlotNames(shape)).toEqual(["running"]);
  });

  it("round-trips the Inspector form", () => {
    let next = applyCommand(
      project(),
      {
        type: "add",
        kind: "switch",
        screenId: sample.screens[0].id,
        definitionId,
      } as never,
      "edit",
    );
    const selected = next.symbols[0].objects.at(-1)!;
    const values = objectFormValues(selected, true);
    expect(values).toMatchObject({
      switchSlot: "running",
      switchDirection: "row",
      switchFontSize: "12",
      switchFontWeight: "normal",
    });
    const form = new Map(Object.entries(values));
    form.set("switchDirection", "column");
    form.set("switchFontWeight", "bold");
    form.set("switchFontSize", "16");
    next = applyCommand(
      next,
      {
        ...objectFormCommand(
          {
            get: (key: string) => form.get(key) ?? null,
            has: (key: string) => form.has(key),
          },
          {
            screenId: definitionId,
            readSlots: next.symbols[0].readSlots as never,
            definition: true,
            selected,
          },
        ),
        definitionId,
      } as never,
      "edit",
    );
    expect(next.symbols[0].objects.at(-1)!.shape).toEqual({
      type: "switch",
      slotBinding: { slotName: "running" },
      direction: "column",
      style: { fontSize: 16, fontWeight: "bold" },
    });
    form.set("switchSlot", "current");
    expect(() =>
      objectFormCommand(
        {
          get: (key: string) => form.get(key) ?? null,
          has: (key: string) => form.has(key),
        },
        {
          screenId: definitionId,
          readSlots: next.symbols[0].readSlots as never,
          definition: true,
          selected,
        },
      ),
    ).toThrow();
  });
});
