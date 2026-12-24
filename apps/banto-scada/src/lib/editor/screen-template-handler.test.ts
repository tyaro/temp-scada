import { describe, expect, it } from "vitest";
import sample from "../../../../../examples/screen-template.project.json";
import cases from "../../../../../examples/screen-template-cases.json";
import minimal from "../../../../../examples/minimal.project.json";
import equipment from "../../../../../examples/equipment-symbol.project.json";
import { bindingReferences } from "../binding-references";
import { applyCommand, type EditCommand } from "../editor";
import { copyObjects, copyObjectSnapshot } from "../clipboard";
import { navButtonAction, navButtonDisabled } from "../nav-button";
import {
  equipmentNeeds,
  templateEquipmentProblem,
  suggestTemplateEquipment,
  templateEquipmentColumns,
} from "../designer/template-equipment";
import { templateTranslationLocale } from "../designer/forms/screen-template-form";
import { parseProject, type Project } from "../project";
import { screenViewOptions } from "../screen-references";
import {
  expandProject,
  screenEquipmentIds,
  templateRowScreen,
} from "../screen-template";
import { templateFieldResult } from "../designer/template-row";

const load = (value: unknown) => parseProject(JSON.stringify(value));
const run = (project: Project, ...commands: EditCommand[]) =>
  commands.reduce((next, item) => applyCommand(next, item, "edit"), project);
const base = load(sample);
const template = base.screens[1];
const screenId = template.id;
const rows = template.template!.instances;

/** 共通の契約 `screen-template-cases.json` の、名前で選んだ見本。 */
function contractProject(name: string): Project {
  const { edits } = cases.find((item) => item.name === name)! as {
    edits: { path: string; value?: unknown }[];
  };
  const next = structuredClone(sample) as unknown;
  for (const { path, value } of edits) {
    const keys = path.split("/").slice(1);
    const key = keys.pop()!;
    const parent = keys.reduce(
      (item, part) => (item as Record<string, unknown>)[part],
      next,
    ) as Record<string, unknown> | unknown[];
    if (Array.isArray(parent) && key === "-") parent.push(value);
    else (parent as Record<string, unknown>)[key] = value;
  }
  return load(next);
}

/** 画面 2 枚（1 枚目は普通の画面、2 枚目に `{` を含む文字の Text）。 */
function plain() {
  let project = run(load(minimal), {
    type: "create-screen",
    name: "装置 {A}",
    width: 800,
    height: 600,
  });
  const id = project.screens.at(-1)!.id;
  project = run(project, { type: "add", screenId: id, kind: "text" });
  return { project, id };
}

