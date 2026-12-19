import { expect, test } from "vitest";
import Ajv2020 from "ajv/dist/2020.js";
import schema from "../../../../crates/scada-model/schema/project-localization.schema.json";
import cases from "../../../../examples/project-localization-cases.json";

const validate = new Ajv2020().compile(schema);
test.each(cases)("$label", ({ project, valid }) => {
  expect(validate(project)).toBe(valid);
});
