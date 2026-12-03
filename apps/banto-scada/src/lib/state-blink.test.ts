import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import cases from "../../../../examples/state-blink-cases.json";
import { parseProject, serializeProject, type ScreenObject } from "./project";
import type { EquipmentSlot } from "./equipment";
import { evaluateSlotState } from "./slot-state";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import { presentScreenBool } from "./screen-bool-display";
import { resolveScreenStatePaint, slotStatePaint } from "./state-color";
import { screenJunctions } from "./line-junction";
import { tableCellView } from "./table-cell-slot";
import { blinkOffColor, stateBlinkOf } from "./state-blink";
import type { NumericReading } from "./tag-presentation";

/** Sets `value` at a JSON pointer; an index one past an array's end appends. */
function setAt(root: unknown, pointer: string, value: unknown) {
  const keys = pointer.split("/").slice(1);
  const last = keys.pop()!;
  const parent = keys.reduce((node: any, key) => node[key], root as any);
  if (Array.isArray(parent)) parent[Number(last)] = value;
  else parent[last] = value;
}

it.each(cases)("state blink contract: $name", ({ valid, set }) => {
  const value = structuredClone(sample);
  for (const [pointer, change] of set as [string, unknown][])
    setAt(value, pointer, change);
  if (valid)
    expect(
      parseProject(serializeProject(parseProject(JSON.stringify(value)))),
    ).toEqual(value);
  else expect(() => parseProject(JSON.stringify(value))).toThrow();
});

const provenance = {
  catalogRevision: 1,
  runId: 1,
  collectionMode: "configured" as const,
  valueSource: "real" as const,
  sourceTimestampMs: 0,
};
const goodSlot = (
  value: { type: "bool"; value: boolean } | { type: "number"; value: number },
): SlotPresentation => ({
  state: "good",
  label: "Good",
  text: String(value.value),
  value,
  provenance,
});
const goodTag = (boolValue: boolean): NumericReading => ({
  state: "resolved",
  quality: "good",
  numericValue: null,
  boolValue,
  provenance,
});
const badTag: NumericReading = {
  state: "resolved",
  quality: "bad",
  numericValue: null,
  provenance,
};

const motor: EquipmentSlot = {
  name: "mode",
  type: "state",
  direction: "read",
  stateDisplay: {
    source: "value",
    rows: [
      { match: 0, text: "停止", color: "#64748b" },
      { match: 1, text: "起動中", color: "#16a34a", blink: true },
      {
        match: 2,
        text: "故障",
        color: "#dc2626",
        blink: true,
        blinkColor: "#fde047",
      },
    ],
    otherwise: { text: "不明", color: "#f59e0b", blink: true },
  },
};

describe("state blink evaluation", () => {
  it("carries the row's blink only while that state is shown", () => {
    const at = (value: number) =>
      evaluateSlotState(motor, goodSlot({ type: "number", value }));
    expect(at(0)).not.toHaveProperty("blink");
    expect(at(1)).toMatchObject({ color: "#16a34a", blink: {} });
    expect(at(2)).toMatchObject({
      color: "#dc2626",
      blink: { color: "#fde047" },
    });
    expect(at(9)).toMatchObject({ text: "不明", blink: {} });
  });
  it("never blinks an unavailable reading and shows the unknown color steady", () => {
    for (const reason of ["bad", "stale", "disconnected"] as const) {
      expect(
        evaluateSlotState(motor, slotPresentation(reason)),
      ).not.toHaveProperty("blink");
      expect(
        slotStatePaint("#d97706", motor, slotPresentation(reason)),
      ).toEqual({ color: "#d97706" });
    }
    expect(
      slotStatePaint("#d97706", motor, goodSlot({ type: "number", value: 2 })),
    ).toEqual({ color: "#dc2626", blink: { color: "#fde047" } });
  });
  it("blinks a bool slot and a screen Text by their true / false rows", () => {
    const display = {
      true: { text: "故障", color: "#dc2626", blink: true as const },
      false: { text: "正常", color: "#16a34a" },
      unknownColor: "#d97706",
    };
    expect(presentScreenBool(display, goodTag(true))).toMatchObject({
      color: "#dc2626",
      blink: {},
    });
    expect(presentScreenBool(display, goodTag(false))).not.toHaveProperty(
      "blink",
    );
    expect(presentScreenBool(display, badTag)).toMatchObject({
      color: "#d97706",
    });
    expect(presentScreenBool(display, badTag)).not.toHaveProperty("blink");
  });
  it("faded off side keeps the hue and is not transparent", () => {
    expect(blinkOffColor("#dc2626", {})).toBe("rgba(220, 38, 38, 0.35)");
    expect(blinkOffColor("#dc2626", { color: "#fde047" })).toBe("#fde047");
    expect(stateBlinkOf({ text: "", color: "#000000" })).toBeUndefined();
    expect(stateBlinkOf({ text: "", color: "#000000", blink: true })).toEqual(
      {},
    );
  });
});