describe("ひな形にする・普通の画面に戻す", () => {
  it("最初の行を作り、{ } は同じ表示のまま文字として残す", () => {
    const { project, id } = plain();
    const made = run(project, { type: "make-screen-template", screenId: id });
    const screen = made.screens.find((s) => s.id === id)!;
    expect(screen.name).toBe("装置 {{A}}");
    expect(screen.template).toMatchObject({
      parameters: [],
      instances: [{ values: {} }],
    });
    const page = expandProject(made).screens.at(-1)!;
    expect(page.id).toBe(screen.template!.instances[0].id);
    expect(page.name).toBe("装置 {A}");
    const cleared = run(
      made,
      { type: "remove-template-row", screenId: id, rowId: page.id },
      { type: "clear-screen-template", screenId: id },
    );
    expect(cleared.screens).toEqual(project.screens);
  });
  it("1 枚だけの画面もひな形にできるが、最後のページは消せない", () => {
    const only = load(minimal);
    only.screens = [only.screens[0]];
    const id = only.screens[0].id;
    const made = run(load(only), {
      type: "make-screen-template",
      screenId: id,
    });
    expect(() =>
      run(made, {
        type: "remove-template-row",
        screenId: id,
        rowId: made.screens[0].template!.instances[0].id,
      }),
    ).toThrow("表示する画面がありません");
  });
  it("行が残っているひな形は戻せない", () => {
    expect(() =>
      run(base, { type: "clear-screen-template", screenId }),
    ).toThrow("表の行をすべて消してから");
  });
  it("行き先・開始画面に使われている画面はひな形にできない", () => {
    const { project, id } = plain();
    const started = run(project, {
      type: "set-operator-frame",
      frame: { startScreenId: id },
    });
    expect(() =>
      run(started, { type: "make-screen-template", screenId: id }),
    ).toThrow("この画面は運転表示の開始画面です");
    // 見本のメニューは、ひな形の「メニューへ」のボタンの行き先。
    expect(() =>
      run(base, {
        type: "make-screen-template",
        screenId: base.screens[0].id,
      }),
    ).toThrow("画面切替ボタンの行き先です");
  });
  it("機器のある画面をひな形にすると、最初の行はその機器自身を指す", () => {
    const project = load(equipment);
    const screen = project.screens.find((s) =>
      s.objects.some((o) => o.shape.type === "symbol" && o.shape.equipmentId),
    )!;
    const made = run(project, {
      type: "make-screen-template",
      screenId: screen.id,
    });
    const template = made.screens.find((s) => s.id === screen.id)!.template!;
    const [row] = template.instances;
    const used = screenEquipmentIds(screen);
    expect(used.length).toBeGreaterThan(0);
    expect(row.equipment).toEqual(
      Object.fromEntries(used.map((id) => [id, id])),
    );
    const page = expandProject(made).screens.find((s) => s.id === row.id)!;
    expect(screenEquipmentIds(page)).toEqual(used);
    // 対応の無い行・同じ機器を指す行は足せない。
    expect(() =>
      run(made, { type: "add-template-row", screenId: screen.id }),
    ).toThrow(/2 行目: 機器「.+」に対応する機器がありません/u);
    expect(() =>
      run(made, {
        type: "duplicate-template-row",
        screenId: screen.id,
        rowId: row.id,
      }),
    ).toThrow("は 1 行目でも使っています");
    // 機器を選べば足せる。元の行の機器は変わらない。
    const spare = {
      ...structuredClone(project.equipment!.find((e) => e.id === used[0])!),
      id: "0199f700-0000-7000-8000-0000000000e1",
      code: "SPARE-1",
    };
    const spare2 = {
      ...spare,
      id: "0199f700-0000-7000-8000-0000000000e2",
      code: "SPARE-2",
    };
    // 残りの機器は共通にして、1 台だけを行ごとに替える。
    let ready = load({
      ...made,
      equipment: [...made.equipment!, spare, spare2],
    });
    for (const equipmentId of used.slice(1))
      ready = run(ready, {
        type: "set-template-equipment",
        screenId: screen.id,
        equipmentId,
        targets: "shared",
      });
    const at = (p: Project) => p.screens.find((s) => s.id === screen.id)!;
    expect(at(ready).template!.sharedEquipment ?? []).toEqual(used.slice(1));
    const column = { [used[0]]: spare.id };
    expect(
      suggestTemplateEquipment(ready, at(ready).template!, [
        { key: "x", from: used[0] },
      ]).x,
    ).not.toBe(used[0]);
    const added = run(ready, {
      type: "duplicate-template-row",
      screenId: screen.id,
      rowId: row.id,
      equipment: column,
    });
    expect(at(added).template!.instances.map((r) => r.equipment)).toEqual([
      { [used[0]]: used[0] },
      column,
    ]);
    // 表の値と一緒に、2 つの行の機器を入れ替えられる。
    const [first, second] = at(added).template!.instances;
    const swapped = run(added, {
      type: "set-template-values",
      screenId: screen.id,
      values: {},
      equipment: { [first.id]: column, [second.id]: { [used[0]]: used[0] } },
    });
    expect(
      expandProject(swapped)
        .screens.filter((s) => [first.id, second.id].includes(s.id))
        .map((s) => screenEquipmentIds(s)[0]),
    ).toEqual([spare.id, used[0]]);
    // 使っている機器の指定は外せない。空にもできない。
    for (const command of [
      {
        type: "set-template-equipment",
        screenId: screen.id,
        equipmentId: used[0],
        targets: null,
      },
      {
        type: "set-template-values",
        screenId: screen.id,
        values: {},
        equipment: { [first.id]: { [used[0]]: "" } },
      },
    ] as const)
      expect(() => run(added, command)).toThrow("に対応する機器がありません");
    // 共通にすると行の対応は消え、行ごとに戻せる。
    const common = run(added, {
      type: "set-template-equipment",
      screenId: screen.id,
      equipmentId: used[0],
      targets: "shared",
    });
    expect(at(common).template!.instances.every((r) => !r.equipment)).toBe(
      true,
    );
    const fields = [first, second].map(({ id }) => ({
      key: id,
      from: used[0],
    }));
    const suggested = suggestTemplateEquipment(
      common,
      at(common).template!,
      fields,
    );
    expect(suggested[first.id]).toBe(used[0]);
    expect(suggested[second.id]).not.toBe(used[0]);
    const back = run(common, {
      type: "set-template-equipment",
      screenId: screen.id,
      equipmentId: used[0],
      targets: { [first.id]: spare.id, [second.id]: spare2.id },
    });
    expect(templateEquipmentColumns(at(back), at(back).template!)).toEqual([
      used[0],
    ]);
    expect(at(back).template!.sharedEquipment ?? []).toEqual(used.slice(1));
    // 表だけが使う機器（部品を消した後など）も、台帳から消せない。
    const target = made.screens.find((s) => s.id === screen.id)!;
    const unused = structuredClone(made);
    unused.screens.find((s) => s.id === screen.id)!.objects = [];
    unused.screens.find((s) => s.id === screen.id)!.groups = [];
    expect(() =>
      run(load(unused), { type: "remove-equipment", equipmentId: used[0] }),
    ).toThrow(`ひな形「${target.name}」の表で使用中の機器は削除できません`);
  });
});

