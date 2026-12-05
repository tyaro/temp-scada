import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import type { EquipmentSlot } from "./equipment";
import { faceplatePanel } from "./faceplate-panel";
import type { OperationRow } from "./operation";
import type { SlotProvenance } from "./read-slot-session";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import EquipmentFaceplatePanel from "./designer/EquipmentFaceplatePanel.svelte";

// 機器の小窓の盤面（instrument-faceplate §1、#311 F4b）。
const real: SlotProvenance = {
  catalogRevision: 1,
  runId: 1,
  collectionMode: "configured",
  valueSource: "real",
  sourceTimestampMs: 0,
};
function good(value: number | boolean, text = String(value)): SlotPresentation {
  return {
    state: "good",
    label: "Good",
    text,
    value:
      typeof value === "boolean"
        ? { type: "bool", value }
        : { type: "number", value },
    provenance: real,
  };
}
const slot = (
  name: string,
  type: EquipmentSlot["type"],
  extra: Partial<EquipmentSlot> = {},
): EquipmentSlot => ({ name, type, direction: "read", ...extra });
const scale = { min: 0, max: 200, unit: "℃", decimals: 1 };
const pid: EquipmentSlot[] = [
  slot("status", "state", {
    faceplate: { show: "badge" },
    stateDisplay: {
      source: "value",
      rows: [{ match: 0, text: "正常", color: "#16a34a" }],
      otherwise: { text: "異常", color: "#dc2626" },
    },
  }),
  slot("pv", "number", { label: "PV", scale }),
  slot("sv", "number", {
    label: "SV",
    scale,
    faceplate: { show: "marker", on: "pv" },
    write: { label: "SV 設定", input: { min: 0, max: 200 } },
  }),
  slot("mv", "number", {
    label: "MV",
    scale: { min: 0, max: 100, unit: "%" },
    faceplate: { show: "hbar" },
    write: { label: "MV 設定", input: { min: 0, max: 100 } },
  }),
  slot("pvHigh", "bool", { faceplate: { show: "alarm", text: "PVH" } }),
  slot("pvLow", "bool", { faceplate: { show: "alarm", text: "PVL" } }),
  slot("dev", "bool", { faceplate: { show: "alarm", text: "DEV" } }),
  slot("mode", "state", {
    write: {
      label: "モード",
      buttons: [
        { label: "手動", value: 1 },
        { label: "自動", value: 2 },
      ],
    },
  }),
  slot("auto", "bool", { faceplate: { show: "lamp", text: "AUT" } }),
  slot("form", "state", {
    faceplate: { show: "text" },
    stateDisplay: {
      source: "value",
      rows: [{ match: 1, text: "単ループ", color: "#2563eb" }],
      otherwise: { text: "不明", color: "#64748b" },
    },
  }),
  slot("gain", "number", {
    write: { label: "ゲイン", input: { min: 0, max: 10 } },
  }),
];
const operation = (slotName: string, buttons = 0): OperationRow => ({
  slotName,
  slotType: pid.find((item) => item.name === slotName)!.type,
  label: slotName,
  buttons: Array.from({ length: buttons }, (_, index) => ({
    index,
    label: `${index}`,
    value: index,
  })),
  input: buttons ? null : { min: 0, max: 10 },
  when: null,
});
const operations = [
  operation("sv"),
  operation("mv"),
  operation("mode", 2),
  operation("gain"),
];
const rows = (overrides: Record<string, SlotPresentation> = {}) =>
  [
    ["status", good(0)],
    ["pv", good(50)],
    ["sv", good(80)],
    ["mv", good(37.5)],
    ["pvHigh", good(true)],
    ["pvLow", good(false)],
    ["dev", slotPresentation("bad")],
    ["mode", good(2, "自動")],
    ["auto", good(true)],
    ["form", good(1)],
    ["gain", good(1)],
  ].map(([name, display]) => ({
    name: name as string,
    display: overrides[name as string] ?? (display as SlotPresentation),
  }));
const equipment = { code: "TIC-01", name: "温度調節 1" };

