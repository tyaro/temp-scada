import { expect, it } from "vitest";
import sample from "../../../../../examples/screen-template.project.json";
import expected from "../../../../../examples/screen-template.screens.json";
import { parseProject } from "../project";
import { operatorScreens } from "./operator-screens";

const load = () => parseProject(JSON.stringify(sample));

it("lists a template as its pages, like the scada-model CLI", () => {
  expect(operatorScreens(load())).toEqual(expected.screens);
});
it("leaves out the operator frame", () => {
  const project = load();
  const [header, ...rest] = operatorScreens(project);
  project.operatorFrame = { headerScreenId: header.id };
  expect(operatorScreens(project)).toEqual(rest);
});