describe("部品を置く前の機器の割付け（#669 レビュー）", () => {
  const ids = [1, 2, 3, 4].map(
    (n) => `0199f700-0000-7000-8000-0000000000a${n}`,
  );
  const source = load(equipment);
  const project = load({
    ...base,
    equipmentTypes: source.equipmentTypes,
    equipment: ids.map((id, index) => ({
      ...source.equipment![0],
      id,
      code: `E-${index + 1}`,
    })),
  });
  const rowIds = rows.map((row) => row.id);
  const assign = (
    from: string,
    targets: string[] | "shared" | null,
    on = project,
  ) =>
    run(on, {
      type: "set-template-equipment",
      screenId,
      equipmentId: from,
      targets: Array.isArray(targets)
        ? Object.fromEntries(rowIds.map((id, index) => [id, targets[index]]))
        : targets,
    });
  it("重なり・共通との衝突を、置く前に断る", () => {
    expect(() => assign(ids[0], [ids[0], ids[1], ids[1]])).toThrow(
      "3 行目: 機器「E-2」は 2 行目でも使っています",
    );
    const column = assign(ids[0], [ids[0], ids[1], ids[2]]);
    expect(() => assign(ids[1], "shared", column)).toThrow(
      "機器「E-2」は共通の機器なので",
    );
    const shared = assign(ids[3], "shared");
    expect(() => assign(ids[0], [ids[0], ids[1], ids[3]], shared)).toThrow(
      "機器「E-4」は共通の機器なので",
    );
    expect(() =>
      run(column, {
        type: "set-template-values",
        screenId,
        values: {},
        equipment: { [rowIds[0]]: { [ids[0]]: ids[1] } },
      }),
    ).toThrow("機器「E-2」は 1 行目でも使っています");
    expect(() =>
      run(column, {
        type: "add-template-row",
        screenId,
        equipment: { [ids[0]]: ids[2] },
      }),
    ).toThrow("4 行目: 機器「E-3」は 3 行目でも使っています");
    // 列を外すのは、いつでもできる。
    expect(assign(ids[0], null, column).screens).toEqual(project.screens);
  });
  it("選ぶ欄は、確定の前に問題を示す", () => {
    const { template: shown } = assign(ids[3], "shared").screens[1];
    const fields = rowIds.slice(0, 2).map((key) => ({ key, from: ids[0] }));
    const problem = (first: string, second: string, table = shown!) =>
      templateEquipmentProblem(project, table, fields, {
        [rowIds[0]]: first,
        [rowIds[1]]: second,
      });
    expect(problem(ids[0], ids[1])).toBeNull();
    expect(problem(ids[0], "")).toBeNull();
    expect(problem(ids[0], ids[0])).toBe("機器「E-1」を 2 か所で選んでいます");
    expect(problem(ids[0], ids[3])).toContain("全ページで共通の機器");
    const column = assign(ids[0], [ids[0], ids[1], ids[2]]).screens[1];
    expect(problem(ids[3], ids[2], column.template!)).toBe(
      "機器「E-3」はほかの行で使っています",
    );
  });
});

