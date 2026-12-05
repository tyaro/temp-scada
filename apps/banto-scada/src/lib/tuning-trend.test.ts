import { describe, expect, it } from "vitest";
import type { EquipmentSlot } from "./equipment";
import type { SlotPresentation } from "./slot-presentation";
import type { EquipmentContext } from "./symbol-slots";
import {
  TUNING_SAMPLE_LIMIT,
  TuningCollector,
  tuningChartPens,
  tuningTrendPens,
  tuningTrendValues,
} from "./tuning-trend";

// チューニングの窓のトレンド（instrument-faceplate §5、#311 F6a）。
const slot = (
  name: string,
  type: EquipmentSlot["type"],
  extra: Partial<EquipmentSlot> = {},
): EquipmentSlot => ({ name, type, direction: "read", ...extra });
const slots: EquipmentSlot[] = [
  slot("mode", "state"),
  slot("pv", "number", {
    label: "PV",
    scale: { min: 0, max: 200, unit: "℃", decimals: 1 },
  }),
  slot("diag", "number"),
  slot("mv", "number", { scale: { min: 0, max: 100, unit: "%" } }),
  slot("unused", "number", { scale: { min: 0, max: 1 } }),
];
function good(value: number): SlotPresentation {
  return {
    state: "good",
    label: "Good",
    text: String(value),
    value: { type: "number", value },
    provenance: {
      catalogRevision: 1,
      runId: 1,
      collectionMode: "configured",
      valueSource: "real",
      sourceTimestampMs: 0,
    },
  };
}
function context(values: Record<string, number> = {}): EquipmentContext {
  return {
    equipmentTypes: [{ id: "t", name: "計器", slots }],
    equipment: [
      {
        id: "e",
        typeId: "t",
        code: "TIC-1",
        name: "温度",
        bindings: slots
          .filter((item) => item.name !== "unused")
          .map((item) => ({
            slotName: item.name,
            externalName: `tag.${item.name}`,
          })),
      },
    ],
    readSlot: (_id, slotName) =>
      slotName in values
        ? good(values[slotName])
        : { state: "disconnected", label: "未接続", text: "取得不能" },
  };
}

describe("tuningTrendPens", () => {
  it("採用した scale を持つ number slot を宣言の順でペンにし、色の枠を順に当てる", () => {
    expect(tuningTrendPens("e", context())).toEqual([
      {
        name: "pv",
        label: "PV",
        unit: "℃",
        decimals: 1,
        min: 0,
        max: 200,
        colorSlot: 1,
      },
      { name: "mv", label: "mv", unit: "%", min: 0, max: 100, colorSlot: 2 },
    ]);
    expect(tuningTrendPens("missing", context())).toEqual([]);
  });

  it("部品のペンは 2 本目を右の軸にし、各ペンの scale を縦軸の既定にする", () => {
    const pens = tuningChartPens(tuningTrendPens("e", context()));
    expect(pens.map((pen) => [pen.id, pen.axis, pen.yMin, pen.yMax])).toEqual([
      ["pv", undefined, 0, 200],
      ["mv", "right", 0, 100],
    ]);
    expect(pens[0].label).toBe("PV（この窓で収集）");
  });

  it("Good でない値は null", () => {
    const pens = tuningTrendPens("e", context());
    expect([...tuningTrendValues("e", context({ pv: 12 }), pens)]).toEqual([
      ["pv", 12],
      ["mv", null],
    ]);
  });
});

describe("TuningCollector", () => {
  const values = (pv: number | null) => new Map([["pv", pv]]);

  it("開始の前と停止の後は貯めず、1 秒に 1 点だけ足す", () => {
    const collector = new TuningCollector();
    expect(collector.sample(0, values(1))).toBe(false);
    collector.start(1000);
    expect(collector.state).toBe("collecting");
    expect(collector.startedMs).toBe(1000);
    expect(collector.sample(1000, values(1))).toBe(true);
    expect(collector.sample(1500, values(2))).toBe(false);
    expect(collector.sample(2000, values(null))).toBe(true);
    collector.stop();
    expect(collector.state).toBe("stopped");
    expect(collector.sample(3000, values(3))).toBe(false);
    expect(collector.count).toBe(2);
    expect(collector.data()).toEqual({
      range: { startMs: 1000, endMs: 3000 },
      series: {
        pv: {
          kind: "samples",
          binMs: 1000,
          bins: [
            { tMs: 1000, min: 1, max: 1 },
            { tMs: 2000, min: null, max: null },
          ],
        },
      },
    });
  });

  it("上限を超えたら古い点から捨てる", () => {
    const collector = new TuningCollector();
    collector.start(0);
    for (let i = 0; i <= TUNING_SAMPLE_LIMIT; i += 1)
      collector.sample(i * 1000, values(i));
    expect(collector.count).toBe(TUNING_SAMPLE_LIMIT);
    expect(collector.data()!.series.pv!.bins[0]).toEqual({
      tMs: 1000,
      min: 1,
      max: 1,
    });
  });

  it("クリアは点を消し、停止中なら開始の前へ戻す。収集中は続ける", () => {
    const collector = new TuningCollector();
    collector.start(0);
    collector.sample(0, values(1));
    collector.clear();
    expect(collector.data()).toBeNull();
    expect(collector.state).toBe("collecting");
    expect(collector.sample(500, values(1))).toBe(true);
    collector.stop();
    collector.clear();
    expect(collector.state).toBe("idle");
    expect(collector.startedMs).toBeUndefined();
  });
});
