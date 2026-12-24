import { expect, it } from "vitest";
import sample from "../../../../examples/symbol-text-argument.project.json";
import cases from "../../../../examples/symbol-text-argument-cases.json";
import { copyObjects } from "./clipboard";
import { applyCommand } from "./editor";
import type { EditCommand, ObjectPatch } from "./editor/commands";
import { droppedPasteTexts } from "./editor/paste-handler";
import { emptyHistory, recordEdit, travelHistory } from "./history";
import { AssetStore } from "./image-assets";
import { readProjectFile, writeProjectPackage } from "./project-package";
import { displayProject } from "./project-display";
import {
  parseProject,
  serializeProject,
  type Project,
  type SymbolTextValue,
} from "./project";
import { expandProject } from "./screen-template";
import {
  planSymbolSwap,
  planTextArgumentRemoval,
  textArgumentUsages,
  withSymbolText,
  type SymbolSwapPlan,
  type TextArgumentRemoval,
} from "./symbol-text";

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

it("pastes values into the same Project and drops a value whose declaration is gone", () => {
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
  expect(droppedPasteTexts(project, text, "a")).toBe(0);
  expect(droppedPasteTexts(removed, text, "a")).toBe(1);
  const pasted = paste(removed, text, "a");
  expect(values(pasted, 0, pasted.screens[0].objects.length - 1)).toEqual({
    [DEST]: values(project, 0, 1)![DEST],
  });
  // 残る値が無ければ、欄ごと外す。別の作業場所からは、定義の写しごと持ち込む。
  const only = copyObjects(
    run(project, setValues(placement(1), { [DEST]: null })),
    screenId,
    [placement(1)],
    "a",
  );
  const bare = paste(removed, only, "a");
  expect(values(bare, 0, bare.screens[0].objects.length - 1)).toBeUndefined();
  expect(droppedPasteTexts(removed, text, "b")).toBe(0);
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

const symbolId = sample.symbols[0].id;
const [PLATE, NUMBER] = sample.symbols[0].objects.map(({ id }) => id);
const EXTRA = "0199ff45-0000-7000-8000-0000000000a3";
const inDefinition = (objectId: string, patch: ObjectPatch): EditCommand => ({
  type: "update",
  screenId,
  definitionId: symbolId,
  objectId,
  patch,
});
const setValues = (
  objectId: string,
  textValues: ObjectPatch["textValues"],
): EditCommand => ({
  type: "update",
  screenId,
  objectId,
  patch: { textValues },
});
const names = (project: Project, index = 0) =>
  project.symbols[index].textArguments?.map(({ name }) => name);

it("adds, renames and reorders declarations without touching any placement", () => {
  const project = load();
  const added = run(project, {
    type: "add-text-argument",
    symbolId,
    argumentId: EXTRA,
    name: " 備考 ",
  });
  expect(names(added)).toEqual(["行き先", "番号", "備考"]);
  expect(added.screens).toEqual(project.screens);
  const renamed = run(added, {
    type: "rename-text-argument",
    symbolId,
    argumentId: DEST,
    name: "搬送先",
  });
  expect(names(renamed)).toEqual(["搬送先", "番号", "備考"]);
  expect(renamed.screens).toEqual(project.screens);
  const move = (direction: "up" | "down", argumentId: string) =>
    run(renamed, {
      type: "move-text-argument",
      symbolId,
      argumentId,
      direction,
    });
  expect(names(move("up", EXTRA))).toEqual(["搬送先", "備考", "番号"]);
  expect(names(move("down", DEST))).toEqual(["番号", "搬送先", "備考"]);
  expect(move("up", DEST)).toBe(renamed);
  expect(move("down", EXTRA)).toBe(renamed);
});

it("explains a declaration name or id that cannot be used", () => {
  const project = load();
  const add = (name: string, argumentId = EXTRA) =>
    run(project, { type: "add-text-argument", symbolId, argumentId, name });
  expect(() => add("  ")).toThrow(/入力してください/);
  expect(() => add("行き先")).toThrow(/同じ名前/);
  expect(() => add("a\nb")).toThrow(/改行/);
  expect(() => add("𠮷".repeat(41))).toThrow(/40文字以内/);
  expect(names(add("𠮷".repeat(40)))).toHaveLength(3);
  expect(() => add("別", DEST)).toThrow(/ID が重複/);
  const rename = (name: string, argumentId = DEST) =>
    run(project, { type: "rename-text-argument", symbolId, argumentId, name });
  expect(rename("行き先")).toBe(project);
  expect(() => rename("番号")).toThrow(/同じ名前/);
  expect(() => rename("別", EXTRA)).toThrow(/見つかりません/);
  const full = load((input) => {
    for (let i = 0; i < 14; i++)
      input.symbols[0].textArguments.push({
        id: `0199ff45-0000-7000-8000-0000000001${10 + i}`,
        name: `n${i}`,
      });
  });
  expect(() =>
    run(full, {
      type: "add-text-argument",
      symbolId,
      argumentId: EXTRA,
      name: "17",
    }),
  ).toThrow(/16件まで/);
});

it("attaches a declaration to a fixed text and detaches it without changing the default", () => {
  const project = load();
  const detached = run(project, inDefinition(NUMBER, { textArgument: null }));
  expect(shown(detached, 0)).toEqual(shown(project, 0));
  // 配置の値は残り、付け直せば戻る。
  expect(shown(detached, 1)).toEqual(["第2工程へ", "No. -"]);
  expect(values(detached, 0, 1)).toEqual(values(project, 0, 1));
  const back = run(
    detached,
    inDefinition(NUMBER, { textArgument: { argumentId: NO } }),
  );
  expect(back.symbols).toEqual(project.symbols);
  // 新しい宣言を、付けるのと同じ 1 回の操作で作る。
  const result = recordEdit(
    detached,
    emptyHistory(),
    inDefinition(NUMBER, {
      textArgument: { argumentId: EXTRA, create: "通し番号" },
    }),
    "edit",
  );
  expect(names(result.project)).toEqual(["行き先", "番号", "通し番号"]);
  expect(result.history.past).toHaveLength(1);
  expect(
    travelHistory(result.project, result.history, "undo", "edit").project
      .symbols,
  ).toEqual(detached.symbols);
  expect(() =>
    run(project, inDefinition(PLATE, { textArgument: { argumentId: EXTRA } })),
  ).toThrow(/見つかりません/);
  expect(() =>
    run(project, {
      type: "update",
      screenId,
      objectId: placement(0),
      patch: { textArgument: { argumentId: DEST } },
    }),
  ).toThrow(/共有定義の中/);
});

it("switches a text between a value source and a declaration in one edit", () => {
  const project = load();
  expect(() =>
    run(
      project,
      inDefinition(NUMBER, { equipmentProperty: { field: "name" } }),
    ),
  ).toThrow(/割り当てられません/);
  const equipment = run(
    project,
    inDefinition(NUMBER, {
      textArgument: null,
      equipmentProperty: { field: "name" },
    }),
  );
  expect(() =>
    run(equipment, inDefinition(NUMBER, { textArgument: { argumentId: NO } })),
  ).toThrow(/付けられません/);
  const back = run(
    equipment,
    inDefinition(NUMBER, {
      equipmentProperty: null,
      textArgument: { argumentId: NO },
    }),
  );
  expect(back.symbols).toEqual(project.symbols);
});

it("keeps the reference when the label form changes words or style", () => {
  const project = load();
  const { textArgument, ...label } = (
    project.symbols[0].objects[0].shape as any
  ).label;
  const relabeled = run(
    project,
    inDefinition(PLATE, { label: { ...label, text: "搬送先" } }),
  );
  expect((relabeled.symbols[0].objects[0].shape as any).label).toEqual({
    ...label,
    text: "搬送先",
    textArgument,
  });
  expect(shown(relabeled, 0)[0]).toBe("搬送先");
  expect(shown(relabeled, 1)[0]).toBe("第2工程へ");
});

it("sets, empties and resets a placement value, and undo tells them apart", () => {
  const project = load();
  const target = placement(0);
  const set = recordEdit(
    project,
    emptyHistory(),
    setValues(target, {
      [DEST]: { text: "a\r\nb", translatedText: "To a" },
    }),
    "edit",
  );
  expect(values(set.project, 0, 0)).toEqual({
    [DEST]: { text: "a\nb", textTranslations: { en: "To a" } },
  });
  // 訳を省くと残り、空で消える。
  const kept = run(set.project, setValues(target, { [DEST]: { text: "c" } }));
  expect(values(kept, 0, 0)![DEST]).toEqual({
    text: "c",
    textTranslations: { en: "To a" },
  });
  const untranslated = run(
    kept,
    setValues(target, { [DEST]: { text: "c", translatedText: "" } }),
  );
  expect(values(untranslated, 0, 0)![DEST]).toEqual({ text: "c" });
  const empty = recordEdit(
    set.project,
    set.history,
    setValues(target, { [DEST]: { text: "" } }),
    "edit",
  );
  expect(values(empty.project, 0, 0)).toEqual({ [DEST]: { text: "" } });
  const reset = recordEdit(
    empty.project,
    empty.history,
    setValues(target, { [DEST]: null }),
    "edit",
  );
  expect(values(reset.project, 0, 0)).toBeUndefined();
  const undone = travelHistory(reset.project, reset.history, "undo", "edit");
  expect(values(undone.project, 0, 0)).toEqual({ [DEST]: { text: "" } });
  expect(() =>
    run(
      project,
      setValues(target, { [DEST]: { text: "", translatedText: "x" } }),
    ),
  ).toThrow(/訳も空/);
  expect(() =>
    run(project, setValues(target, { [EXTRA]: { text: "x" } })),
  ).toThrow(/見つかりません/);
  expect(() =>
    run(project, setValues(target, { [DEST]: { text: "あ".repeat(1001) } })),
  ).toThrow(/1000文字以内/);
  expect(() =>
    run(project, inDefinition(PLATE, { textValues: { [DEST]: null } })),
  ).toThrow(/Symbol 配置にだけ/);
});

const removal = (project: Project, argumentId = NO, id = symbolId) =>
  planTextArgumentRemoval(project, id, argumentId)!;
const remove = (
  confirmed: TextArgumentRemoval,
  id = symbolId,
): EditCommand => ({
  type: "remove-text-argument",
  symbolId: id,
  argumentId: confirmed.argumentId,
  confirmed,
});

it("removes a declaration only when unused, with exactly the confirmed values", () => {
  const project = load();
  const used = load((input) => {
    input.symbols[0].objects[1].visible = false;
    input.symbols[0].objects[1].locked = true;
  });
  // 非表示・ロック中の文字も数える。
  expect(textArgumentUsages(used.symbols[0], NO).map(({ id }) => id)).toEqual([
    NUMBER,
  ]);
  expect(() => run(used, remove(removal(used)))).toThrow(/使っている/);

  const unused = run(project, inDefinition(NUMBER, { textArgument: null }));
  const confirmed = removal(unused);
  // ひな形の画面の配置も数える。
  expect(confirmed.values).toHaveLength(6);
  const stale = (from: Project, plan = confirmed) =>
    expect(() => run(from, remove(plan))).toThrow(/確かめ直して/);
  stale(unused, { ...confirmed, values: [] });
  stale(unused, { ...confirmed, values: confirmed.values.slice(1) });
  // 確かめた後に、訳・値の数・宣言の名前が変わっていたら消さない。
  stale(
    run(
      unused,
      setValues(placement(1), { [NO]: { text: "No. 2", translatedText: "x" } }),
    ),
  );
  stale(run(unused, setValues(placement(1), { [NO]: null })));
  stale(
    run(unused, {
      type: "rename-text-argument",
      symbolId,
      argumentId: NO,
      name: "通し番号",
    }),
  );

  const result = recordEdit(unused, emptyHistory(), remove(confirmed), "edit");
  expect(names(result.project)).toEqual(["行き先"]);
  expect(values(result.project, 0, 1)).toEqual({
    [DEST]: values(project, 0, 1)![DEST],
  });
  const undone = travelHistory(result.project, result.history, "undo", "edit");
  expect(undone.project.screens).toEqual(unused.screens);
  expect(undone.project.symbols).toEqual(unused.symbols);
});

// 差し替え先は「行き先」だけが同じ名前で、id は別。
const OTHER = "0199ff45-0000-7000-8000-000000000050";
const withOther = () =>
  load((input) => {
    const copy = structuredClone(input.symbols[0]);
    copy.id = OTHER;
    copy.textArguments = [{ id: EXTRA, name: "行き先" }];
    copy.objects[0].id = "0199ff45-0000-7000-8000-000000000051";
    copy.objects[0].shape.label.textArgument.argumentId = EXTRA;
    copy.objects = [copy.objects[0]];
    input.symbols.push(copy);
  });
const swap = (
  objectId: string,
  to = OTHER,
  symbolSwap?: SymbolSwapPlan,
): EditCommand => ({
  type: "update",
  screenId,
  objectId,
  patch: { symbolId: to, symbolSwap },
});
const swapPlan = (project: Project, to = OTHER) =>
  planSymbolSwap(project, project.screens[0].objects[1], to)!;

it("moves values by declaration name when a placement switches definitions", () => {
  const project = withOther();
  const plan = swapPlan(project);
  expect(plan.values.map(({ name, target }) => [name, target])).toEqual([
    ["行き先", EXTRA],
    ["番号", undefined],
  ]);
  expect(() => run(project, swap(placement(1)))).toThrow(/「番号」/);
  const result = recordEdit(
    project,
    emptyHistory(),
    swap(placement(1), OTHER, plan),
    "edit",
  );
  expect(values(result.project, 0, 1)).toEqual({
    [EXTRA]: values(project, 0, 1)![DEST],
  });
  expect(
    travelHistory(result.project, result.history, "undo", "edit").project
      .screens,
  ).toEqual(project.screens);
  // 捨てる値が無ければ確かめは要らない。同じ定義なら何も変えない。
  expect(values(run(project, swap(placement(2))), 0, 2)).toEqual({
    [EXTRA]: { text: "予備" },
  });
  expect(run(project, swap(placement(1), symbolId))).toBe(project);
});

it("refuses a swap confirmed for another definition, mapping or value", () => {
  const project = withOther();
  const plan = swapPlan(project);
  const stale = (from: Project) =>
    expect(() => run(from, swap(placement(1), OTHER, plan))).toThrow(
      /確かめ直して/,
    );
  const rename = (
    from: Project,
    id: string,
    argumentId: string,
    name: string,
  ) =>
    run(from, { type: "rename-text-argument", symbolId: id, argumentId, name });

  // 複製した定義は宣言の id が同じ。そこへ移した後は、値が同じでも古い確認を使えない。
  const duplicated = run(project, { type: "duplicate-symbol", symbolId });
  const copy = duplicated.symbols.at(-1)!.id;
  const moved = run(duplicated, swap(placement(1), copy));
  expect(values(moved, 0, 1)).toEqual(values(project, 0, 1));
  stale(moved);
  stale(rename(moved, copy, NO, "設備番号"));
  // 今の定義の宣言の名前だけが変わった。
  stale(rename(project, symbolId, NO, "設備番号"));
  // 差し替え先の名前が変わり、移すはずの値の行き先が無くなった。
  stale(rename(project, OTHER, EXTRA, "搬送先"));
  // 移す値の文言が変わった。
  stale(run(project, setValues(placement(1), { [DEST]: { text: "別" } })));
  // 別の差し替え先・別の配置・差し替えた後の再送にも使えない。
  expect(() => run(duplicated, swap(placement(1), copy, plan))).toThrow(
    /確かめ直して/,
  );
  expect(() => run(project, swap(placement(4), OTHER, plan))).toThrow(
    /確かめ直して/,
  );
  stale(run(project, swap(placement(1), OTHER, plan)));
});

it("refuses a removal confirmed for a duplicated definition", () => {
  const unused = run(load(), inDefinition(NUMBER, { textArgument: null }));
  const duplicated = run(unused, { type: "duplicate-symbol", symbolId });
  const copy = duplicated.symbols.at(-1)!.id;
  const confirmed = removal(duplicated, NO, copy);
  expect(confirmed.values).toEqual([]);
  expect(() => run(duplicated, remove(confirmed, symbolId))).toThrow(
    /確かめ直して/,
  );
  expect(names(run(duplicated, remove(confirmed, copy)), 1)).toEqual([
    "行き先",
  ]);
});

it("copies a definition's text as a fixed text", () => {
  const project = load();
  const text = copyObjects(project, symbolId, [PLATE, NUMBER], "a");
  // 元の文字は変えない。
  expect(project.symbols).toEqual(load().symbols);
  const pasted = paste(project, text, "a");
  const [plate, number] = pasted.screens[0].objects
    .slice(-2)
    .map(({ shape }) => shape as any);
  expect(plate.label).toMatchObject({
    text: "行き先",
    textTranslations: { en: "Destination" },
  });
  expect(plate.label).not.toHaveProperty("textArgument");
  expect(number.text).toBe("No. -");
  expect(number).not.toHaveProperty("textArgument");
  // 定義の中での複製は、同じ宣言を指したまま。
  const duplicated = run(project, {
    type: "duplicate",
    screenId,
    definitionId: symbolId,
    objectId: NUMBER,
  });
  expect(textArgumentUsages(duplicated.symbols[0], NO)).toHaveLength(2);
});

it("keeps declarations, values and translations through a .bantoscada package", async () => {
  const project = load();
  const store = new AssetStore();
  const file = await writeProjectPackage(project, store);
  const opened = await readProjectFile(file);
  expect(opened.project).toEqual(project);
  opened.store.dispose();
  store.dispose();
});