describe("引数", () => {
  it("足すと、どの行も引数の名前を仮の値に持つ", () => {
    const next = run(base, {
      type: "add-template-parameter",
      screenId,
      name: "unit",
    });
    for (const row of next.screens[1].template!.instances)
      expect(row.values.unit).toBe("unit");
  });
  it.each(["", "1a", "a-b", "名前", "a".repeat(33), "name"])(
    "使えない名前「%s」を拒否する",
    (name) => {
      expect(() =>
        run(base, { type: "add-template-parameter", screenId, name }),
      ).toThrow(/引数/u);
    },
  );
  it("名前を変えると中の {旧} も書き換え、ページの結果は変わらない", () => {
    const next = run(base, {
      type: "rename-template-parameter",
      screenId,
      name: "prefix",
      newName: "head",
    });
    const text = JSON.stringify(next.screens[1]);
    expect(text).toContain("{head}");
    expect(text).not.toContain("prefix");
    // 文字としての {{ }} は、二重のまま残る。
    expect(text).toContain("{{");
    expect(expandProject(next).screens).toEqual(expandProject(base).screens);
  });
  it("訳のある引数の名前を変えても、訳は残る", () => {
    const next = run(base, {
      type: "rename-template-parameter",
      screenId,
      name: "name",
      newName: "title",
    });
    expect(expandProject(next).screens).toEqual(expandProject(base).screens);
  });
  it("使っている引数は部品を示して消せず、使っていなければ消せる", () => {
    expect(() =>
      run(base, {
        type: "remove-template-parameter",
        screenId,
        name: "prefix",
      }),
    ).toThrow(/部品「.+」: 引数「prefix」を使っています/u);
    const added = run(
      base,
      { type: "add-template-parameter", screenId, name: "unit" },
      { type: "remove-template-parameter", screenId, name: "unit" },
    );
    expect(added.screens).toEqual(base.screens);
  });
});

