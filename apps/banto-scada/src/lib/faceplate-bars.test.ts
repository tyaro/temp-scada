import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import type { EquipmentSlot } from "./equipment";
import { faceplateBars, FACEPLATE_BAR_LIMIT } from "./faceplate-bars";
import type { SlotProvenance } from "./read-slot-session";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import EquipmentScaleBars from "./designer/EquipmentScaleBars.svelte";

const real: SlotProvenance = {
  catalogRevision: 1,
  runId: 1,
  collectionMode: "configured",
  valueSource: "real",
  sourceTimestampMs: 0,
};
const sim: SlotProvenance = { ...real, valueSource: "simulation" };
function good(value: number, provenance = real): SlotPresentation {
  const text = String(value);
  return {
    state: "good",
    label: "Good",
    text: provenance === sim ? `SIM · ${text}` : text,
    value: { type: "number", value },
    provenance,
  };
}
const number = (
  name: string,
  extra: Partial<EquipmentSlot> = {},
): EquipmentSlot => ({ name, type: "number", direction: "read", ...extra });
const pid: EquipmentSlot[] = [
  number("pv", { scale: { min: 0, max: 200, unit: "℃", decimals: 1 } }),
  number("sv", {
    scale: { min: 0, max: 200, unit: "℃", decimals: 1 },
    write: { label: "SV 設定", input: { min: 0, max: 200 } },
  }),
  number("mv", { scale: { min: 0, max: 100, unit: "%" } }),
  number("plain"),
];

describe("faceplateBars", () => {
  it("keeps declaration order, headings, units and scale.decimals", () => {
    const bars = faceplateBars(pid, [
      { name: "pv", display: good(50) },
      { name: "sv", display: good(12.34) },
      { name: "mv", display: good(37.25) },
      { name: "plain", display: good(1) },
    ]);
    expect(bars.map((bar) => [bar.name, bar.heading])).toEqual([
      ["pv", "pv"],
      ["sv", "SV 設定"],
      ["mv", "mv"],
    ]);
    expect(bars.map((bar) => [bar.value, bar.unit])).toEqual([
      ["50.0", "℃"],
      ["12.3", "℃"],
      // Without decimals the value reads as the row does now.
      ["37.25", "%"],
    ]);
    expect(bars[0].level).toMatchObject({ state: "good", fraction: 0.25 });
    // The scale's ends read at the bar's ends, with scale.decimals digits.
    expect(bars.map((bar) => [bar.min, bar.max])).toEqual([
      ["0.0", "200.0"],
      ["0.0", "200.0"],
      ["0", "100"],
    ]);
  });

  it("leaves Bad, stale and disconnected unfilled and marks out of range", () => {
    const bars = faceplateBars(pid, [
      { name: "pv", display: slotPresentation("bad") },
      { name: "sv", display: slotPresentation("stale") },
      { name: "mv", display: good(120) },
    ]);
    expect(bars[0].level).toMatchObject({ state: "unavailable" });
    expect(bars[0].level.fraction).toBeUndefined();
    expect(bars[0].value).toBe("-- · 不良");
    expect(bars[1].level).toMatchObject({ state: "unavailable" });
    expect(bars[2].level).toMatchObject({ state: "high" });
    expect(bars[2].level.fraction).toBeUndefined();
    expect(
      faceplateBars(pid, [
        { name: "pv", display: slotPresentation("disconnected") },
      ])[0].level.state,
    ).toBe("unavailable");
    expect(
      faceplateBars(pid, [{ name: "mv", display: good(-1) }])[0].level.state,
    ).toBe("low");
  });

  it("formats a simulated value's digits without marking it SIM", () => {
    const [bar] = faceplateBars(pid, [
      { name: "pv", display: good(-0.01, sim) },
    ]);
    // Whether a value is simulated is the Hub's concern (2026-12-05).
    expect(bar.value).toBe("0.0");
  });

  it("draws at most four bars and skips unadopted slots", () => {
    const many = Array.from({ length: 6 }, (_, i) =>
      number(`s${i}`, { scale: { min: 0, max: 10 } }),
    );
    const bars = faceplateBars(
      many,
      many.map((slot) => ({ name: slot.name, display: good(5) })),
    );
    expect(bars.map((bar) => bar.name)).toEqual(["s0", "s1", "s2", "s3"]);
    expect(FACEPLATE_BAR_LIMIT).toBe(4);
    expect(faceplateBars(pid, [{ name: "mv", display: good(1) }])).toHaveLength(
      1,
    );
  });

  it("renders the fill for Good and the mark otherwise", () => {
    const body = render(EquipmentScaleBars, {
      props: {
        bars: faceplateBars(pid, [
          { name: "pv", display: good(50) },
          { name: "sv", display: slotPresentation("bad") },
          { name: "mv", display: good(120) },
        ]),
      },
    }).body;
    expect(body.match(/data-level-fill/g)).toHaveLength(1);
    expect(body.match(/data-level-marker/g)).toHaveLength(2);
    expect(body).toContain("SV 設定");
    expect(body).toContain("50.0");
  });
});
