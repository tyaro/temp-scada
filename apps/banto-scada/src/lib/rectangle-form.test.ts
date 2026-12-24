import { expect, it } from "vitest";
import processSample from "../../../../examples/process.project.json";
import cases from "../../../../examples/rectangle-form-cases.json";
import { connectionAnchorPoint } from "./connection-geometry";
import { parseProject, serializeProject, type RectangleForm } from "./project";
import {
  cornerDepth,
  cornerRadius,
  rectangleLabelInset,
  sideLineInset,
} from "./rectangle-form";

// 矩形の形（#344）の保存契約。Rust の scada-model も同じ契約ケースを読む。
for (const test of cases as any[])
  it(`rectangle form contract: ${test.name}`, () => {
    const project: any = structuredClone(processSample);
    project.screens[0].objects[2].shape = structuredClone(test.shape);
    if (test.valid) {
      const value: any = parseProject(JSON.stringify(project));
      expect(parseProject(serializeProject(value))).toEqual(value);
      expect(value.screens[0].objects[2].shape.form).toEqual(test.shape.form);
    } else expect(() => parseProject(JSON.stringify(project))).toThrow();
  });

const box = (width: number, height: number, form?: RectangleForm) =>
  ({
    id: "t",
    order: 0,
    x: 0,
    y: 0,
    rotation: 0,
    width,
    height,
    shape: { type: "rectangle", form },
  }) as any;

it("keeps the terminal ends round at any size", () => {
  const form: RectangleForm = { type: "rounded", ratio: 0.5 };
  expect(cornerRadius(box(160, 40, form))).toBe(20);
  expect(cornerRadius(box(30, 90, form))).toBe(15);
  expect(sideLineInset(box(160, 40, form))).toBe(0);
  expect(cornerRadius(box(160, 40))).toBe(0);
});

it("keeps the side lines at a fixed distance, up to a quarter of the width", () => {
  const form: RectangleForm = { type: "sideLines", inset: 12 };
  expect(sideLineInset(box(160, 40, form))).toBe(12);
  expect(sideLineInset(box(400, 40, form))).toBe(12);
  expect(sideLineInset(box(20, 40, form))).toBe(5);
  expect(rectangleLabelInset(box(160, 40, form))).toBe(12);
  expect(rectangleLabelInset(box(160, 40))).toBe(0);
  // 太い線は、半分が内側へ出る分も除く。狭い枠でも文字の場所を残す。
  const thick = box(160, 40, form);
  thick.shape.paint = { stroke: { width: 10 } };
  expect(rectangleLabelInset(thick)).toBe(17);
  expect(rectangleLabelInset({ ...thick, width: 16 })).toBe(6);
});

it("puts connection points on the rounded outline", () => {
  const pill = box(80, 40, { type: "rounded", ratio: 0.5 });
  for (const at of [0.05, 0.1, 0.25, 0.4, 0.6, 0.95]) {
    const left = connectionAnchorPoint(pill, "left", at);
    const right = connectionAnchorPoint(pill, "right", at);
    expect(Math.hypot(left.x - 20, left.y - 20)).toBeCloseTo(20, 9);
    expect(Math.hypot(right.x - 60, right.y - 20)).toBeCloseTo(20, 9);
  }
  const top = connectionAnchorPoint(pill, "top", 0.1);
  expect(Math.hypot(top.x - 20, top.y - 20)).toBeCloseTo(20, 9);
  // まっすぐな部分と、辺の中央は枠の上。
  expect(connectionAnchorPoint(pill, "top", 0.4)).toEqual({ x: 32, y: 0 });
  expect(connectionAnchorPoint(pill, "left")).toEqual({ x: 0, y: 20 });
  expect(cornerDepth(0, 80, 20)).toBe(20);
});