describe("表の行", () => {
  it("行を足すとページが増える", () => {
    const next = run(base, { type: "add-template-row", screenId });
    expect(next.screens[1].template!.instances).toHaveLength(rows.length + 1);
    expect(expandProject(next).screens).toHaveLength(
      expandProject(base).screens.length + 1,
    );
  });
  it("複製は値を写して新しい id で直後に入る", () => {
    const next = run(base, {
      type: "duplicate-template-row",
      screenId,
      rowId: rows[0].id,
    });
    const after = next.screens[1].template!.instances;
    expect(after[1].values).toEqual(rows[0].values);
    expect(after[1].id).not.toBe(rows[0].id);
    expect(after[2]).toEqual(rows[1]);
  });
  it("並べ替えは id を変えず、端では何もしない", () => {
    const move = (rowId: string, direction: "up" | "down") =>
      run(base, { type: "move-template-row", screenId, rowId, direction });
    expect(
      move(rows[0].id, "down").screens[1].template!.instances.map((r) => r.id),
    ).toEqual([rows[1].id, rows[0].id, rows[2].id]);
    expect(move(rows[0].id, "up")).toBe(base);
    expect(move(rows[2].id, "down")).toBe(base);
  });
  it("行き先に使われている行は消せない（ひな形の削除も同じ）", () => {
    expect(() =>
      run(base, {
        type: "remove-template-row",
        screenId,
        rowId: rows[1].id,
      }),
    ).toThrow("2 行目のページは画面切替ボタンの行き先です");
    expect(() => run(base, { type: "remove-screen", screenId })).toThrow(
      "このひな形の 1 行目のページは画面切替ボタンの行き先です",
    );
  });
  it("値と訳をまとめて書き、空の訳は消す", () => {
    const set = (en: string) =>
      run(base, {
        type: "set-template-values",
        screenId,
        values: { [rows[1].id]: { name: "予備機" } },
        translations: {
          locale: "en",
          values: { [rows[1].id]: { name: en } },
        },
      });
    const next = set("Spare");
    expect(next.screens[1].template!.instances[1]).toMatchObject({
      values: { name: "予備機", prefix: rows[1].values.prefix },
      valueTranslations: { en: { name: "Spare" } },
    });
    expect(next.localization?.locales).toContain("en");
    expect(
      set("").screens[1].template!.instances[1].valueTranslations?.en,
    ).toBeUndefined();
  });
  it("訳の欄は、2 言語の Project か訳のある行があるときだけ", () => {
    const one = { parameters: [], instances: [{ id: "a", values: {} }] };
    expect(templateTranslationLocale({}, one)).toBeNull();
    expect(
      templateTranslationLocale(
        { localization: { defaultLocale: "en", locales: ["en", "ja"] } },
        one,
      ),
    ).toBe("ja");
  });
});

it("ひな形の複製は引数だけを写し、行は写さない", () => {
  const copy = run(base, {
    type: "duplicate-screen",
    screenId,
  }).screens.at(-1)!;
  expect(copy.template).toEqual({
    parameters: template.template!.parameters,
    instances: [],
  });
});

it("行のページは、ボタンの行き先と開始画面に選べて、ひな形は選べない", () => {
  const menu = base.screens[0];
  const button = menu.objects.find((o) => o.shape.type === "navButton")!;
  const point = (id: string) =>
    run(base, {
      type: "update",
      screenId: menu.id,
      objectId: button.id,
      patch: {
        navButton: {
          ...button.shape,
          target: { kind: "screen", screenId: id },
        },
      },
    } as EditCommand);
  expect(JSON.stringify(point(rows[2].id).screens[0].objects)).toContain(
    rows[2].id,
  );
  expect(() => point(screenId)).toThrow("行き先の画面が見つかりません");
  const start = (id: string) =>
    run(base, { type: "set-operator-frame", frame: { startScreenId: id } });
  expect(start(rows[0].id).operatorFrame?.startScreenId).toBe(rows[0].id);
  expect(() => start(screenId)).toThrow("ひな形の画面は");
});

it("行のページは埋め込めて、使っている間は消せない", () => {
  const menu = base.screens[0].id;
  const added = run(base, {
    type: "create-screen",
    name: "一覧",
    width: 800,
    height: 600,
  });
  const owner = added.screens.at(-1)!.id;
  const options = screenViewOptions(added, owner).map((item) => item.id);
  expect(options).toEqual([menu, ...rows.map((row) => row.id), owner]);
  const viewed = run(added, {
    type: "add-screen-view",
    screenId: owner,
    sourceScreenId: rows[0].id,
    frame: { x: 0, y: 0, width: 200, height: 100 },
  } as EditCommand);
  expect(() =>
    run(viewed, { type: "remove-template-row", screenId, rowId: rows[0].id }),
  ).toThrow("1 行目のページは埋込表示で使用中です");
  // 埋め込んだページごとコピーできる。
  const view = viewed.screens.at(-1)!.objects[0];
  const copied = copyObjectSnapshot(viewed, owner, [view.id], "test");
  expect(copied.project.screens[1].id).toBe(rows[0].id);
});

