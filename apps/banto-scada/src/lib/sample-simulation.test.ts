import { describe, expect, it } from "vitest";
import instrumentSample from "../../../../examples/instrument-faceplate.project.json";
import interlockSample from "../../../../examples/logic-interlock.project.json";
import { simulatedReadContext } from "./operation-simulation";
import { parseProject, serializeProject } from "./project";
import { readPresentationContext } from "./read-presentation";
import {
  INSTRUMENT_SAMPLE_PROJECT_ID,
  INSTRUMENT_SAMPLE_VALUES,
  simulationForAdoption,
} from "./sample-simulation";
import { resolveEquipmentSlot } from "./symbol-slots";

// #311 F2a: 計器のサンプルを開いたときだけ、Editor の模擬値に SIM の初期値を入れる。
const project = parseProject(JSON.stringify(instrumentSample));
const bound = project.equipment!.flatMap((item) =>
  item.bindings.map((binding) => ({ item, binding })),
);

describe("計器のサンプルの模擬の初期値（#311 F2a）", () => {
  it("サンプルの projectId と割付のタグにそろう", () => {
    expect(project.manifest.projectId).toBe(INSTRUMENT_SAMPLE_PROJECT_ID);
    expect(Object.keys(INSTRUMENT_SAMPLE_VALUES).sort()).toEqual(
      bound.map(({ binding }) => binding.externalName).sort(),
    );
  });

  it("値は scale の範囲にあり、モードはボタンの値", () => {
    for (const { item, binding } of bound) {
      const slot = project
        .equipmentTypes!.find((type) => type.id === item.typeId)!
        .slots.find((slot) => slot.name === binding.slotName)!;
      const value = INSTRUMENT_SAMPLE_VALUES[binding.externalName!].value;
      expect(typeof value).toBe("number");
      if (slot.scale) {
        expect(value).toBeGreaterThanOrEqual(slot.scale.min);
        expect(value).toBeLessThanOrEqual(slot.scale.max);
      }
      if (slot.write?.buttons)
        expect(slot.write.buttons.map((button) => button.value)).toContain(
          value,
        );
    }
  });

  it("サンプルの採用だけ初期値を入れ、Project の保存データには入らない", () => {
    const seeded = simulationForAdoption(project, "sample", 5);
    expect(seeded.projectId).toBe(INSTRUMENT_SAMPLE_PROJECT_ID);
    expect(seeded.values.size).toBe(bound.length);
    expect(seeded.latest.size).toBe(0);
    for (const source of ["file", "new"] as const)
      expect(simulationForAdoption(project, source, 5).values.size).toBe(0);
    const other = parseProject(JSON.stringify(interlockSample));
    expect(simulationForAdoption(other, "sample", 5).values.size).toBe(0);
    expect(serializeProject(project)).not.toContain("72.4");
  });

  it("初期値は SIM つきの Good で、別の Project には重ならない", () => {
    const simulation = simulationForAdoption(project, "sample", 5);
    const context = simulatedReadContext(
      readPresentationContext(project),
      simulation,
      project,
    );
    const pid = project.equipment!.find((item) => item.code === "TIC-01")!;
    expect(
      resolveEquipmentSlot(pid.id, "pv", "number", context.equipmentContext),
    ).toMatchObject({
      state: "good",
      text: "SIM · 72.4",
      provenance: { valueSource: "simulation", sourceTimestampMs: 5 },
    });
    expect(context.readings.get("Sample.Loop1.MODE")).toMatchObject({
      quality: "good",
      numericValue: 2,
    });
    const other = parseProject(JSON.stringify(interlockSample));
    const base = readPresentationContext(other);
    expect(simulatedReadContext(base, simulation, other)).toBe(base);
  });
});
