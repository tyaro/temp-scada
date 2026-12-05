import { describe, expect, it } from "vitest";
import sample from "../../../../examples/instrument-faceplate.project.json";
import { parseProject, serializeProject } from "./project";

// #311 F2a: 計器の値の Symbol と、PID・入力指示・アナログ出力の計器のサンプル。
const project = parseProject(JSON.stringify(sample));
const equipmentTypes = project.equipmentTypes!;
const equipment = project.equipment!;
const [symbol] = project.symbols;
const placements = project.screens[0].objects.filter(
  (o) => o.shape.type === "symbol",
);
const typeName = (id: string) => equipmentTypes.find((t) => t.id === id)?.name;

describe("計器のサンプル（#311 F2a）", () => {
  it("保存と読込で変わらず、PID 2・入力指示 2・アナログ出力 1 を持つ", () => {
    expect(parseProject(serializeProject(project))).toEqual(project);
    const counts = new Map<string, number>();
    for (const item of equipment) {
      const name = typeName(item.typeId)!;
      counts.set(name, (counts.get(name) ?? 0) + 1);
    }
    expect(Object.fromEntries(counts)).toEqual({
      "PID 調節計": 2,
      入力指示: 2,
      アナログ出力: 1,
    });
  });

  it("PID は scale・増減・モードのボタンを持つ", () => {
    const pid = equipmentTypes.find((t) => t.name === "PID 調節計")!;
    const slot = (name: string) => pid.slots.find((s) => s.name === name)!;
    expect(slot("pv").scale).toMatchObject({ min: 0, max: 200 });
    expect(slot("sv").write?.input?.step).toBe(1);
    expect(slot("mv").write?.input?.step).toBe(5);
    expect(slot("mode").write?.buttons?.map((b) => b.label)).toEqual([
      "MAN",
      "AUTO",
      "CAS",
    ]);
    // #311 F4a: SV は手動・自動（カスケードは演算が決める）、MV は手動のときだけ書ける。
    expect(slot("sv").write?.when).toEqual({ slot: "mode", values: [1, 2] });
    expect(slot("mv").write?.when).toEqual({ slot: "mode", values: [1] });
    // 計器の値が読む pv は、どの種別にも scale つきの number で宣言する。
    for (const type of equipmentTypes)
      expect(type.slots.find((s) => s.name === "pv")).toMatchObject({
        type: "number",
        scale: expect.any(Object),
      });
  });

  it("計器の値の Symbol は pv の数値と機器番号を表示し、計器ごとに機器を選んで置く", () => {
    expect(symbol.name).toBe("計器の値");
    const texts = symbol.objects.flatMap((o) =>
      o.shape.type === "text" ? [o.shape] : [],
    );
    expect(texts.map((t) => t.slotBinding?.slotName)).toContain("pv");
    expect(texts.map((t) => t.equipmentProperty?.field)).toContain("code");
    expect(placements).toHaveLength(equipment.length);
    expect(
      placements.map((o) =>
        o.shape.type === "symbol" ? o.shape.symbolId : null,
      ),
    ).toEqual(placements.map(() => symbol.id));
    expect(
      new Set(
        placements.map((o) =>
          o.shape.type === "symbol" ? o.shape.equipmentId : null,
        ),
      ),
    ).toEqual(new Set(equipment.map((e) => e.id)));
    // どの計器も pv にタグを割り当ててある。
    for (const item of equipment)
      expect(
        item.bindings.find((b) => b.slotName === "pv")?.externalName,
      ).toBeTruthy();
  });

  it("画面に見出しと表示例の注記を持つ", () => {
    const texts = project.screens[0].objects.flatMap((o) =>
      o.shape.type === "text" ? [o.shape.text] : [],
    );
    expect(texts.some((t) => t.includes("表示例（デモ）"))).toBe(true);
    expect(texts).toContain("計器のフェースプレート / 計器の値");
  });
});
