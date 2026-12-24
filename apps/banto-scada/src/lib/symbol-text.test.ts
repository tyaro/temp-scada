import { expect, it } from "vitest";
import sample from "../../../../examples/symbol-text-argument.project.json";
import cases from "../../../../examples/symbol-text-argument-cases.json";
import { copyObjects } from "./clipboard";
import { applyCommand } from "./editor";
import type { EditCommand } from "./editor/commands";
import { displayProject } from "./project-display";
import {
  parseProject,
  serializeProject,
  type Project,
  type SymbolTextValue,
} from "./project";
import { expandProject } from "./screen-template";
import { withSymbolText } from "./symbol-text";

const [DEST, NO] = sample.symbols[0].textArguments.map(({ id }) => id);
const screenId = sample.screens[0].id;
const placement = (index: number) => sample.screens[0].objects[index].id;
const load = (edit?: (project: any) => void): Project => {
  const project = structuredClone(sample);
  edit?.(project);
  return parseProject(JSON.stringify(project));
};
const values = (project: Project, screen: number, object: number) =>
  (project.screens[screen].objects[object].shape as any).textValues as
    Record<string, SymbolTextValue> | undefined;
/** 配置に出る文言（札・番号）。空の図形の文字は null。 */
const shown = (project: Project, object: number, screen = 0) =>
  project.symbols[0].objects.map((child) => {
    const shape = withSymbolText(child, values(project, screen, object))
      .shape as any;
    return shape.type === "text" ? shape.text : (shape.label?.text ?? null);
  });

/** 契約ケースの `edits` を当てる。`value` が無い項目は消す。配列の末尾は `-`。 */
function edit(document: any, edits: { path: string; value?: unknown }[]) {
  for (const item of edits) {
    const tokens = item.path.split("/").slice(1);
    const key = tokens.pop()!;
    const parent = tokens.reduce((node, token) => node[token], document);
    if (key === "-") parent.push(item.value);
    else if ("value" in item) parent[key] = item.value;
    else delete parent[key];
  }
}

// 保存契約とひな形の展開。Rust の scada-model も同じ契約ケースを読む。
for (const test of cases as any[])
  it(`symbol text argument contract: ${test.name}`, () => {
    const input = structuredClone(sample);
    edit(input, test.edits);
    const json = JSON.stringify(input);
    if (!test.valid) {
      if (test.error) expect(() => parseProject(json)).toThrow(test.error);
      else expect(() => parseProject(json)).toThrow();
      return;
    }
    const project = parseProject(json);
    expect(project).toEqual(input);
    expect(parseProject(serializeProject(project))).toEqual(project);
    const runtime = expandProject(project);
    if (test.firstPage) expect(values(runtime, 1, 0)).toEqual(test.firstPage);
    expect(parseProject(serializeProject(runtime))).toEqual(runtime);
  });

it("normalizes newlines in placement values and translations", () => {
  const project = load((input) => {
    const value = input.screens[0].objects[1].shape.textValues[DEST];
    value.text = "a\r\nb\u2028c";
    value.textTranslations.en = "d\re";
  });
  expect(values(project, 0, 1)![DEST]).toEqual({
    text: "a\nb\nc",
    textTranslations: { en: "d\ne" },
  });
});

it("shows the value, its translation, or the definition's words in that order", () => {
  const project = load();
  expect(shown(project, 0)).toEqual(["行き先", "No. -"]);
  expect(shown(project, 1)).toEqual(["第2工程へ", "No. 2"]);
  expect(shown(project, 2)).toEqual(["予備", "No. -"]);
  expect(shown(project, 3)).toEqual(["第3工程へ", ""]);
  const english = displayProject(project, "en");
  expect(shown(english, 0)).toEqual(["Destination", "No. -"]);
  expect(shown(english, 1)).toEqual(["To process 2", "No. 2"]);
  // 訳の無い値は原文のまま。定義の訳（Destination）へは戻らない。
  expect(shown(english, 2)).toEqual(["予備", "No. -"]);
  // 表示言語の写しは、元の Project を変えない。
  expect(values(project, 0, 1)![DEST].text).toBe("第2工程へ");
});

it("hides only the words of a shape for an empty value", () => {
  const project = load((input) => {
    input.screens[0].objects[1].shape.textValues[DEST] = { text: "" };
  });
  expect(shown(project, 1)).toEqual([null, "No. 2"]);
  const plate = withSymbolText(
    project.symbols[0].objects[0],
    values(project, 0, 1),
  );
  expect(plate.shape).toMatchObject({ type: "rectangle" });
});

