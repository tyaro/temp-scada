import { expect, it } from "vitest";
import sample from "../../../../../examples/screen-template.project.json";
import expected from "../../../../../examples/screen-template.screens.json";
import { parseProject, type Project } from "../project";
import { expandProject } from "../screen-template";
import { operatorScreens } from "./operator-screens";

const load = () => parseProject(JSON.stringify(sample));
const list = (saved: Project) => operatorScreens(saved, expandProject(saved));

it("lists a template as its pages, like the scada-model CLI", () => {
  expect(list(load())).toEqual(expected.screens);
});
it("leaves out the operator frame", () => {
  const project = load();
  const [header, ...rest] = list(project);
  project.operatorFrame = { headerScreenId: header.id };
  expect(list(project)).toEqual(rest);
});
