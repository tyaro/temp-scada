import { describe, expect, it } from "vitest";
import sample from "../../../../examples/tag-binding.project.json";
import {
  parseProject,
  serializeProject,
  type Project,
  type ShapeLabel,
  type TextStateDisplay,
} from "./project";
import { applyCommand } from "./editor";
import { presentShapeLabel } from "./screen-bool-display";
import { shapeTagBindings } from "./shape-bindings";
import {
  bindingReferences,
  usageAccessibleLabel,
  usageLabel,
  usageObjectCount,
} from "./binding-references";
import { previewBindingReplacement } from "./binding-replacement";
import { copyObjects } from "./clipboard";
import { shapeLabelCommand } from "./designer/forms/shape-label";
import type { NumericReading, TagReadings } from "./tag-presentation";

// 図形の中の文字の状態表示（#598 S3）。仕様: docs/design/graphics/state-text.md
const stateDisplay: TextStateDisplay = {
  source: "value",
  rows: [
    { match: 0, text: "停止", color: "#cbd5e1" },
    { match: 1, text: "運転中", color: "#4ade80" },
    {
      match: 2,
      text: "異常",
      color: "#f87171",
      blink: true,
      blinkColor: "#fde047",
    },
  ],
  otherwise: { text: "不明", color: "#fbbf24" },
  unknownColor: "#d97706",
};
const style = { fontSize: 16, fontWeight: "normal", align: "center" } as const;
const plain: ShapeLabel = { text: "加熱", style, color: "#ffffff" };
const stated: ShapeLabel = {
  ...plain,
  binding: { externalName: "PLC01.Step.HeatStatus" },
  stateDisplay,
};
const boolLabel: ShapeLabel = {
  ...plain,
  binding: { externalName: "PLC01.Step.HeatRun" },
  boolDisplay: {
    true: { text: "運転", color: "#4ade80" },
    false: { text: "停止", color: "#cbd5e1" },
    unknownColor: "#d97706",
  },
};
const good = (value: number | boolean): NumericReading =>
  typeof value === "boolean"
    ? {
        state: "resolved",
        quality: "good",
        numericValue: null,
        boolValue: value,
      }
    : { state: "resolved", quality: "good", numericValue: value };
const read = (name: string, reading: NumericReading): TagReadings =>
  new Map([[name, reading]]);

describe("presentShapeLabel", () => {
  it("keeps label.text and label.color without a display", () => {
    expect(presentShapeLabel(plain, read("x", good(1)), false)).toEqual({
      text: "加熱",
      color: "#ffffff",
    });
  });
  it("shows the matching state row instead of label.text and label.color", () => {
    const readings = read("PLC01.Step.HeatStatus", good(1));
    expect(presentShapeLabel(stated, readings, false)).toEqual({
      text: "運転中",
      color: "#4ade80",
    });
    expect(
      presentShapeLabel(stated, read("PLC01.Step.HeatStatus", good(2)), false),
    ).toEqual({ text: "異常", color: "#f87171", blink: { color: "#fde047" } });
    expect(
      presentShapeLabel(stated, read("PLC01.Step.HeatStatus", good(9)), false),
    ).toEqual({ text: "不明", color: "#fbbf24" });
  });
  it("shows the bool text and color", () => {
    expect(
      presentShapeLabel(
        boolLabel,
        read("PLC01.Step.HeatRun", good(true)),
        false,
      ),
    ).toEqual({ text: "運転", color: "#4ade80" });
    expect(
      presentShapeLabel(
        boolLabel,
        read("PLC01.Step.HeatRun", good(false)),
        false,
      ),
    ).toEqual({ text: "停止", color: "#cbd5e1" });
  });
  it("shows the reason in unknownColor without blinking when it cannot read", () => {
    const shown = presentShapeLabel(stated, undefined, false);
    expect(shown.color).toBe("#d97706");
    expect(shown.text).toMatch(/^-- · /);
    expect(shown.unavailable).toBe(shown.text);
    expect(shown.blink).toBeUndefined();
    expect(
      presentShapeLabel(
        stated,
        read("PLC01.Step.HeatStatus", good(true)),
        false,
      ),
    ).toMatchObject({ text: "-- · 型不一致", unavailable: "-- · 型不一致" });
  });
  it("shows label.text in unknownColor where nothing is read (D3 C)", () => {
    expect(
      presentShapeLabel(stated, read("PLC01.Step.HeatStatus", good(2)), true),
    ).toEqual({ text: "加熱", color: "#d97706" });
    expect(presentShapeLabel(plain, undefined, true)).toEqual({
      text: "加熱",
      color: "#ffffff",
    });
  });
});

