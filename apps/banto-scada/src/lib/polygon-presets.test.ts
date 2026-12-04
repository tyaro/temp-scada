import { describe, expect, it } from "vitest";
import minimal from "../../../../examples/minimal.project.json";
import polygonSymbols from "../../../../examples/polygon-symbols.project.json";
import { applyCommand } from "./editor";
import {
  parseProject,
  strokeOverflowIds,
  validatePolygonPoints,
} from "./project";
import {
  POLYGON_PRESETS,
  LABELED_RECTANGLE_PRESETS,
  LOGIC_SYMBOL_KINDS,
  isPolygonPreset,
  polygonPresetIcon,
  polygonPresetPoints,
  type PolygonPresetKind,
} from "./polygon-presets";

const kinds = Object.keys(POLYGON_PRESETS) as PolygonPresetKind[];

describe("多角形の初期形", () => {
  it("どの初期形も保存形式の検証を通る", () => {
    expect(kinds).toEqual([
      "polygon",
      "trapezoid",
      "diamond",
      "arrowTag",
      "manualBox",
      "logicAnd",
      "logicOr",
      "logicNot",
    ]);
    for (const kind of kinds)
      expect(() =>
        validatePolygonPoints(polygonPresetPoints(kind)),
      ).not.toThrow();
  });
  it("初期形の種類だけを多角形として扱う", () => {
    expect(isPolygonPreset("trapezoid")).toBe(true);
    expect(isPolygonPreset("rectangle")).toBe(false);
    expect(isPolygonPreset("toString")).toBe(false);
  });
  it("頂点は写しを返し、定数を変えさせない", () => {
    const points = polygonPresetPoints("diamond");
    points[0].x = 0.3;
    expect(POLYGON_PRESETS.diamond.points[0].x).toBe(0.5);
  });
  it("手入力の箱は上辺が右上がりの四角形", () => {
    expect(polygonPresetPoints("manualBox")).toEqual([
      { x: 0, y: 0.25 },
      { x: 1, y: 0 },
      { x: 1, y: 1 },
      { x: 0, y: 1 },
    ]);
    expect(
      polygonPresetIcon("manualBox", { x: 8, y: 6, width: 40, height: 20 }),
    ).toBe("8,11 48,6 48,26 8,26");
  });
  it("アイコンは初期形を箱へ当てはめる", () => {
    expect(
      polygonPresetIcon("arrowTag", { x: 8, y: 6, width: 40, height: 20 }),
    ).toBe("8,6 40,6 48,16 40,26 8,26");
  });

  const original = parseProject(JSON.stringify(minimal));
  const screenId = original.screens[0].id;
  for (const kind of kinds)
    it(`${kind} を画面へ挿入でき、保存しても形が変わらない`, () => {
      const added = applyCommand(
        original,
        { type: "add", screenId, kind, center: { x: 600, y: 400 } },
        "edit",
      ).screens[0].objects.at(-1)!;
      expect(added).toMatchObject({
        width: kind.startsWith("logic") ? 100 : 160,
        height: 100,
        shape: { type: "polygon", points: polygonPresetPoints(kind) },
      });
      // 保存して読み直しても同じ形。
      const saved = parseProject(
        JSON.stringify(
          applyCommand(
            original,
            { type: "add", screenId, kind, center: { x: 600, y: 400 } },
            "edit",
          ),
        ),
      );
      expect(saved.screens[0].objects.at(-1)!.shape).toEqual(added.shape);
    });
  it("論理図の記号は高さ 100、頂点は上限内で外接矩形が枠に合う", () => {
    for (const kind of ["logicAnd", "logicOr", "logicNot"] as const) {
      const points = polygonPresetPoints(kind);
      expect(points.length).toBeLessThanOrEqual(64);
      const xs = points.map((p) => p.x);
      const ys = points.map((p) => p.y);
      expect([Math.min(...xs), Math.max(...xs)]).toEqual([0, 1]);
      expect([Math.min(...ys), Math.max(...ys)]).toEqual([0, 1]);
    }
    expect(polygonPresetPoints("logicAnd")).toHaveLength(19);
    expect(polygonPresetPoints("logicOr")).toHaveLength(36);
    // AND の右端（半円の頂点）は縦の中央、OR の尖りは右端の中央。
    expect(polygonPresetPoints("logicAnd")).toContainEqual({ x: 1, y: 0.5 });
    expect(polygonPresetPoints("logicOr")).toContainEqual({ x: 1, y: 0.5 });
    // OR の左は内へ凹む（中央の頂点が x > 0）。
    expect(
      polygonPresetPoints("logicOr").find((p) => p.y === 0.5 && p.x < 0.5)!.x,
    ).toBeGreaterThan(0.2);
    expect(LOGIC_SYMBOL_KINDS).toHaveLength(5);
  });
  it("NOT は文字 NOT（中央）、AND・OR は文字なし", () => {
    const label = (kind: "logicAnd" | "logicOr" | "logicNot") =>
      (
        applyCommand(
          original,
          { type: "add", screenId, kind },
          "edit",
        ).screens[0].objects.at(-1)!.shape as { label?: unknown }
      ).label;
    expect(label("logicAnd")).toBeUndefined();
    expect(label("logicOr")).toBeUndefined();
    expect(label("logicNot")).toMatchObject({
      text: "NOT",
      style: { align: "center" },
    });
  });
  for (const kind of Object.keys(LABELED_RECTANGLE_PRESETS) as Array<
    keyof typeof LABELED_RECTANGLE_PRESETS
  >)
    it(`${kind} は文字つきの矩形で、保存しても変わらない`, () => {
      const project = applyCommand(
        original,
        { type: "add", screenId, kind },
        "edit",
      );
      const added = project.screens[0].objects.at(-1)!;
      const preset = LABELED_RECTANGLE_PRESETS[kind];
      expect(added).toMatchObject({
        ...preset.size,
        shape: {
          type: "rectangle",
          label: {
            text: preset.initialLabel.text,
            style: { align: preset.initialLabel.align },
          },
        },
      });
      expect(
        parseProject(JSON.stringify(project)).screens[0].objects.at(-1)!.shape,
      ).toEqual(added.shape);
    });
  it("SET／RESET は S と R を入力の高さ（25%・75%）に揃えて中央、タイマは T", () => {
    const sr = LABELED_RECTANGLE_PRESETS.logicSetReset;
    expect(sr.initialLabel).toEqual({
      text: "S\n\n\nR",
      align: "center",
      fontSize: 14,
    });
    // 行の間隔は fontSize × 1.2（multiline-text-layout.ts）。4 行を縦の中央に置くと、
    // S と R の中心は高さの中央から ±1.5 行。
    const offset = (1.5 * sr.initialLabel.fontSize * 1.2) / sr.size.height;
    expect(Math.abs(0.5 - offset - 0.25)).toBeLessThan(0.01);
    expect(Math.abs(0.5 + offset - 0.75)).toBeLessThan(0.01);
    expect(LABELED_RECTANGLE_PRESETS.logicTimer.initialLabel.text).toBe("T");
  });
  it("初期形を Symbol 定義の中にも置ける", () => {
    const withDefinition = applyCommand(
      original,
      { type: "create-symbol", name: "ホッパー", width: 200, height: 200 },
      "edit",
    );
    const definitionId = withDefinition.symbols.at(-1)!.id;
    const project = applyCommand(
      withDefinition,
      { type: "add", definitionId, screenId, kind: "trapezoid" },
      "edit",
    );
    const inside = project.symbols.at(-1)!.objects.at(-1)!;
    expect(inside.shape).toMatchObject({
      type: "polygon",
      points: polygonPresetPoints("trapezoid"),
    });
    // 定義の大きさに収める（矩形と同じ扱い）。
    expect(inside).toMatchObject({ width: 120, height: 100 });
  });
});

describe("多角形の部品のサンプル", () => {
  const project = parseProject(JSON.stringify(polygonSymbols));
  it("ホッパー・サイロ・行き先の札を多角形と既存の図形だけで作る", () => {
    expect(project.symbols.map((d) => d.name)).toEqual([
      "ホッパー",
      "サイロ",
      "行き先の札",
    ]);
    for (const definition of project.symbols) {
      const types = new Set(definition.objects.map((o) => o.shape.type));
      expect(types.has("polygon")).toBe(true);
      for (const type of types)
        expect(["polygon", "rectangle", "ellipse", "text"]).toContain(type);
      // 角の先端も定義の枠に収め、警告を出さない。
      expect(strokeOverflowIds(definition)).toEqual([]);
    }
  });
  it("画面に定義の色と単色の配置を並べる", () => {
    const modes = project.screens[0].objects.flatMap((o) =>
      o.shape.type === "symbol" ? [o.shape.colorMode] : [],
    );
    expect(modes).toContain("definition");
    expect(modes).toContain("monochrome");
  });
});
