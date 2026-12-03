import { describe, expect, it } from "vitest";
import {
  polylineMidpoint,
  resolveBoolColorPaint,
  unknownMarkColor,
  uprightBadgeTransform,
} from "./bool-color-paint";
import { resolveScreenStatePaint } from "./state-color";
import { worldLines } from "./line-junction";
import type { ScreenObject } from "./project";
import type { NumericReading, TagReadings } from "./tag-presentation";

const boolColor = {
  true: { color: "#16a34a", blink: true as const },
  false: { color: "#64748b" },
  unknownColor: "#d97706",
};
const binding = { externalName: "PUMP1.RUN" };
const rectangle = {
  id: "r1",
  order: 0,
  x: 0,
  y: 0,
  width: 40,
  height: 20,
  rotation: 0,
  fill: "#000000",
  shape: {
    type: "rectangle",
    paint: { fill: { enabled: true, paint: { type: "solid", color: "#fff" } } },
    binding,
    boolColor,
  },
} as unknown as ScreenObject;
const polyline = {
  id: "l1",
  order: 1,
  x: 0,
  y: 0,
  rotation: 0,
  fill: "#38bdf8",
  shape: {
    type: "polyline",
    strokeWidth: 4,
    points: [
      { x: 0, y: 0 },
      { x: 50, y: 0 },
    ],
    binding,
    boolColor: { ...boolColor, true: { color: "#16a34a" } },
  },
} as unknown as ScreenObject;
const plain = {
  ...rectangle,
  shape: { ...rectangle.shape, boolColor: undefined },
} as ScreenObject;

const good = (boolValue: boolean): NumericReading => ({
  state: "resolved",
  quality: "good",
  numericValue: null,
  boolValue,
});
const readings = (reading: NumericReading): TagReadings =>
  new Map([[binding.externalName, reading]]) as unknown as TagReadings;

describe("resolveBoolColorPaint", () => {
  it("true は点滅つきの色、false は点滅なしの色", () => {
    expect(resolveBoolColorPaint(rectangle, readings(good(true)))).toEqual({
      color: "#16a34a",
      blink: {},
    });
    expect(resolveBoolColorPaint(rectangle, readings(good(false)))).toEqual({
      color: "#64748b",
    });
  });
  it("blinkColor は点滅の 2 色目に載る", () => {
    const object = {
      ...rectangle,
      shape: {
        ...rectangle.shape,
        boolColor: {
          ...boolColor,
          true: { color: "#16a34a", blink: true, blinkColor: "#ffffff" },
        },
      },
    } as unknown as ScreenObject;
    expect(resolveBoolColorPaint(object, readings(good(true)))?.blink).toEqual({
      color: "#ffffff",
    });
  });
  it.each([
    ["Bad", { state: "resolved", quality: "bad", numericValue: null }],
    ["Stale", { state: "resolved", quality: "stale", numericValue: null }],
    ["数値型", { state: "resolved", quality: "good", numericValue: 3 }],
    ["未解決", { state: "unresolved", numericValue: null }],
  ] as const)("%s は unknownColor・点滅なし・印あり", (_name, reading) => {
    const paint = resolveBoolColorPaint(
      rectangle,
      readings(reading as unknown as NumericReading),
    );
    expect(paint?.color).toBe("#d97706");
    expect(paint?.blink).toBeUndefined();
    expect(paint?.unavailable?.text).toBeTruthy();
    expect(paint?.unavailable?.markColor).toBe("#0f172a");
  });
  it("読取なし・タグ未読は unknownColor と印", () => {
    expect(resolveBoolColorPaint(rectangle)?.unavailable).toBeDefined();
    expect(resolveBoolColorPaint(rectangle, new Map() as never)?.color).toBe(
      "#d97706",
    );
  });
  it("boolColor が無い図形は何もしない", () => {
    expect(resolveBoolColorPaint(plain, readings(good(true)))).toBeUndefined();
  });
});

describe("unknownMarkColor", () => {
  it("取得不能の色とのコントラストが大きい方を選ぶ", () => {
    expect(unknownMarkColor("#000000")).toBe("#ffffff");
    expect(unknownMarkColor("#ffff00")).toBe("#0f172a");
    expect(unknownMarkColor("#d97706")).toBe("#0f172a");
  });
});

describe("画面直下の経路", () => {
  it("resolveScreenStatePaint が boolColor を解決する", () => {
    expect(
      resolveScreenStatePaint(rectangle, [rectangle], readings(good(false))),
    ).toEqual({ color: "#64748b" });
  });
  it("分岐の点の線は boolColor の色と点滅を使う", () => {
    const [line] = worldLines([polyline], readings(good(false)));
    expect(line.color).toBe("#64748b");
    const [bad] = worldLines([polyline]);
    expect(bad.color).toBe("#d97706");
    expect(bad.blink).toBeUndefined();
  });
});

describe("取得不能の線の「!」の印（#343）", () => {
  it("経路の長さの中点に置く", () => {
    expect(
      polylineMidpoint([
        { x: 0, y: 0 },
        { x: 10, y: 0 },
        { x: 10, y: 30 },
      ]),
    ).toEqual({ x: 10, y: 10 });
    expect(
      polylineMidpoint([
        { x: 3, y: 4 },
        { x: 3, y: 4 },
      ]),
    ).toEqual({
      x: 3,
      y: 4,
    });
  });
  it("回転・反転を打ち消して正立させる", () => {
    expect(uprightBadgeTransform({ x: 1, y: 2 }, { rotation: 0 })).toBe(
      "translate(1 2) scale(1 1) rotate(0)",
    );
    expect(
      uprightBadgeTransform({ x: 1, y: 2 }, { rotation: 30, flipX: true }),
    ).toBe("translate(1 2) scale(-1 1) rotate(-30)");
  });
});