describe("表示する行", () => {
  it("行の値を当てても、画面と部品の id はひな形のまま", () => {
    const shown = templateRowScreen(template, rows[1]);
    const page = expandProject(base).screens.find((s) => s.id === rows[1].id)!;
    expect(shown.id).toBe(screenId);
    expect(shown.template).toBeUndefined();
    expect(shown.name).toBe(page.name);
    expect(shown.objects.map((o) => o.id)).toEqual(
      template.objects.map((o) => o.id),
    );
    // 中身（文字・タグ）は、運転表示のページと同じ。
    const content = (objects: typeof shown.objects) =>
      objects.map(({ shape }) => ("binding" in shape ? shape.binding : null));
    expect(content(shown.objects)).toEqual(content(page.objects));
    // 元の画面は変えない。
    expect(template.name).toContain("{name}");
  });
  it("機器もその行の機器に替え、共通の機器は替えない", () => {
    const project = load(equipment);
    const source = project.screens.find((s) => screenEquipmentIds(s).length)!;
    const [id] = screenEquipmentIds(source);
    const row = { id: "row", values: {}, equipment: { [id]: "other" } };
    const shown = (sharedEquipment?: string[]) =>
      screenEquipmentIds(
        templateRowScreen(
          {
            ...source,
            template: { parameters: [], instances: [row], sharedEquipment },
          },
          row,
        ),
      );
    expect(shown()[0]).toBe("other");
    expect(shown([id])[0]).toBe(id);
    expect(screenEquipmentIds(source)[0]).toBe(id);
  });
  const definition = {
    parameters: [{ name: "p" }],
    instances: [],
  };
  const row = {
    id: "r",
    values: { p: "A1" },
    valueTranslations: { en: { p: "Unit A1" } },
  };
  it.each([
    ["{p}.PV", row, undefined, { text: "A1.PV" }],
    ["{p} {{x}}", row, "en", { text: "Unit A1 {x}" }],
    ["固定", row, undefined, null],
    ["{p}.PV", undefined, undefined, null],
    ["{q}", undefined, undefined, { error: "引数「q」は宣言にありません" }],
    ["{p", row, undefined, { error: expect.stringContaining("対応") }],
  ])("欄の結果: %s", (text, shown, locale, expected) => {
    expect(templateFieldResult(text, definition, shown, locale)).toEqual(
      expected,
    );
  });
  it("ひな形でない画面では何も出さない", () => {
    expect(templateFieldResult("{q", undefined, undefined)).toBeNull();
  });
});

