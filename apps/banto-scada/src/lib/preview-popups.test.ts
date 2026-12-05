import { expect, it } from "vitest";
import {
  popupFrame,
  openPopup,
  frontPopup,
  positionPopup,
  constrainPopups,
  closePopup,
  anchorPopup,
  anchoredPosition,
  type PreviewPopups,
} from "./preview-popups";
const area = { width: 1000, height: 700 };
it("opens at most four; duplicate open fronts the same frame without additional cost", () => {
  let windows: PreviewPopups = [];
  for (let i = 0; i < 4; i++)
    windows = openPopup(windows, String(i), 100, area);
  const before = structuredClone(windows);
  expect(() => openPopup(windows, "5", 100, area)).toThrow("4件");
  expect(windows).toEqual(before);
  const moved = openPopup(windows, "0", 99999, area);
  expect(moved.map((w) => w.targetId)).toEqual(["1", "2", "3", "0"]);
  expect(moved.at(-1)).toBe(windows[0]);
  expect(moved).toHaveLength(4);
  expect(windows).toEqual(before);
  expect(frontPopup(moved, "0")).toBe(moved);
  expect(() => frontPopup(moved, "missing")).toThrow();
});
it("caps total expanded cost, preserving existing windows on rejection", () => {
  const windows = openPopup([], "one", 10000, area),
    next = openPopup(windows, "two", 10000, area);
  expect(() => openPopup(next, "three", 1, area)).toThrow("20,000");
  expect(next).toHaveLength(2);
  expect(() => openPopup([], "bad", NaN, area)).toThrow();
  expect(() => openPopup([], "bad", -1, area)).toThrow();
  expect(() => openPopup([], "bad", 1.5, area)).toThrow();
  expect(() => openPopup([], "bad", 20001, area)).toThrow("20,000");
  expect(openPopup([], "empty", 0, area)).toHaveLength(1);
});
it("clamps moving and sizing to the area, allowing tiny viewports without negative geometry", () => {
  expect(popupFrame({ x: -5, y: 999, width: 100, height: 100 }, area)).toEqual({
    x: 0,
    y: 480,
    width: 320,
    height: 220,
  });
  expect(popupFrame({ x: 5, y: 10, width: 9999, height: 9999 }, area)).toEqual({
    x: 0,
    y: 0,
    ...area,
  });
  expect(
    popupFrame(
      { x: 5, y: 10, width: 999, height: 999 },
      { width: 180, height: 90 },
    ),
  ).toEqual({ x: 0, y: 0, width: 180, height: 90 });
  expect(
    popupFrame(
      { x: 5, y: 10, width: 999, height: 999 },
      { width: 0, height: 0 },
    ),
  ).toEqual({ x: 0, y: 0, width: 0, height: 0 });
  expect(() => openPopup([], "zero", 1, { width: 0, height: 0 })).toThrow(
    "領域",
  );
  expect(() =>
    popupFrame({ x: NaN, y: 0, width: 400, height: 300 }, area),
  ).toThrow();
});
it("position, constrain and close preserve order, identity and input", () => {
  const windows = openPopup(openPopup([], "a", 100, area), "b", 200, area),
    before = structuredClone(windows);
  const moved = positionPopup(
    windows,
    "a",
    { x: 800, y: 600, width: 400, height: 300 },
    area,
  );
  expect(moved[0].frame).toEqual({ x: 600, y: 400, width: 400, height: 300 });
  expect(moved[1]).toBe(windows[1]);
  const smaller = constrainPopups(moved, { width: 200, height: 120 });
  expect(smaller.map((w) => w.targetId)).toEqual(["a", "b"]);
  for (const w of smaller)
    expect(w.frame).toEqual({ x: 0, y: 0, width: 200, height: 120 });
  expect(closePopup(smaller, "a").map((w) => w.targetId)).toEqual(["b"]);
  expect(windows).toEqual(before);
  expect(() =>
    positionPopup(windows, "missing", moved[0].frame, area),
  ).toThrow();
});

it("shares the window limit, order and frames across screen and equipment targets", () => {
  let windows = openPopup([], "same", 12, area);
  windows = openPopup(windows, "same", 0, area, "equipment");
  const equipment = windows[1];
  windows = openPopup(windows, "other", 0, area, "equipment");
  windows = openPopup(windows, "screen-two", 15, area);
  expect(() => openPopup(windows, "fifth", 0, area, "equipment")).toThrow(
    "4件",
  );
  const fronted = openPopup(windows, "same", 99999, area, "equipment");
  expect(fronted.at(-1)).toBe(equipment);
  expect(fronted).toHaveLength(4);
  const moved = positionPopup(
    fronted,
    "same",
    { ...equipment.frame, x: 16 },
    area,
    "equipment",
  );
  expect(moved.find((w) => w.kind === "screen" && w.targetId === "same")).toBe(
    windows[0],
  );
  const closed = closePopup(moved, "same", "equipment");
  expect(closed.some((w) => w.kind === "screen" && w.targetId === "same")).toBe(
    true,
  );
  expect(
    closed.some((w) => w.kind === "equipment" && w.targetId === "same"),
  ).toBe(false);
});
it("opens a tuning window as a large popup sharing the limit and fronting (#311 F5a)", () => {
  let windows = openPopup([], "pump", 0, area, "equipment");
  windows = openPopup(windows, "pump", 0, area, "tuning");
  const tuning = windows[1];
  expect(tuning.cost).toBe(0);
  // 既定は 1240×600 ほど、表示域の 9 割まで。
  expect(tuning.frame).toMatchObject({ width: 900, height: 600 });
  const wide = openPopup(
    [],
    "pump",
    0,
    { width: 1600, height: 1000 },
    "tuning",
  );
  expect(wide[0].frame).toMatchObject({ width: 1240, height: 600 });
  const small = openPopup([], "pump", 0, { width: 600, height: 400 }, "tuning");
  expect(small[0].frame).toMatchObject({ width: 540, height: 360 });
  windows = openPopup(windows, "other", 0, area, "tuning");
  windows = openPopup(windows, "screen", 10, area);
  expect(() => openPopup(windows, "third", 0, area, "tuning")).toThrow("4件");
  const fronted = openPopup(windows, "pump", 0, area, "tuning");
  expect(fronted.at(-1)).toBe(tuning);
  expect(fronted).toHaveLength(4);
  expect(closePopup(fronted, "pump", "tuning").map((w) => w.kind)).toEqual([
    "equipment",
    "tuning",
    "screen",
  ]);
});
// #312 W1b: 画面の要素を押して開く入力の小窓は、押した要素の近くに開く。
it("opens the write popup below the pressed element, above it near the bottom", () => {
  const size = { width: 320, height: 200 };
  expect(
    anchoredPosition({ x: 100, y: 50, width: 80, height: 20 }, size, area),
  ).toEqual({ x: 100, y: 76 });
  expect(
    anchoredPosition({ x: 100, y: 600, width: 80, height: 20 }, size, area),
  ).toEqual({ x: 100, y: 394 });
  const windows = openPopup([], "eq", 0, area, "write", {
    x: 900,
    y: 600,
    width: 80,
    height: 20,
  });
  // 下に収まらなければ上。右にはみ出す位置は領域へ収める。
  expect(windows[0].frame).toEqual({ x: 680, y: 234, width: 320, height: 360 });
  const moved = anchorPopup(
    windows,
    "eq",
    { x: 10, y: 10, width: 50, height: 20 },
    area,
  );
  expect(moved[0].frame).toEqual({ x: 10, y: 36, width: 320, height: 360 });
});