function withBox(label: ShapeLabel, fill?: string): Project {
  const project = parseProject(JSON.stringify(sample));
  project.screens[0].objects.push({
    id: "0199f700-0000-7000-8000-000000000e11",
    order: 70,
    x: 0,
    y: 0,
    width: 120,
    height: 40,
    rotation: 0,
    shape: {
      type: "rectangle",
      paint: {
        fill: {
          enabled: true,
          paint: { type: "solid", color: "#334155", alpha: 1 },
        },
        stroke: null,
      },
      label: structuredClone(label),
      ...(fill
        ? {
            binding: { externalName: fill },
            boolColor: {
              true: { color: "#16a34a" },
              false: { color: "#64748b" },
              unknownColor: "#d97706",
            },
          }
        : {}),
    },
  });
  return parseProject(serializeProject(project));
}
const box = (project: Project) => project.screens[0].objects.at(-1)!;

describe("label.binding in the reading paths", () => {
  it("shapeTagBindings returns the fill's tag and then the label's tag", () => {
    const project = withBox(stated, "PLC01.Step.Heat");
    expect(shapeTagBindings(box(project).shape)).toEqual([
      { externalName: "PLC01.Step.Heat" },
      { externalName: "PLC01.Step.HeatStatus" },
    ]);
    expect(shapeTagBindings(box(withBox(stated)).shape)).toEqual([
      { externalName: "PLC01.Step.HeatStatus" },
    ]);
  });
  it("lists the fill and the label as two usages of the same tag", () => {
    const project = withBox(
      { ...stated, binding: { externalName: "PLC01.Step.Heat" } },
      "PLC01.Step.Heat",
    );
    const reference = bindingReferences(project).find(
      (r) => r.externalName === "PLC01.Step.Heat",
    )!;
    expect(reference.usages.map((u) => u.part)).toEqual(["塗り", "文字"]);
    expect(reference.usages.map(usageLabel)).toEqual([
      "矩形 70「加熱」 · 塗り",
      "矩形 70「加熱」 · 文字",
    ]);
    expect(usageAccessibleLabel(reference.usages[1])).toBe(
      "矩形 70「加熱」 · 文字",
    );
    expect(usageObjectCount(reference.usages)).toBe(1);
  });
  it("replaces the label's tag together with the fill's tag", () => {
    const project = withBox(
      { ...stated, binding: { externalName: "PLC01.Step.Heat" } },
      "PLC01.Step.Heat",
    );
    const { expectedProject } = previewBindingReplacement(
      project,
      "PLC01.Step.Heat",
      "PLC02.Step.Heat",
    );
    const next = applyCommand(
      project,
      {
        type: "replace-binding-reference",
        from: "PLC01.Step.Heat",
        to: "PLC02.Step.Heat",
        expectedProject,
      },
      "edit",
    );
    expect(shapeTagBindings(box(next).shape)).toEqual([
      { externalName: "PLC02.Step.Heat" },
      { externalName: "PLC02.Step.Heat" },
    ]);
  });
  it("keeps the label's tag and display through JSON, duplicate and paste", () => {
    const project = withBox(stated, "PLC01.Step.Heat");
    const screenId = project.screens[0].id;
    const original = box(project);
    expect(box(parseProject(serializeProject(project))).shape).toEqual(
      original.shape,
    );
    const duplicated = applyCommand(
      project,
      { type: "duplicate", screenId, objectId: original.id },
      "edit",
    );
    expect(box(duplicated).shape).toEqual(original.shape);
    const text = copyObjects(project, screenId, [original.id], "a");
    for (const origin of ["a", "b"]) {
      const pasted = applyCommand(
        project,
        { type: "paste", screenId, text, origin, center: { x: 10, y: 10 } },
        "edit",
      );
      expect(box(pasted).id).not.toBe(original.id);
      expect(box(pasted).shape).toEqual(original.shape);
    }
  });
});

const form = (values: Map<string, string>) => ({
  get: (name: string) => values.get(name) ?? null,
});

describe("the label form", () => {
  it("keeps the label's tag and display when the text and style are applied", () => {
    const project = withBox(stated);
    const selected = box(project);
    const screenId = project.screens[0].id;
    const data = new Map<string, string>([
      ["labelText", "加熱炉"],
      ["labelFontSize", "18"],
      ["labelFontWeight", "bold"],
      ["labelAlign", "center"],
      ["labelWrap", "none"],
      ["labelColor", "#ffffff"],
      ["labelColorAuto", ""],
    ]);
    const context = {
      generation: 1,
      screenId,
      definition: false,
      selected,
      background: "#0b1220",
    };
    const command = shapeLabelCommand(
      {
        data: form(data),
        objectId: selected.id,
        targetKey: `1:${screenId}:false`,
      },
      context,
    );
    const next = applyCommand(project, command, "edit");
    const shape = box(next).shape;
    if (shape.type !== "rectangle") throw new Error("fixture");
    expect(shape.label).toMatchObject({
      text: "加熱炉",
      binding: stated.binding,
      stateDisplay,
    });
    // 文言を空にして label を消すと、表示も一緒に消える。
    data.set("labelText", "");
    const removed = applyCommand(
      next,
      shapeLabelCommand(
        {
          data: form(data),
          objectId: selected.id,
          targetKey: `1:${screenId}:false`,
        },
        { ...context, selected: box(next) },
      ),
      "edit",
    );
    expect("label" in box(removed).shape).toBe(false);
  });
});
