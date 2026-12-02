import { describe, expect, it } from "vitest";
import { parseDesignerDockLayout } from "./setup";

describe("parseDesignerDockLayout（#331 D3）", () => {
  it("JSON のオブジェクトはそのまま持ち、中身の検証は dock に任せる", () => {
    const raw = '{"schema":1,"panels":[],"layout":{"version":4}}';
    expect(parseDesignerDockLayout(raw)).toBe(raw);
  });
  it("null は既定の配置", () => {
    expect(parseDesignerDockLayout("null")).toBeNull();
  });
  it("壊れた値・オブジェクトでない値は捨てる（既定へ）", () => {
    for (const raw of ["{", "[]", "1", '"x"'])
      expect(parseDesignerDockLayout(raw)).toBeUndefined();
  });
});