describe("行ごとに隠す部品（T4）", () => {
  const [, title, , value, unit] = template.objects.map((object) => object.id);
  /** 2 行目で部品（既定は見出しと測定値）を隠した Project。 */
  const hiding = (ids = [title, value]) => {
    const next = structuredClone(base);
    next.screens[1].template!.instances[1].hiddenObjectIds = ids;
    return parseProject(JSON.stringify(next));
  };
  const hidden = (project: Project) =>
    project.screens[1].template!.instances.map((row) => row.hiddenObjectIds);

  it("部品を消すと、行の隠す部品からも外れる", () => {
    const one = run(hiding([title, unit]), {
      type: "remove",
      screenId,
      objectId: title,
    });
    expect(hidden(one)).toEqual([undefined, [unit], undefined]);
    const none = run(one, { type: "remove", screenId, objectId: unit });
    expect(hidden(none)).toEqual([undefined, undefined, undefined]);
    expect(expandProject(none).screens).toHaveLength(4);
  });
  it("行を複製すると、隠す部品も写す", () => {
    const copied = run(hiding(), {
      type: "duplicate-template-row",
      screenId,
      rowId: rows[1].id,
    });
    expect(hidden(copied)[2]).toEqual([title, value]);
  });
  it("隠した部品は、そのページのタグに入らない", () => {
    const tags = bindingReferences(expandProject(hiding())).map(
      (row) => row.externalName,
    );
    expect(tags).toContain("LINE1.AN2.RUN");
    expect(tags).not.toContain("LINE1.AN2.PV");
    expect(tags).toContain("LINE1.AN1.PV");
  });
  it("隠す・出すを 1 つのコマンドで行い、並びは部品の順になる", () => {
    const command = {
      type: "set-template-hidden",
      screenId,
      rowId: rows[1].id,
    } as const;
    const both = run(base, {
      ...command,
      objectIds: [unit, title],
      hidden: true,
    });
    expect(hidden(both)).toEqual([undefined, [title, unit], undefined]);
    const shown = both.screens[1].template!.instances[1];
    expect(
      templateRowScreen(both.screens[1], shown)
        .objects.filter((object) => object.visible === false)
        .map((object) => object.id),
    ).toEqual([title, unit]);
    // 表示プレビューでは、運転表示のページと同じく取り除く。
    expect(
      templateRowScreen(both.screens[1], shown, "preview").objects,
    ).toHaveLength(template.objects.length - 2);
    const one = run(both, { ...command, objectIds: [title], hidden: false });
    expect(hidden(one)).toEqual([undefined, [unit], undefined]);
    const none = run(one, { ...command, objectIds: [unit], hidden: false });
    expect(none.screens).toEqual(base.screens);
    expect(() =>
      run(base, { ...command, objectIds: ["none"], hidden: true }),
    ).toThrow("部品が見つかりません");
  });
  it("隠した部品だけが使う機器は、行の機器として聞かない", () => {
    const objects = [
      { id: "a", shape: { type: "symbol", equipmentId: "pump" } },
      { id: "b", shape: { type: "symbol", equipmentId: "valve" } },
      { id: "c", shape: { type: "symbol", equipmentId: "valve" } },
    ] as unknown as Parameters<typeof equipmentNeeds>[0]["objects"];
    const row = { id: "r", values: {}, hiddenObjectIds: ["a", "b"] };
    const needs = (from: string, of?: typeof row) =>
      equipmentNeeds({ objects })(of)(from);
    expect(needs("pump", row)).toBe(false);
    expect(needs("valve", row)).toBe(true);
    expect(needs("notPlaced", row)).toBe(true);
    expect(needs("pump")).toBe(true);
  });
  it("隠した機器の対応が残っていても、ほかの編集ができる（#673 レビュー）", () => {
    // 共通の契約の見本: 2 行目は P-101 の部品を隠し、対応が 3 行目と重なっている。
    const project = contractProject(
      "隠した部品の機器の対応は残せて、ほかの行と重なってもよい",
    );
    const at = (next: Project) => next.screens[1].template!;
    const row = at(project).instances[1];
    const [[from, to]] = Object.entries(row.equipment!);
    expect(at(project).instances[2].equipment![from]).toBe(to);

    const named = run(project, {
      type: "import-template-rows",
      screenId,
      rows: [{ rowId: row.id, values: { name: "予備機" } }],
    });
    expect(at(named).instances[1].values.name).toBe("予備機");
    expect(at(named).instances[1].equipment).toEqual(row.equipment);

    // まだ置いていない機器を足すことはでき、その重なりは今までどおり断る。
    const valve = project.equipment!.find(({ code }) => code === "V-101")!.id;
    const assign = (targets: Record<string, string>) =>
      run(project, {
        type: "set-template-equipment",
        screenId,
        equipmentId: valve,
        targets,
      });
    const [first, second] = at(project).instances;
    expect(
      at(assign({ [first.id]: valve })).instances[0].equipment![valve],
    ).toBe(valve);
    expect(() => assign({ [first.id]: valve, [second.id]: valve })).toThrow(
      "機器「V-101」は 1 行目でも使っています",
    );

    // 部品を出すと、重なりを断る。
    const shown = structuredClone(project);
    delete at(shown).instances[1].hiddenObjectIds;
    expect(() => parseProject(JSON.stringify(shown))).toThrow(
      "は 2 行目でも使っています",
    );
  });
  it("行と機器が多くても、表のセルをたどるのは 1 回（#674 レビュー）", () => {
    let reads = 0;
    const cells = Array.from({ length: 100 }, (_, r) =>
      Array.from({ length: 32 }, (_, c) => ({
        get equipmentSlot() {
          reads++;
          return { equipmentId: `e${(r * 32 + c) % 100}`, slotName: "run" };
        },
      })),
    );
    const objects = [
      { id: "table", shape: { type: "table", cells } },
      { id: "extra", shape: { type: "symbol", equipmentId: "e100" } },
    ] as unknown as Parameters<typeof equipmentNeeds>[0]["objects"];
    const needs = equipmentNeeds({ objects });
    for (let n = 0; n < 99; n++) {
      const needed = needs({ hiddenObjectIds: ["extra"] });
      for (let e = 0; e <= 100; e++) expect(needed(`e${e}`)).toBe(e < 100);
    }
    expect(reads).toBe(3200);
  });
});

