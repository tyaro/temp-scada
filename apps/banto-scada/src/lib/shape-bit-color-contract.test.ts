import { expect, it } from "vitest";
import processSample from "../../../../examples/process.project.json";
import stateColorSample from "../../../../examples/state-color.project.json";
import demoWaterSample from "../../../../examples/demo-water.project.json";
import cases from "../../../../examples/shape-bit-color-cases.json";
import { parseProject, serializeProject } from "./project";
import { shapeTagBindings } from "./shape-bindings";

// 図形・線が bit のタグと色を持つ保存契約（#343 B1）。Rust の scada-model も同じ契約ケースを読む。
const samples: Record<string, unknown> = {
  process: processSample,
  stateColor: stateColorSample,
  demoWater: demoWaterSample,
};

const at = (root: unknown, pointer: string): any =>
  pointer
    .split("/")
    .slice(1)
    .reduce((node: any, key) => node[key], root);

for (const test of cases as any[]) {
  it(`shape bit color contract: ${test.name}`, () => {
    const project: any = structuredClone(samples[test.sample]);
    const object = at(project, test.target);
    if ("shape" in test) object.shape = structuredClone(test.shape);
    if ("shapePatch" in test) Object.assign(object.shape, test.shapePatch);
    if (test.valid) {
      const value = parseProject(JSON.stringify(project));
      expect(parseProject(serializeProject(value))).toEqual(value);
      const shape = at(value, test.target).shape;
      expect(shapeTagBindings(shape)).toEqual(
        shape.boolColor ? [shape.binding] : [],
      );
    } else
      expect(() => parseProject(JSON.stringify(project))).toThrow(
        test.error ?? Error,
      );
  });
}

it("shapeTagBindings returns the binding of a rectangle, ellipse, polygon and polyline", () => {
  const binding = { externalName: "conn.group.step_heat" };
  for (const test of (cases as any[]).filter(
    (item) => item.valid && item.shapePatch?.binding,
  )) {
    const project: any = structuredClone(samples[test.sample]);
    const object = at(project, test.target);
    Object.assign(object.shape, test.shapePatch);
    expect(shapeTagBindings(object.shape)).toEqual([binding]);
  }
});
