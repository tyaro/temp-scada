import { expect, test } from "vitest";
import Ajv2020 from "ajv/dist/2020.js";
import schema from "../../../../crates/scada-model/schema/project-localization.schema.json";
import cases from "../../../../examples/project-localization-cases.json";

import faceplate from "../../../../examples/instrument-faceplate.project.json";
import flow from "../../../../examples/shape-label-flow.project.json";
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

test("operator localizes state rows and otherwise on shapes and equipment without changing their definitions", () => {
  for (const sample of [faceplate, flow]) {
    const doc = structuredClone(sample);
    Object.assign(doc.manifest, {
      schemaVersion: "0.38.0",
      minRuntimeVersion: "0.38.0",
    });
    Object.assign(doc, {
      localization: { defaultLocale: "en", locales: ["en", "ja"] },
    });
    const source = parseProject(JSON.stringify(doc));
    function state(project: typeof source) {
      if (sample === faceplate)
        return project.equipmentTypes![0].slots[3].stateDisplay!;
      const shape = project.screens[0].objects[5].shape;
      if (
        !("label" in shape) ||
        typeof shape.label !== "object" ||
        !shape.label?.stateDisplay
      )
        throw new Error("missing fixture state");
      return shape.label.stateDisplay;
    }
    const definition = state(source);
    definition.rows[0].textTranslations = { ja: "手動" };
    definition.otherwise.text = "Unknown";
    definition.otherwise.textTranslations = { ja: "不明" };
    const saved = serializeProject(source);
    const loaded = parseProject(saved);
    const translated = state(displayProject(loaded, "ja"));
    expect(translated.rows[0]).toEqual({ ...definition.rows[0], text: "手動" });
    expect(translated.rows.slice(1)).toEqual(definition.rows.slice(1));
    expect(translated.otherwise).toEqual({
      ...definition.otherwise,
      text: "不明",
    });
    expect(state(displayProject(loaded, "en"))).toEqual(definition);
    expect(serializeProject(loaded)).toBe(saved);
  }
});

test("bool labels use the selected translation independently and keep the original project", () => {
  const doc = structuredClone(flow);
  Object.assign(doc.manifest, {
    schemaVersion: "0.38.0",
    minRuntimeVersion: "0.38.0",
  });
  Object.assign(doc, {
    localization: { defaultLocale: "en", locales: ["en", "ja"] },
  });
  const source = parseProject(JSON.stringify(doc));
  const object = source.screens[0].objects[5];
  if (object.shape.type !== "rectangle" || !object.shape.label)
    throw new Error("missing fixture label");
  delete object.shape.label.stateDisplay;
  object.shape.label.boolDisplay = {
    true: {
      text: "Running",
      textTranslations: { ja: "運転" },
      color: "#16a34a",
      blink: true,
    },
    false: { text: "Stopped", color: "#64748b" },
    unknownColor: "#d97706",
  };
  const saved = serializeProject(source);
  const loaded = parseProject(saved);
  expect(
    displayProject(loaded, "ja").screens[0].objects[5].shape,
  ).toMatchObject({
    label: {
      boolDisplay: {
        true: { text: "運転", blink: true },
        false: { text: "Stopped" },
      },
    },
  });
  expect(serializeProject(loaded)).toBe(saved);
});