describe("faceplatePanel", () => {
  it("places each step's slots in declaration order", () => {
    const panel = faceplatePanel(equipment, pid, rows(), operations);
    expect(panel.kind).toBe("instrument");
    expect(panel.badge).toMatchObject({ name: "status", text: "正常" });
    expect(panel.alarms.map((lamp) => [lamp.text, lamp.state])).toEqual([
      ["PVH", "on"],
      ["PVL", "off"],
      ["DEV", "unavailable"],
    ]);
    // The marker (sv) and the hbar (mv) are not vertical bars.
    expect(panel.bars.map((bar) => bar.name)).toEqual(["pv"]);
    expect(panel.bars[0].markers).toMatchObject([
      { name: "sv", heading: "SV", level: { state: "good", fraction: 0.4 } },
    ]);
    expect(
      panel.numbers.map((row) => [
        row.label,
        row.value,
        row.unit,
        row.operable,
      ]),
    ).toEqual([
      ["PV", "50.0", "℃", false],
      ["SV", "80.0", "℃", true],
      ["MV", "37.5", "%", true],
    ]);
    expect(panel.hbars.map((bar) => bar.name)).toEqual(["mv"]);
    // An instrument's state row chooses the mode from one button (§1 step 7).
    expect(panel.modes.map((mode) => [mode.name, mode.chooser])).toEqual([
      ["mode", true],
    ]);
    expect(panel.lamps).toMatchObject([{ text: "AUT", state: "on" }]);
    expect(panel.control).toMatchObject({ text: "単ループ", state: "good" });
    // A write the steps do not show stays reachable under the panel.
    expect(panel.others).toEqual(["gain"]);
  });

  it("marks Bad, disconnected and stale readings instead of unlit", () => {
    const panel = faceplatePanel(
      equipment,
      pid,
      rows({
        status: slotPresentation("bad"),
        pvHigh: slotPresentation("disconnected"),
        pvLow: slotPresentation("stale"),
        auto: slotPresentation("unassigned"),
        form: slotPresentation("stale"),
        sv: slotPresentation("bad"),
        pv: slotPresentation("bad"),
      }),
      operations,
    );
    expect(panel.badge).toMatchObject({ state: "unavailable", text: "不良" });
    expect(panel.alarms.map((lamp) => lamp.state)).toEqual([
      "unavailable",
      "unavailable",
      "unavailable",
    ]);
    expect(panel.lamps[0].state).toBe("unavailable");
    expect(panel.control?.state).toBe("unavailable");
    expect(panel.bars[0].level.state).toBe("unavailable");
    expect(panel.bars[0].markers[0].level.state).toBe("unavailable");
    // Not Good: the row keeps its text and drops the unit.
    expect(panel.numbers[0]).toMatchObject({ state: "bad" });
    expect(panel.numbers[0].unit).toBeUndefined();
  });

  it("places an out-of-range marker at the clipped end", () => {
    const panel = faceplatePanel(
      equipment,
      pid,
      rows({ sv: good(250) }),
      operations,
    );
    expect(panel.bars[0].markers[0].level.state).toBe("high");
  });

  it("makes an operation faceplate of a kind without scale slots", () => {
    const motor = [
      slot("ready", "bool", { faceplate: { show: "alarm", text: "中央" } }),
      slot("run", "bool", {
        write: {
          label: "運転指令",
          buttons: [
            { label: "運転", value: true },
            { label: "停止", value: false },
          ],
        },
      }),
      slot("current", "number"),
      slot("auto", "bool", { faceplate: { show: "lamp", text: "自動" } }),
    ];
    const panel = faceplatePanel(
      { code: "P-101", name: "ポンプ" },
      motor,
      [
        { name: "ready", display: good(true) },
        { name: "run", display: good(false) },
        { name: "current", display: good(3) },
        { name: "auto", display: good(false) },
      ],
      [
        {
          slotName: "run",
          slotType: "bool",
          label: "運転指令",
          buttons: [
            { index: 0, label: "運転", value: true },
            { index: 1, label: "停止", value: false },
          ],
          input: null,
          when: null,
        },
      ],
    );
    expect(panel.kind).toBe("operation");
    expect(panel.bars).toEqual([]);
    expect(panel.numbers).toEqual([]);
    expect(panel.hbars).toEqual([]);
    expect(panel.alarms.map((lamp) => lamp.state)).toEqual(["on"]);
    // An operation faceplate stacks its buttons instead of a chooser.
    expect(panel.modes.map((mode) => [mode.name, mode.chooser])).toEqual([
      ["run", false],
    ]);
    expect(panel.lamps.map((lamp) => lamp.state)).toEqual(["off"]);
    expect(panel.others).toEqual([]);
  });

  it("lists an operable but unadopted scale slot under the panel", () => {
    const panel = faceplatePanel(
      equipment,
      pid,
      rows().filter((row) => row.name !== "sv"),
      operations,
    );
    expect(panel.numbers.map((row) => row.name)).toEqual(["pv", "mv"]);
    expect(panel.others).toEqual(["sv", "gain"]);
  });

  it("renders the steps from the top in order with the lamp states", () => {
    const body = render(EquipmentFaceplatePanel, {
      props: { panel: faceplatePanel(equipment, pid, rows(), operations) },
    }).body;
    const steps = [...body.matchAll(/data-faceplate-step="(\d)"/g)].map(
      (match) => match[1],
    );
    expect(steps).toEqual(["1", "2", "3", "4", "5", "6", "7", "8"]);
    expect(body).toContain('data-lamp-state="unavailable"');
    expect(body).toContain('data-faceplate-marker="sv"');
    expect(body).toContain('data-faceplate-hbar="mv"');
    // Without the operation parts the rows do not open and the mode reads.
    expect(body).not.toContain("aria-expanded");
    expect(body).toContain('data-faceplate-mode="mode"');
  });
});
