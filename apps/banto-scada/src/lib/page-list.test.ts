import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import cases from "../../../../examples/page-list-cases.json";
import template from "../../../../examples/screen-template.project.json";
import { copyObjects, parseClipboard } from "./clipboard";
import { objectFormCommand } from "./designer/forms/object-form";
import { objectFormValues } from "./designer/numeric-properties";
import { applyCommand, type EditCommand } from "./editor";
import { pageListCells } from "./page-list";
import { parseProject, type PageListShape, type Project } from "./project";

it.each(cases)("page list contract: $name", (item) => {
  const { valid, object, error, operatorFrame } = item as typeof item & {
    error?: string;
    operatorFrame?: unknown;
  };
  const value = structuredClone(sample) as any;
  value.screens[0].objects.push(object);
  if (operatorFrame) value.operatorFrame = operatorFrame;
  const parse = () => parseProject(JSON.stringify(value));
  if (valid) expect(parse()).toEqual(value);
  else expect(parse).toThrow(error);
});

describe("page list layout", () => {
  const screens = ["a", "b", "c"].map((id) => ({ id, name: `画面 ${id}` }));
  const shape = (patch: Partial<PageListShape> = {}): PageListShape => ({
    type: "pageList",
    screenIds: ["a", "b", "c"],
    columns: 2,
    gap: 10,
    fontSize: 16,
    fill: "#1e293b",
    textColor: "#e2e8f0",
    ...patch,
  });
  const boxes = (value: PageListShape, width: number, height: number) =>
    pageListCells(value, width, height, screens).map(
      ({ x, y, width, height }) => [x, y, width, height],
    );

  it("fills the frame from the top left, row by row", () => {
    expect(boxes(shape(), 210, 90)).toEqual([
      [0, 0, 100, 40],
      [110, 0, 100, 40],
      [0, 50, 100, 40],
    ]);
    expect(
      pageListCells(shape(), 210, 90, screens).map(
        ({ button }) => button.label,
      ),
    ).toEqual(["画面 a", "画面 b", "画面 c"]);
  });
  it("keeps every button visible when the gap is larger than the frame", () => {
    for (const [x, y, width, height] of boxes(shape({ gap: 1000 }), 40, 20)) {
      expect(width).toBeGreaterThan(0);
      expect(height).toBeGreaterThan(0);
      expect(x + width).toBeLessThanOrEqual(40);
      expect(y + height).toBeLessThanOrEqual(20);
    }
  });
  it("draws nothing without screens", () => {
    expect(boxes(shape({ screenIds: [] }), 100, 100)).toEqual([]);
  });
});

const plainScreen = (name: string): EditCommand => ({
  type: "create-screen",
  name,
  width: 960,
  height: 540,
  background: "#0b1220",
});

