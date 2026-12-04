import { describe, expect, it } from "vitest";
import sample from "../../../../examples/logic-interlock.project.json";
import { connectionAnchorPoint } from "./connection-geometry";
import { applyCommand } from "./editor";
import {
  parseProject,
  serializeProject,
  type PolylineObject,
  type Project,
  type ScreenObject,
} from "./project";
import { objectToWorld } from "./rotation";

// #313 P3: 論理記号でつないだインターロック図のサンプル。
const project = parseProject(JSON.stringify(sample));
// 画面の下の注記（表示例であることを示す Text）はタグを持たない。
const note = project.screens[0].objects.find((o) => o.shape.type === "text");
const objects = project.screens[0].objects.filter(
  (o) => o.shape.type !== "text",
);
const byId = new Map(objects.map((o) => [o.id, o]));
const lines = objects.filter(
  (o): o is PolylineObject => o.shape.type === "polyline",
);
const tagOf = (o: ScreenObject) =>
  (o.shape as { binding?: { externalName: string } }).binding?.externalName;
const named = (prefix: string) =>
  objects.filter((o) => o.name?.startsWith(prefix));

describe("インターロック図のサンプル（#313 P3）", () => {
  it("保存と読込で変わらず、条件 10・記号 7・出力 1・線 17 を持つ", () => {
    expect(parseProject(serializeProject(project))).toEqual(project);
    expect(named("条件 ")).toHaveLength(10);
    expect(named("AND ")).toHaveLength(2);
    expect(named("OR ")).toHaveLength(2);
    expect(named("NOT ")).toHaveLength(1);
    expect(named("SR ")).toHaveLength(1);
    expect(named("タイマ ")).toHaveLength(1);
    expect(named("出力 ")).toHaveLength(1);
    expect(lines).toHaveLength(17);
    expect(project.screens[0].objects).toHaveLength(objects.length + 1);
    expect(note?.shape.type === "text" ? note.shape.text : undefined).toContain(
      "実機の制御設計の例ではありません",
    );
  });

  it("条件・記号・出力・線がすべて bit のタグと真偽の色を持つ", () => {
    for (const o of objects) {
      const shape = o.shape as { boolColor?: unknown };
      expect(tagOf(o), o.name).toMatch(/^PLC01\.Intlk\./);
      expect(shape.boolColor, o.name).toBeDefined();
    }
    const shapes = objects.filter((o) => o.shape.type !== "polyline");
    expect(new Set(shapes.map(tagOf)).size).toBe(shapes.length);
  });

  it("線は両端とも図形へ接続済みで、保存された端点が接続点と一致する", () => {
    for (const line of lines)
      for (const [end, index] of [
        ["start", 0],
        ["end", line.shape.points.length - 1],
      ] as const) {
        const connection = line.shape.connections?.[end];
        expect(connection, `${line.name} ${end}`).toBeDefined();
        const target = byId.get(connection!.targetObjectId)!;
        const expected = connectionAnchorPoint(
          target as never,
          connection!.anchor,
          connection!.at,
        );
        const actual = objectToWorld(line, line.shape.points[index]);
        expect(actual.x).toBeCloseTo(expected.x, 7);
        expect(actual.y).toBeCloseTo(expected.y, 7);
      }
  });

  it("入力の位置は P1 の at で別々に分かれ、OR の 1 つは 4 入力", () => {
    const inputs = (id: string) =>
      lines
        .map((l) => l.shape.connections?.end)
        .filter((c) => c?.targetObjectId === id)
        .map((c) => c!.at ?? 0.5)
        .sort((a, b) => a - b);
    const gate = (name: string) => named(name)[0].id;
    expect(inputs(gate("OR 起動要求"))).toEqual([0.125, 0.375, 0.625, 0.875]);
    expect(inputs(gate("AND 安全確認"))).toEqual([0.25, 0.5, 0.75]);
    expect(inputs(gate("AND 起動許可"))).toEqual([0.25, 0.5, 0.75]);
    expect(inputs(gate("OR 停止条件"))).toEqual([0.375, 0.625]);
    expect(inputs(gate("SR 運転保持"))).toEqual([0.25, 0.75]);
  });

  it("OR を動かして高さを変えても、4 本の端点が同じ割合で追従する", () => {
    const or = named("OR 起動要求")[0];
    const ends = (p: Project) =>
      p.screens[0].objects
        .filter((o): o is PolylineObject => o.shape.type === "polyline")
        .filter((l) => l.shape.connections?.end?.targetObjectId === or.id)
        .map((l) => objectToWorld(l, l.shape.points.at(-1)!));
    const moved = applyCommand(
      project,
      {
        type: "move-many",
        screenId: project.screens[0].id,
        objectIds: [or.id],
        dx: 30,
        dy: 20,
      },
      "edit",
    );
    const before = ends(project);
    const after = ends(moved);
    for (const [i, p] of after.entries()) {
      expect(p.x).toBeCloseTo(before[i].x + 30, 6);
      expect(p.y).toBeCloseTo(before[i].y + 20, 6);
    }
  });
});
