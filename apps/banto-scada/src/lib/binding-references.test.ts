import { expect, it } from "vitest";
import sample from "../../../../examples/tag-binding.project.json";
import { parseProject, serializeProject } from "./project";
import { applyCommand } from "./editor";
import {
  bindingReferences,
  searchReferences,
  usageAccessibleLabel,
  usageLabel,
} from "./binding-references";
function fresh() {
  return parseProject(JSON.stringify(sample));
}
it("collects all screens, groups exact external names and preserves usage identity without changing Project", () => {
  const original = fresh();
  const project = applyCommand(
    original,
    { type: "duplicate-screen", screenId: original.screens[0].id },
    "edit",
  );
  const before = serializeProject(project);
  const references = bindingReferences(project);
  expect(references).toHaveLength(1);
  expect(references[0].externalName).toBe("PLC01.Fast.Tank01.Level");
  expect(references[0].usages.map((u) => u.screenId)).toEqual(
    project.screens.map((s) => s.id),
  );
  expect(references[0].usages.map((u) => u.objectId)).toEqual(
    project.screens.map((s) => s.objects[2].id),
  );
  expect(serializeProject(project)).toBe(before);
});
it("keeps case-different identities distinct while allowing normalized search across names and usages", () => {
  const original = fresh(),
    screenId = original.screens[0].id;
  const copy = applyCommand(
    original,
    {
      type: "duplicate",
      screenId,
      objectId: original.screens[0].objects[2].id,
    },
    "edit",
  );
  const project = applyCommand(
    copy,
    {
      type: "update",
      screenId,
      objectId: copy.screens[0].objects.at(-1)!.id,
      patch: { binding: { externalName: "plc01.fast.tank01.level" } },
    },
    "edit",
  );
  const references = bindingReferences(project);
  expect(references).toHaveLength(2);
  expect(searchReferences(references, " ＰＬＣ０１ ")).toHaveLength(2);
  expect(searchReferences(references, "Hub 未接続")).toHaveLength(2);
  expect(searchReferences(references, "静的テキスト")).toHaveLength(2);
  expect(searchReferences(references, "not-present")).toEqual([]);
  expect(searchReferences(references, " ")).toBe(references);
  expect(references.map((r) => r.externalName)).toEqual([
    "PLC01.Fast.Tank01.Level",
    "plc01.fast.tank01.level",
  ]);
});
it("removes only the edited reference and excludes unbound objects", () => {
  const project = fresh();
  const next = applyCommand(
    project,
    {
      type: "update",
      screenId: project.screens[0].id,
      objectId: project.screens[0].objects[2].id,
      patch: { binding: null },
    },
    "edit",
  );
  expect(bindingReferences(next)).toEqual([]);
  expect(bindingReferences(project)).toHaveLength(1);
});

it("名前の無い図形・線を種類と順序と図形の文字で示し、図形の文字で探せる（#343 B3）", () => {
  const project = fresh();
  const screen = project.screens[0];
  const boolColor = {
    true: { color: "#16a34a" },
    false: { color: "#334155" },
    unknownColor: "#d97706",
  };
  screen.objects.push(
    {
      id: "0199f700-0000-7000-8000-000000000e01",
      order: 60,
      x: 0,
      y: 0,
      width: 100,
      height: 40,
      rotation: 0,
      shape: {
        type: "rectangle",
        paint: {
          fill: {
            enabled: true,
            paint: { type: "solid", color: "#334155", alpha: 1 },
          },
          stroke: null,
        },
        label: {
          text: "加熱",
          style: { fontSize: 16, fontWeight: "normal", align: "center" },
          color: "#ffffff",
        },
        binding: { externalName: "PLC01.Step.Heat" },
        boolColor,
      },
    },
    {
      id: "0199f700-0000-7000-8000-000000000e02",
      order: 61,
      x: 0,
      y: 0,
      rotation: 0,
      name: "加熱ライン",
      shape: {
        type: "polyline",
        points: [
          { x: 0, y: 0 },
          { x: 10, y: 0 },
        ],
        strokeWidth: 2,
        arrow: "none",
        binding: { externalName: "PLC01.Step.Heat" },
        boolColor,
      },
    },
  );
  const reference = bindingReferences(project).find(
    (r) => r.externalName === "PLC01.Step.Heat",
  )!;
  expect(reference.usages.map(usageLabel)).toEqual([
    "矩形 60「加熱」",
    "加熱ライン",
  ]);
  expect(reference.usages.map(usageAccessibleLabel)).toEqual([
    "矩形 60「加熱」",
    "加熱ライン（線 61）",
  ]);
  // 外部名に含まれない図形の文字で探せる。Text は今までどおり「Text 順序」。
  expect(
    searchReferences(bindingReferences(project), "加熱").map(
      (r) => r.externalName,
    ),
  ).toEqual(["PLC01.Step.Heat"]);
  const text = bindingReferences(project).find(
    (r) => r.externalName === "PLC01.Fast.Tank01.Level",
  )!;
  expect(usageLabel(text.usages[0])).toBe(`Text ${text.usages[0].order}`);
});