describe("page list editing", () => {
  const base = parseProject(JSON.stringify(template));
  const [menu, pages] = base.screens;
  const rows = pages.template!.instances;
  const run = (project: Project, ...commands: EditCommand[]) =>
    commands.reduce(
      (current, command) => applyCommand(current, command, "edit"),
      project,
    );
  const added = run(base, { type: "add", screenId: menu.id, kind: "pageList" });
  const id = added.screens[0].objects.at(-1)!.id;
  const listed = (project: Project, screen = 0) => {
    const { shape } = project.screens[screen].objects.at(-1)!;
    if (shape.type !== "pageList") throw new Error();
    return shape.screenIds;
  };
  const list = (pageListScreens: string[], project = added) =>
    run(project, {
      type: "update",
      screenId: menu.id,
      objectId: id,
      patch: { pageListScreens },
    });

  const form = (
    data: FormData,
    selected: Project["screens"][0]["objects"][0],
  ) =>
    objectFormCommand(data, {
      screenId: menu.id,
      definition: false,
      selected,
    });

  it("starts empty and lists plain screens, templates and single pages", () => {
    expect(listed(added)).toEqual([]);
    const ids = [rows[2].id, pages.id, menu.id];
    expect(listed(list(ids))).toEqual(ids);
    expect(() => list(["missing"])).toThrow("見つかりません");
    expect(() => list([menu.id, menu.id])).toThrow("1つだけ");
  });
  it("refuses header and footer screens", () => {
    const framed = run(added, plainScreen("ヘッダー"));
    const header = framed.screens.at(-1)!.id;
    const project = {
      ...framed,
      operatorFrame: { startScreenId: menu.id, headerScreenId: header },
    } as Project;
    expect(() => list([header], project)).toThrow("ヘッダー・フッター");
  });
  it("keeps the listed screens when the look is applied from the form", () => {
    const project = list([pages.id]);
    const object = project.screens[0].objects.at(-1)!;
    const data = new FormData();
    for (const [key, value] of Object.entries(objectFormValues(object, false)))
      data.set(key, value);
    // 画面の一覧の設定には、共通の「色の不透明度」の欄が無い。
    data.delete("colorAlpha");
    data.set("pageListColumns", "2");
    data.set("pageListCurrentMode", "none");
    const command = form(data, object);
    const { shape } = run(project, command).screens[0].objects.at(-1)!;
    expect(shape).toMatchObject({ columns: 2, screenIds: [pages.id] });
    expect(shape).not.toHaveProperty("currentFill");
    data.set("pageListColumns", "1.5");
    expect(() => run(project, form(data, object))).toThrow("列の数");
  });
  it("protects a listed screen and page, but not the owner's own list", () => {
    const project = list([pages.id, menu.id]);
    const remove = (id: string) =>
      ({ type: "remove-screen", screenId: id }) as EditCommand;
    expect(() => run(project, remove(pages.id))).toThrow();
    const free = run(base, plainScreen("予備"));
    const spare = free.screens.at(-1)!.id;
    const onSpare = run(free, {
      type: "add",
      screenId: spare,
      kind: "pageList",
    });
    const set = (ids: string[], screenId: string, value: Project) =>
      run(value, {
        type: "update",
        screenId,
        objectId: value.screens
          .find((screen) => screen.id === screenId)!
          .objects.at(-1)!.id,
        patch: { pageListScreens: ids },
      });
    expect(
      run(set([spare], spare, onSpare), remove(spare)).screens,
    ).toHaveLength(2);
    const other = set(
      [spare],
      menu.id,
      run(free, { type: "add", screenId: menu.id, kind: "pageList" }),
    );
    expect(() => run(other, remove(spare))).toThrow("画面の一覧に並んでいます");
  });
  it("copies the list and drops screens the destination does not have", () => {
    const project = list([pages.id, rows[0].id, menu.id]);
    const text = copyObjects(project, menu.id, [id], "origin");
    expect(parseClipboard(text).pageLists).toEqual({
      [id]: [pages.id, rows[0].id, menu.id],
    });
    const paste = (target: Project, screenId: string) =>
      run(target, {
        type: "paste",
        screenId,
        text,
        origin: "origin",
        center: { x: 300, y: 300 },
      });
    expect(listed(paste(project, pages.id), 1)).toEqual([
      pages.id,
      rows[0].id,
      menu.id,
    ]);
    const elsewhere = parseProject(JSON.stringify(sample));
    expect(listed(paste(elsewhere, elsewhere.screens[0].id))).toEqual([]);
    const broken = JSON.parse(text);
    broken.pageLists = { other: ["x"] };
    expect(() => parseClipboard(JSON.stringify(broken))).toThrow("形式が不正");
  });
  it("keeps links between embedded screens imported by the same paste", () => {
    // メニューに 2 つの画面を埋め込み、先に取り込む「外」の一覧が、後の「内」も指す。
    let project = run(base, plainScreen("外"), plainScreen("内"));
    const [outer, inner] = project.screens.slice(-2).map((screen) => screen.id);
    project = run(project, { type: "add", screenId: outer, kind: "pageList" });
    const embed = (sourceScreenId: string): EditCommand => ({
      type: "add-screen-view",
      screenId: menu.id,
      sourceScreenId,
      frame: { x: 0, y: 0, width: 320, height: 180 },
    });
    project = run(
      project,
      {
        type: "update",
        screenId: outer,
        objectId: project.screens.at(-2)!.objects.at(-1)!.id,
        patch: { pageListScreens: [outer, inner, menu.id] },
      },
      embed(outer),
      embed(inner),
    );
    const views = project.screens[0].objects.slice(-2).map(({ id }) => id);
    const text = copyObjects(project, menu.id, views, "origin");
    const elsewhere = parseProject(JSON.stringify(sample));
    const next = run(elsewhere, {
      type: "paste",
      screenId: elsewhere.screens[0].id,
      text,
      origin: "other",
      center: { x: 300, y: 300 },
    });
    const pasted = (name: string) =>
      next.screens.findIndex((screen) => screen.name === name);
    expect(listed(next, pasted("外"))).toEqual([
      next.screens[pasted("外")].id,
      next.screens[pasted("内")].id,
    ]);
  });
  it("a listed plain screen can become a template", () => {
    const free = run(base, plainScreen("予備"));
    const spare = free.screens.at(-1)!.id;
    const withList = run(free, {
      type: "add",
      screenId: menu.id,
      kind: "pageList",
    });
    const next = run(
      withList,
      {
        type: "update",
        screenId: menu.id,
        objectId: withList.screens[0].objects.at(-1)!.id,
        patch: { pageListScreens: [spare] },
      },
      { type: "make-screen-template", screenId: spare },
    );
    expect(listed(next)).toEqual([spare]);
  });
});