describe("followers blink on their source's beat", () => {
  const T = "0199f600-0000-7000-8000-000000000b01";
  const display = {
    true: {
      text: "故障",
      color: "#dc2626",
      blink: true as const,
      blinkColor: "#fde047",
    },
    false: { text: "正常", color: "#16a34a" },
    unknownColor: "#d97706",
  };
  const source = {
    id: T,
    order: 0,
    x: 0,
    y: 0,
    width: 100,
    height: 20,
    rotation: 0,
    fill: "#334155",
    shape: {
      type: "text",
      text: "",
      style: { fontSize: 16, fontWeight: "normal", align: "left" },
      binding: { externalName: "Demo.Value" },
      boolDisplay: display,
    },
  } as ScreenObject;
  const pipe = (id: string, points: { x: number; y: number }[]) =>
    ({
      id,
      order: 1,
      x: 0,
      y: 0,
      rotation: 0,
      fill: "#83bfcd",
      shape: {
        type: "polyline",
        points,
        strokeWidth: 6,
        arrow: "none",
        stateColor: { textId: T },
      },
    }) as ScreenObject;
  const main = pipe("0199f600-0000-7000-8000-000000000b02", [
    { x: 10, y: 200 },
    { x: 150, y: 200 },
  ]);
  const branch = {
    ...pipe("0199f600-0000-7000-8000-000000000b03", [
      { x: 80, y: 120 },
      { x: 80, y: 200 },
    ]),
    order: 2,
  } as ScreenObject;
  const objects = [source, main, branch];
  const readings = (reading: NumericReading) =>
    new Map([["Demo.Value", reading]]);

  it("a pipe and its junction dot take the source's blink", () => {
    expect(
      resolveScreenStatePaint(main, objects, readings(goodTag(true))),
    ).toEqual({ color: "#dc2626", blink: { color: "#fde047" } });
    expect(
      resolveScreenStatePaint(main, objects, readings(goodTag(false))),
    ).toEqual({ color: "#16a34a" });
    expect(resolveScreenStatePaint(main, objects, readings(badTag))).toEqual({
      color: "#d97706",
    });
    const dot = [
      ...screenJunctions(objects, readings(goodTag(true))).values(),
    ].flat()[0];
    expect(dot).toMatchObject({
      color: "#dc2626",
      blink: { color: "#fde047" },
    });
  });
  it("a screen table cell blinks its text, or its fill when the state paints the fill", () => {
    const cell = {
      text: "",
      binding: { externalName: "Demo.Value" },
      boolDisplay: display,
    };
    const context = { readings: readings(goodTag(true)), textColor: "#111827" };
    expect(tableCellView(cell, context)).toMatchObject({
      textFill: "#dc2626",
      stateFill: false,
      blink: { color: "#fde047" },
    });
    expect(
      tableCellView({ ...cell, stateTarget: "fill" }, context),
    ).toMatchObject({
      rectFill: "#dc2626",
      stateFill: true,
      blink: { color: "#fde047" },
    });
    expect(
      tableCellView(cell, { ...context, readings: readings(badTag) }),
    ).not.toHaveProperty("blink");
  });
});
