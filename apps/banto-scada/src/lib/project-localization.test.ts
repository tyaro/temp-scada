import { expect, test } from "vitest";
import Ajv2020 from "ajv/dist/2020.js";
import schema from "../../../../crates/scada-model/schema/project-localization.schema.json";
import cases from "../../../../examples/project-localization-cases.json";

import sample from "../../../../examples/minimal.project.json";
import { parseProject, serializeProject } from "./project";
import { displayProject } from "./project-display";

const validate = new Ajv2020().compile(schema);
test.each(cases)("$label", ({ project, valid }) => {
  expect(validate(project)).toBe(valid);
});

test("text and area label translations preserve source, normalize newlines and validate locale and length", () => {
  const doc = structuredClone(sample);
  Object.assign(doc.manifest, {
    schemaVersion: "0.38.0",
    minRuntimeVersion: "0.38.0",
  });
  Object.assign(doc, {
    localization: { defaultLocale: "ja", locales: ["ja", "en"] },
  });
  const [rect, , text] = doc.screens[0].objects;
  const label = {
    text: "入口",
    style: { fontSize: 14, fontWeight: "normal", align: "left" },
    color: "#000000",
    textTranslations: { en: "Inlet\r\nA" },
  };
  Object.assign(rect.shape, { label });
  Object.assign(text.shape, { textTranslations: { en: "Test\u2028area" } });
  const source = parseProject(JSON.stringify(doc));
  const display = displayProject(source, "en");
  expect(display.screens[0].objects[0].shape).toMatchObject({
    label: { text: "Inlet\nA" },
  });
  expect(display.screens[0].objects[2].shape).toMatchObject({
    text: "Test\narea",
  });
  expect(
    JSON.parse(serializeProject(source)).screens[0].objects[0].shape.label,
  ).toMatchObject({ text: "入口", textTranslations: { en: "Inlet\nA" } });
  const original = text.shape.text;
  Object.assign(text.shape, { text: "" });
  expect(() => parseProject(JSON.stringify(doc))).toThrow();
  Object.assign(text.shape, { text: original });
  for (const invalid of [
    { ja: "入口" },
    { en: " " },
    { en: "x".repeat(1001) },
    { de: "Eingang" },
  ]) {
    Object.assign(label, { textTranslations: invalid });
    expect(() => parseProject(JSON.stringify(doc))).toThrow();
  }
});
