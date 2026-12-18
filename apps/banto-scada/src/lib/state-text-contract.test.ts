import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import cases from "../../../../examples/state-text-cases.json";
import {
  parseProject,
  serializeProject,
  type Project,
  type TextStateDisplay,
} from "./project";
import {
  presentScreenState,
  readlessScreenDisplay,
} from "./screen-bool-display";
import type { NumericReading } from "./tag-presentation";
import { applyCommand } from "./editor";

it.each(cases)("state text contract: $name", ({ target, valid, set }) => {
  const value = structuredClone(sample);
  const node = target
    .split("/")
    .slice(1)
    .reduce((node, key) => node[key], value as any);
  Object.assign(node, set);
  if (valid)
    expect(
      parseProject(serializeProject(parseProject(JSON.stringify(value)))),
    ).toEqual(value);
  else expect(() => parseProject(JSON.stringify(value))).toThrow();
});

const display: TextStateDisplay = {
  source: "value",
  rows: [
    { match: 0, text: "停止", color: "#64748b" },
    { match: 1, text: "運転", color: "#16a34a" },
    {
      match: 2,
      text: "異常",
      color: "#dc2626",
      blink: true,
      blinkColor: "#fde047",
    },
  ],
  otherwise: { text: "不明", color: "#f59e0b" },
  unknownColor: "#d97706",
};
const bits: TextStateDisplay = {
  source: "bits",
  rows: [
    { match: 2, text: "故障", color: "#dc2626" },
    { match: 0, text: "運転", color: "#16a34a" },
  ],
  otherwise: { text: "停止", color: "#64748b" },
  unknownColor: "#d97706",
};
const number = (numericValue: number): NumericReading => ({
  state: "resolved",
  quality: "good",
  numericValue,
});

describe("presentScreenState", () => {
  it.each([
    [0, "停止", "#64748b"],
    [1, "運転", "#16a34a"],
    [7, "不明", "#f59e0b"],
    [-1, "不明", "#f59e0b"],
  ])("shows the row of value %d", (value, text, color) => {
    const shown = presentScreenState(display, number(value));
    expect(shown).toMatchObject({ text, color });
    expect(shown.blink).toBeUndefined();
  });
  it("blinks a blinking row with its second color", () => {
    expect(presentScreenState(display, number(2))).toMatchObject({
      text: "異常",
      color: "#dc2626",
      blink: { color: "#fde047" },
    });
  });
  it.each([
    [0b100, "故障"],
    [0b101, "故障"],
    [0b001, "運転"],
    [0, "停止"],
    [-1, "故障"],
  ])("matches the top set bit of %d", (value, text) => {
    expect(presentScreenState(bits, number(value)).text).toBe(text);
  });
  it.each([
    ["no reading", undefined, "-- · 未接続"],
    ["disconnected", { state: "disconnected" }, "-- · 未接続"],
    ["unresolved", { state: "unresolved" }, "-- · 未解決"],
    [
      "bad",
      { state: "resolved", quality: "bad", numericValue: null },
      "-- · 不良",
    ],
    [
      "stale",
      { state: "resolved", quality: "stale", numericValue: 2 },
      "-- · 更新停止",
    ],
    [
      "a Good bool",
      {
        state: "resolved",
        quality: "good",
        numericValue: null,
        boolValue: true,
      },
      "-- · 型不一致",
    ],
    ["a fractional number", number(1.5), "-- · 型不一致"],
    ["an unsafe integer", number(2 ** 53), "-- · 型不一致"],
    ["a non-finite number", number(Number.NaN), "-- · 値が不正"],
  ] as [string, NumericReading | undefined, string][])(
    "shows the reason in the unknown color without blinking for %s",
    (_name, reading, text) => {
      const shown = presentScreenState(display, reading);
      expect(shown).toMatchObject({ text, color: "#d97706" });
      expect(shown.blink).toBeUndefined();
    },
  );
});

describe("readlessScreenDisplay", () => {
  const text = {
    type: "text" as const,
    text: "ポンプ1",
    style: {
      fontSize: 16,
      fontWeight: "normal" as const,
      align: "left" as const,
    },
    binding: { externalName: "Demo.Number" },
  };
  it("shows the Text's own words in the unknown color for a state or bool display", () => {
    expect(readlessScreenDisplay({ ...text, stateDisplay: display })).toEqual({
      text: "ポンプ1",
      color: "#d97706",
    });
    expect(
      readlessScreenDisplay({
        ...text,
        boolDisplay: {
          true: { text: "運転", color: "#16a34a" },
          false: { text: "停止", color: "#64748b" },
          unknownColor: "#123456",
        },
      }),
    ).toEqual({ text: "ポンプ1", color: "#123456" });
  });
  it("leaves a Text without a display unchanged", () => {
    expect(readlessScreenDisplay(text)).toBeUndefined();
  });
});

describe("state display in single-object edits (#598 S1)", () => {
  const withState = () => {
    const value = structuredClone(sample) as any;
    value.screens[0].objects[6].shape.stateDisplay = display;
    return parseProject(JSON.stringify(value));
  };
  const update = (project: Project, patch: Record<string, unknown>) =>
    applyCommand(
      project,
      {
        type: "update",
        screenId: project.screens[0].id,
        objectId: project.screens[0].objects[6].id,
        patch,
      } as never,
      "edit",
    ).screens[0].objects[6].shape;

  it("removes the state display together with the tag", () => {
    const shape = update(withState(), { binding: null });
    expect("binding" in shape).toBe(false);
    expect("stateDisplay" in shape).toBe(false);
  });
  it("replaces the state display when a bool display is applied", () => {
    const shape = update(withState(), {
      boolDisplay: {
        true: { text: "運転", color: "#16a34a" },
        false: { text: "停止", color: "#64748b" },
        unknownColor: "#d97706",
      },
    });
    expect(shape).toMatchObject({ boolDisplay: { unknownColor: "#d97706" } });
    expect("stateDisplay" in shape).toBe(false);
  });
  it("refuses a numeric format on a Text with a state display", () => {
    expect(() => update(withState(), { format: { decimals: 1 } })).toThrow(
      "状態の表示",
    );
  });
});
