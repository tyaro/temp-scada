import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import cases from "../../../../examples/page-list-cases.json";
import { pageListCells } from "./page-list";
import { parseProject, type PageListShape } from "./project";

it.each(cases)("page list contract: $name", (item) => {
  const { valid, object, error, operatorFrame } = item as typeof item & {
    error?: string;
    operatorFrame?: unknown;
  };
  const value = structuredClone(sample) as any;
  value.screens[0].objects.push(object);
  if (operatorFrame) value.operatorFrame = operatorFrame;
  const parse = () => parseProject(JSON.stringify(value));
  if (valid) expect(parse()).toEqual(value);
  else expect(parse).toThrow(error);
});

describe("page list layout", () => {
  const screens = ["a", "b", "c"].map((id) => ({ id, name: `画面 ${id}` }));
  const shape = (patch: Partial<PageListShape> = {}): PageListShape => ({
    type: "pageList",
    screenIds: ["a", "b", "c"],
    columns: 2,
    gap: 10,
    fontSize: 16,
    fill: "#1e293b",
    textColor: "#e2e8f0",
    ...patch,
  });
  const boxes = (value: PageListShape, width: number, height: number) =>
    pageListCells(value, width, height, screens).map(
      ({ x, y, width, height }) => [x, y, width, height],
    );

  it("fills the frame from the top left, row by row", () => {
    expect(boxes(shape(), 210, 90)).toEqual([
      [0, 0, 100, 40],
      [110, 0, 100, 40],
      [0, 50, 100, 40],
    ]);
    expect(
      pageListCells(shape(), 210, 90, screens).map(
        ({ button }) => button.label,
      ),
    ).toEqual(["画面 a", "画面 b", "画面 c"]);
  });
  it("keeps every button visible when the gap is larger than the frame", () => {
    for (const [x, y, width, height] of boxes(shape({ gap: 1000 }), 40, 20)) {
      expect(width).toBeGreaterThan(0);
      expect(height).toBeGreaterThan(0);
      expect(x + width).toBeLessThanOrEqual(40);
      expect(y + height).toBeLessThanOrEqual(20);
    }
  });
  it("draws nothing without screens", () => {
    expect(boxes(shape({ screenIds: [] }), 100, 100)).toEqual([]);
  });
});