describe("次のページ・前のページのボタン（T4）", () => {
  const menuId = base.screens[0].id;
  const added = run(base, { type: "add", screenId, kind: "navButton" });
  const button = added.screens[1].objects.at(-1)!;
  const set = (project: Project, kind: "nextPage" | "previousPage") =>
    run(project, {
      type: "update",
      screenId,
      objectId: button.id,
      patch: {
        navButton: {
          target: { kind },
          label: "次",
          fontSize: 16,
          fill: "#334155",
          textColor: "#f8fafc",
        },
      },
    });
  const project = set(added, "nextPage");
  const target = (screen: { objects: Project["screens"][0]["objects"] }) => {
    const { shape } = screen.objects.at(-1)!;
    return shape.type === "navButton" ? shape.target : null;
  };

  it("プレビューの行の表示では隣の行へ移り、編集と引数のままでは決めない", () => {
    const [saved] = project.screens.filter(({ id }) => id === screenId);
    expect(target(templateRowScreen(saved, rows[0], "preview"))).toEqual({
      kind: "screen",
      screenId: rows[1].id,
    });
    expect(target(templateRowScreen(saved, rows[2], "preview"))).toBe(
      undefined,
    );
    expect(target(templateRowScreen(saved, rows[0]))).toEqual({
      kind: "nextPage",
    });
    const { shape } = saved.objects.at(-1)!;
    if (shape.type !== "navButton") throw new Error();
    const history = { canBack: true, canForward: true };
    expect(navButtonAction(shape, true, history)).toBeUndefined();
    expect(navButtonDisabled(shape, true, history)).toBe(true);
  });
  it("表の行は、隣のボタンがあっても消せる", () => {
    const next = run(
      project,
      { type: "remove", screenId: menuId, objectId: menuButton(1) },
      { type: "remove-template-row", screenId, rowId: rows[1].id },
    );
    expect(target(expandProject(next).screens[1])).toEqual({
      kind: "screen",
      screenId: rows[2].id,
    });
  });
  it("コピーは行き先を保ち、普通の画面へ貼ると行き先を外す", () => {
    const text = copyObjects(project, screenId, [button.id], "origin");
    const paste = (id: string) => {
      const next = run(project, {
        type: "paste",
        screenId: id,
        text,
        origin: "origin",
        center: { x: 300, y: 300 },
      });
      return target(next.screens.find((screen) => screen.id === id)!);
    };
    expect(paste(screenId)).toEqual({ kind: "nextPage" });
    expect(paste(menuId)).toBeUndefined();
  });
  it("ボタンが残っている間は、普通の画面に戻せない", () => {
    const emptied = run(
      project,
      ...[1, 2, 3].map((n) => ({
        type: "remove" as const,
        screenId: menuId,
        objectId: menuButton(n - 1),
      })),
      ...rows.map((row) => ({
        type: "remove-template-row" as const,
        screenId,
        rowId: row.id,
      })),
    );
    expect(() =>
      run(emptied, { type: "clear-screen-template", screenId }),
    ).toThrow("ひな形の画面のボタンにだけ指定できます");
  });
});

/** メニューの画面の、`index` 番目の行へ移るボタン。 */
function menuButton(index: number): string {
  return base.screens[0].objects.find(
    ({ shape }) =>
      shape.type === "navButton" &&
      shape.target?.kind === "screen" &&
      shape.target.screenId === rows[index].id,
  )!.id;
}