it("fills each template row in both languages", () => {
  const runtime = expandProject(load());
  expect([1, 2, 3].map((page) => shown(runtime, 0, page))).toEqual([
    ["1号機 へ", "No. 1"],
    ["2号機 へ", "No. 2"],
    ["3号機 へ", ""],
  ]);
  const english = displayProject(runtime, "en");
  expect([1, 2, 3].map((page) => shown(english, 0, page)[0])).toEqual([
    "To Unit 1",
    "To Unit 2",
    "To Unit 3",
  ]);
});

const run = (project: Project, command: EditCommand) =>
  applyCommand(project, command, "edit");

it("keeps values through duplication and an independent definition", () => {
  const project = load();
  const copied = run(project, {
    type: "duplicate-screen",
    screenId,
  } as EditCommand);
  expect(values(copied, copied.screens.length - 1, 1)).toEqual(
    values(project, 0, 1),
  );
  const unique = run(project, {
    type: "make-symbol-unique",
    screenId,
    objectId: placement(1),
  } as EditCommand);
  expect(unique.symbols).toHaveLength(2);
  expect(unique.symbols[1].textArguments).toEqual(
    project.symbols[0].textArguments,
  );
  expect(values(unique, 0, 1)).toEqual(values(project, 0, 1));
});

const paste = (project: Project, text: string, origin: string) =>
  run(project, {
    type: "paste",
    screenId: project.screens[0].id,
    text,
    origin,
    center: { x: 300, y: 300 },
  } as EditCommand);

it("pastes values into the same Project and refuses a value without a declaration", () => {
  const project = load();
  const text = copyObjects(project, screenId, [placement(1)], "a");
  const same = paste(project, text, "a");
  expect(same.symbols).toHaveLength(1);
  expect(values(same, 0, same.screens[0].objects.length - 1)).toEqual(
    values(project, 0, 1),
  );
  // コピーの後に、番号の宣言・参照・値が消えた。
  const removed = load((input) => {
    input.symbols[0].textArguments.pop();
    delete input.symbols[0].objects[1].shape.textArgument;
    for (const screen of input.screens)
      for (const object of screen.objects) {
        delete object.shape.textValues?.[NO];
      }
  });
  expect(() => paste(removed, text, "a")).toThrow(/宣言が消えた/);
});

it("carries declarations and swaps the languages into another Project", () => {
  const text = copyObjects(
    load(),
    screenId,
    [placement(1), placement(2), placement(3)],
    "a",
  );
  const target = load((input) => {
    input.manifest.projectId = "0199ff45-0000-7000-8000-0000000000ff";
    input.localization.defaultLocale = "en";
    input.screens = [{ ...input.screens[0], objects: [] }];
    input.symbols = [];
  });
  const pasted = paste(target, text, "b");
  expect(pasted.symbols[0].textArguments).toEqual(
    sample.symbols[0].textArguments,
  );
  expect(values(pasted, 0, 0)![DEST]).toEqual({
    text: "To process 2",
    textTranslations: { ja: "第2工程へ" },
  });
  // 訳の無い値は原文のまま。空の値は空のまま。
  expect(values(pasted, 0, 1)![DEST].text).toBe("予備");
  expect(values(pasted, 0, 2)![NO]).toEqual({ text: "" });
});

it("refuses edits that would lose a value or a reference", () => {
  const project = load();
  const definition = project.symbols[0];
  const [plate, number] = definition.objects.map(({ id }) => id);
  const other = run(project, {
    type: "duplicate-symbol",
    symbolId: definition.id,
  } as EditCommand);
  const swap = (objectId: string, symbolId: string) =>
    run(other, {
      type: "update",
      screenId,
      objectId,
      patch: { symbolId },
    } as EditCommand);
  expect(() => swap(placement(1), other.symbols[1].id)).toThrow(
    /差し替えられません/,
  );
  expect(swap(placement(1), definition.id)).toBe(other);
  expect(swap(placement(0), other.symbols[1].id)).not.toBe(other);

  for (const id of [plate, number])
    expect(() => copyObjects(project, definition.id, [id], "a")).toThrow(
      /配置ごとの文言/,
    );
  const update = (objectId: string, patch: object) =>
    run(project, {
      type: "update",
      screenId,
      definitionId: definition.id,
      objectId,
      patch,
    } as EditCommand);
  expect(() =>
    update(number, { equipmentProperty: { field: "name" } }),
  ).toThrow(/割り当てられません/);
  // 「文字」のフォームで文言と書式を替えても、宣言への参照は残る。
  const { textArgument, ...label } = (definition.objects[0].shape as any).label;
  const relabeled = update(plate, { label: { ...label, text: "搬送先" } });
  expect((relabeled.symbols[0].objects[0].shape as any).label).toEqual({
    ...label,
    text: "搬送先",
    textArgument,
  });
  expect(shown(relabeled, 0)[0]).toBe("搬送先");
  expect(shown(relabeled, 1)[0]).toBe("第2工程へ");
});
