import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import cases from "../../../../examples/automation-cases.json";
import { parseProject, serializeProject } from "./project";
import {
  automationWarnings,
  validateAutomationTypes,
  type Automation,
} from "./automations";

/** Rust（crates/scada-model/src/automations.rs の tests）と同じ fixture を同じに判定する。 */
function withAutomations(automations: unknown): string {
  return JSON.stringify({ ...structuredClone(sample), automations });
}

describe("automation project contract", () => {
  it.each(cases.project)("$name", (row) => {
    const json = withAutomations(row.automations);
    if (row.expect === "valid") {
      const project = parseProject(json);
      expect(automationWarnings(project.automations ?? [])).toEqual(
        "warnings" in row ? row.warnings : [],
      );
      expect(parseProject(serializeProject(project))).toEqual(project);
    } else if (row.expect === "schema") {
      expect(() => parseProject(json)).toThrow();
    } else {
      expect(() => parseProject(json)).toThrow(
        new Error((row as { error: string }).error),
      );
    }
  });
});

describe("automation type contract", () => {
  it.each(cases.types)("$name", (row) => {
    const project = parseProject(withAutomations(row.automations));
    const run = () =>
      validateAutomationTypes(
        project.automations as Automation[],
        new Map(Object.entries(row.catalog)),
      );
    if (row.error === null) expect(run).not.toThrow();
    else expect(run).toThrow(new Error(row.error));
  });
});
