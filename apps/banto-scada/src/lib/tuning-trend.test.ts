import { describe, expect, it } from "vitest";
import type { EquipmentSlot } from "./equipment";
import type { LiveTrendView } from "./history/live-trend-controller";
import type { HistoryContext } from "./history/workspace-model";
import { parseTrendDefinitions } from "./trend-definitions";
import type { SlotPresentation } from "./slot-presentation";
import type { EquipmentContext } from "./symbol-slots";
import {
  TUNING_SAMPLE_LIMIT,
  TuningCollector,
  tuningChartModel,
  tuningRecordedPens,
  tuningTrendDefinition,
  tuningTrendPens,
  tuningTrendValues,
  tuningAxisRange,
  withTuningAxes,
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
        externalName: "tag.pv",
      },
      {
        name: "mv",
        label: "mv",
        unit: "%",
        min: 0,
        max: 100,
        colorSlot: 2,
        externalName: "tag.mv",
      },
    ]);
    expect(tuningTrendPens("missing", context())).toEqual([]);
  });

  it("部品のペンは 2 本目を右の軸にし、各ペンの scale を縦軸の既定にする", () => {
    const { pens, data } = tuningChartModel(
      tuningTrendPens("e", context()),
      new Map(),
      null,
      undefined,
    );
    expect(pens.map((pen) => [pen.id, pen.axis, pen.yMin, pen.yMax])).toEqual([
      ["pv", undefined, 0, 200],
      ["mv", "right", 0, 100],
    ]);
    expect(pens[0].label).toBe("PV（この窓で収集）");
    expect(data).toBeNull();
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

  it("開始の前と停止の後は貯めず、周期の半分に満たない呼び出しは足さない", () => {
    const collector = new TuningCollector();
    expect(collector.sample(0, values(1))).toBe(false);
    collector.start(1000);
    expect(collector.state).toBe("collecting");
    expect(collector.startedMs).toBe(1000);
    expect(collector.sample(1000, values(1))).toBe(true);
    expect(collector.sample(1400, values(2))).toBe(false);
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

  it("タイマーの小さな揺れでは点を落とさず、周期の半分に満たない重なりだけ捨てる（#461 レビュー）", () => {
    const collector = new TuningCollector();
    collector.start(0);
    const times = [0, 999, 1999, 2998, 3998];
    expect(times.map((t) => collector.sample(t, values(1)))).toEqual([
      true,
      true,
      true,
      true,
      true,
    ]);
    expect(collector.sample(4100, values(1))).toBe(false);
    expect(collector.count).toBe(5);
  });

  it("周期は単調な時計で決め、壁時計が戻っても止まらず先の点を捨てる（#461 レビュー）", () => {
    const collector = new TuningCollector();
    collector.start(10_000);
    collector.sample(10_000, values(1), 0);
    collector.sample(11_000, values(2), 1000);
    collector.sample(12_000, values(3), 2000);
    // 壁時計が 10,500 へ戻った。単調な時計は進んでいるので足す。
    expect(collector.sample(10_500, values(4), 3000)).toBe(true);
    expect(collector.sample(11_500, values(5), 4000)).toBe(true);
    expect(collector.data()!.series.pv!.bins.map((bin) => bin.tMs)).toEqual([
      10_000, 10_500, 11_500,
    ]);
  });

  it("長く止まった間は埋めない", () => {
    const collector = new TuningCollector();
    collector.start(0);
    collector.sample(0, values(1));
    collector.sample(60_000, values(1));
    expect(collector.data()!.series.pv!.bins.map((bin) => bin.tMs)).toEqual([
      0, 60_000,
    ]);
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

// 記録のペン（instrument-faceplate §5、#311 F6b）。
const historyContext = (
  series: { seriesId: string; label: string }[],
): HistoryContext => ({
  version: 3,
  kind: "historyContext",
  contextId: "ctx",
  historianNamespace: "ns",
  projectId: "p",
  projectRevision: 1,
  series: series.map((row) => ({
    ...row,
    liveUnavailable: "recorderStopped" as const,
  })),
});

describe("記録のペン", () => {
  const pens = tuningTrendPens("e", context());

  it("外部名が 1 つの系列にだけ当たる slot を記録のペンにする", () => {
    expect(tuningRecordedPens(pens, undefined).size).toBe(0);
    expect([
      ...tuningRecordedPens(
        pens,
        historyContext([
          { seriesId: "s.pv", label: "tag.pv" },
          { seriesId: "s.mv1", label: "tag.mv" },
          { seriesId: "s.mv2", label: "tag.mv" },
        ]),
      ),
    ]).toEqual([["pv", "s.pv"]]);
  });

  it("記録のペンをその場の定義にし、保存の形の検査を通る", () => {
    const ctx = historyContext([
      { seriesId: "s.pv", label: "tag.pv" },
      { seriesId: "s.mv", label: "tag.mv" },
    ]);
    const recorded = tuningRecordedPens(pens, ctx);
    const definition = tuningTrendDefinition(
      "0199f900-0000-7000-8000-000000000101",
      pens,
      recorded,
      ctx,
    )!;
    expect(definition).toMatchObject({
      id: "tuning.0199f900-0000-7000-8000-000000000101",
      historianNamespace: "ns",
      windowMs: 3_600_000,
      mode: "minmax",
      maxPointsPerSeries: 2000,
    });
    expect(definition.pens.map((pen) => pen.seriesId)).toEqual([
      "s.pv",
      "s.mv",
    ]);
    expect(
      parseTrendDefinitions({
        version: 1,
        kind: "trendDefinitions",
        definitions: [definition],
      }).definitions[0],
    ).toEqual(definition);
    expect(tuningTrendDefinition("e", pens, new Map(), ctx)).toBeUndefined();
  });

  it("記録のペンは常時表示の segment ごとのペンで描き、窓で貯めた点と範囲を合わせる", () => {
    const view = {
      status: "running",
      windowMs: 3_600_000,
      mode: "minmax",
      pens: [
        { id: "a", seriesId: "s.pv" },
        { id: "b", seriesId: "s.pv" },
      ],
      data: {
        range: { startMs: 0, endMs: 5000 },
        series: { a: { bins: [], binMs: 1000 }, b: { bins: [], binMs: 1000 } },
      },
    } as unknown as LiveTrendView;
    const collector = new TuningCollector();
    collector.start(4000);
    collector.sample(4000, new Map([["mv", 1]]));
    const model = tuningChartModel(
      pens,
      new Map([["pv", "s.pv"]]),
      collector.data(),
      view,
    );
    expect(model.pens.map((pen) => [pen.id, pen.label, pen.axis])).toEqual([
      ["a", "PV（記録 1/2）", undefined],
      ["b", "PV（記録 2/2）", undefined],
      ["mv", "mv（この窓で収集）", "right"],
    ]);
    expect(model.data!.range).toEqual({ startMs: 0, endMs: 5000 });
    expect(Object.keys(model.data!.series).sort()).toEqual(["a", "b", "mv"]);
  });
});

describe("同じタグを割り付けた slot（#462 レビュー）", () => {
  const shared = tuningTrendPens("e", context()).map((pen) => ({
    ...pen,
    externalName: "tag.shared",
  }));
  const ctx = historyContext([{ seriesId: "s.shared", label: "tag.shared" }]);

  it("両方を記録のペンにし、定義には系列を 1 本だけ載せて保存の形の検査を通る", () => {
    const recorded = tuningRecordedPens(shared, ctx);
    expect([...recorded]).toEqual([
      ["pv", "s.shared"],
      ["mv", "s.shared"],
    ]);
    const definition = tuningTrendDefinition("e", shared, recorded, ctx)!;
    expect(definition.pens.map((pen) => pen.seriesId)).toEqual(["s.shared"]);
    expect(() =>
      parseTrendDefinitions({
        version: 1,
        kind: "trendDefinitions",
        definitions: [definition],
      }),
    ).not.toThrow();
  });

  it("2 つめの slot は別名の id で同じ系列を描く", () => {
    const view = {
      status: "running",
      windowMs: 3_600_000,
      mode: "minmax",
      pens: [{ id: "a", seriesId: "s.shared" }],
      data: {
        range: { startMs: 0, endMs: 1000 },
        series: { a: { bins: [], binMs: 1000 } },
      },
    } as unknown as LiveTrendView;
    const model = tuningChartModel(
      shared,
      tuningRecordedPens(shared, ctx),
      null,
      view,
    );
    const ids = model.pens.map((pen) => pen.id);
    expect(new Set(ids).size).toBe(2);
    expect(ids[0]).toBe("a");
    expect(model.data!.series[ids[1]]).toBe(model.data!.series.a);
  });
});

describe("縦軸スケール（#311 F6c）", () => {
  it("有限の数で最小が最大より小さいときだけ範囲にする", () => {
    expect(tuningAxisRange(" 10 ", "90.5")).toEqual({ min: 10, max: 90.5 });
    expect(tuningAxisRange("", "1")).toBe("最小と最大に数を入れてください");
    expect(tuningAxisRange("a", "1")).toBe("最小と最大に数を入れてください");
    expect(tuningAxisRange("5", "5")).toBe("最小は最大より小さくしてください");
  });

  it("手で変えたペンだけ縦軸を替え、部品のペンの縦軸になる", () => {
    const pens = withTuningAxes(
      tuningTrendPens("e", context()),
      new Map([["pv", { min: 50, max: 100 }]]),
    );
    const model = tuningChartModel(pens, new Map(), null, undefined);
    expect(model.pens.map((pen) => [pen.id, pen.yMin, pen.yMax])).toEqual([
      ["pv", 50, 100],
      ["mv", 0, 100],
    ]);
  });
});

describe("3 本以上のペンの目盛の持ち主（#463 レビュー）", () => {
  it("1 本目に左の目盛、3 本目以降に目盛なしを名前に出し、2 本なら出さない", () => {
    const three = [
      ...tuningTrendPens("e", context()),
      {
        ...tuningTrendPens("e", context())[1],
        name: "sv",
        label: "SV",
      },
    ];
    expect(
      tuningChartModel(three, new Map(), null, undefined).pens.map(
        (pen) => pen.label,
      ),
    ).toEqual([
      "PV（この窓で収集・左の目盛）",
      "mv（この窓で収集）",
      "SV（この窓で収集・目盛なし）",
    ]);
    expect(
      tuningChartModel(three.slice(0, 2), new Map(), null, undefined).pens.map(
        (pen) => pen.label,
      ),
    ).toEqual(["PV（この窓で収集）", "mv（この窓で収集）"]);
  });

  it("記録が未到着で描かない slot は目盛の持ち主にも本数にも数えない", () => {
    const three = [
      ...tuningTrendPens("e", context()),
      {
        ...tuningTrendPens("e", context())[1],
        name: "sv",
        label: "SV",
      },
    ];
    const recorded = new Map([["pv", "s.pv"]]);
    const waiting = tuningChartModel(three, recorded, null, undefined);
    expect(waiting.pens.map((pen) => [pen.label, pen.axis])).toEqual([
      ["mv（この窓で収集）", undefined],
      ["SV（この窓で収集）", "right"],
    ]);
    expect(waiting.owners).toEqual({
      left: "mv",
      right: "SV",
      unscaled: false,
    });
    const view = {
      pens: [{ id: "a", seriesId: "s.pv" }],
      data: {
        range: { startMs: 0, endMs: 1000 },
        series: { a: { bins: [], binMs: 1000 } },
      },
    } as unknown as LiveTrendView;
    const arrived = tuningChartModel(three, recorded, null, view);
    expect(arrived.pens.map((pen) => [pen.label, pen.axis])).toEqual([
      ["PV（記録・左の目盛）", undefined],
      ["mv（この窓で収集）", "right"],
      ["SV（この窓で収集・目盛なし）", undefined],
    ]);
    expect(arrived.owners).toEqual({ left: "PV", right: "mv", unscaled: true });
  });
});
