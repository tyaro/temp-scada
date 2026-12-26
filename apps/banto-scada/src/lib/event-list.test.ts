import { describe, expect, it } from "vitest";
import sample from "../../../../examples/process.project.json";
import cases from "../../../../examples/event-list-cases.json";
import { alarmAckScope } from "./alarm-list/alarm-ack-host";
import { copyObjects, parseClipboard } from "./clipboard";
import { objectFormCommand } from "./designer/forms/object-form";
import { objectFormValues } from "./designer/numeric-properties";
import { applyCommand } from "./editor";
import type { ObjectPatch } from "./editor/commands";
import {
  EVENT_LIST_SOURCES,
  newEventListShape,
  outsideUnacked,
} from "./event-list";
import { canFlip } from "./flip";
import { displayProject } from "./project-display";
import { parseProject, serializeProject, type Project } from "./project";
import { shapeSlotNames, shapeTagBindings } from "./shape-bindings";

// 画面に置く警報の一覧。仕様: docs/design/graphics/event-list-part.md
it.each(cases)("event list contract: $name", (item) => {
  const { target, valid, object, count, error, localization } =
    item as typeof item & {
      count?: number;
      error?: string;
      localization?: unknown;
    };
  const value = structuredClone(sample) as any;
  if ("alarms" in item) delete value.alarms;
  if ("tables" in item) value.alarms.tables = item.tables;
  if (localization) {
    value.localization = localization;
    value.manifest.schemaVersion = value.manifest.minRuntimeVersion = "0.38.0";
  }
  const objects = target
    .split("/")
    .slice(1)
    .reduce((node: any, key: string) => node[key], value);
  for (let index = 0; index < (count ?? 1); index += 1)
    objects.push(
      index
        ? {
            ...object,
            id: `0199f6aa-0000-7000-8000-00000000d${String(index).padStart(3, "0")}`,
            order: 980 + index,
          }
        : object,
    );
  const parse = () => parseProject(JSON.stringify(value));
  if (valid) expect(parse()).toEqual(value);
  else if (error) expect(parse).toThrow(error);
  else expect(parse).toThrow();
});

describe("event list editing", () => {
  const screenId = sample.screens[0].id;
  const added = (base: Project = parseProject(JSON.stringify(sample))) =>
    applyCommand(base, { type: "add", screenId, kind: "eventList" }, "edit");
  const last = (project: Project) => project.screens[0].objects.at(-1)!;
  const update = (project: Project, patch: ObjectPatch) =>
    applyCommand(
      project,
      { type: "update", screenId, objectId: last(project).id, patch },
      "edit",
    );

  it("adds a list without a fill that cannot flip and reads no tag", () => {
    const next = added();
    const object = last(next);
    expect(object).toMatchObject({ width: 640, height: 240 });
    expect("fill" in object).toBe(false);
    expect(object.shape).toEqual(newEventListShape());
    expect(parseProject(serializeProject(next))).toEqual(next);
    expect(canFlip(object)).toBe(false);
    expect(shapeTagBindings(object.shape)).toEqual([]);
    expect(shapeSlotNames(object.shape)).toEqual([]);
  });

  it("refuses a ninth list on the screen and a Symbol definition", () => {
    let next = added();
    for (let index = 1; index < 8; index += 1) next = added(next);
    expect(() => added(next)).toThrow("警報の一覧は1つの画面に8個まで置けます");
    expect(() =>
      applyCommand(
        next,
        {
          type: "add",
          screenId,
          definitionId: next.symbols[0].id,
          kind: "eventList",
        },
        "edit",
      ),
    ).toThrow("Symbol定義には警報の一覧を置けません");
  });

  it("changes the columns, keeping the state and the name", () => {
    const next = update(added(), {
      eventListColumns: ["name", "state", "limit"],
    });
    expect(last(next).shape).toMatchObject({
      columns: ["name", "state", "limit"],
      style: { fontSize: 14 },
    });
    expect(() => update(next, { eventListColumns: ["name"] })).toThrow();
  });

  it("turns the ACK off and on without touching the rest", () => {
    const next = added();
    expect(last(next).shape).toMatchObject({ ack: true });
    const off = update(next, { eventListAck: false });
    expect(last(off).shape).not.toHaveProperty("ack");
    expect(
      last(update(off, { eventListColumns: ["name", "state"] })).shape,
    ).not.toHaveProperty("ack");
    expect(last(update(off, { eventListAck: true })).shape).toEqual(
      last(next).shape,
    );
  });

  it("chooses a table, which cannot be removed or missing where it is pasted", () => {
    const TABLE = "0199f6aa-0000-7000-8000-0000000000a1";
    const row = { id: TABLE, name: "故障", classes: [], view: "current" };
    const base = parseProject(JSON.stringify(sample));
    const tabled = applyCommand(
      base,
      { type: "edit-alarm-labels", edit: { op: "add-table", row } } as never,
      "edit",
    );
    const next = update(added(tabled), { eventListTable: TABLE });
    expect(last(next).shape).toMatchObject({ table: TABLE, ack: true });
    expect(() => update(added(), { eventListTable: TABLE })).toThrow(
      "警報の一覧に出す警報の表が見つかりません",
    );
    const remove = (project: Project) =>
      applyCommand(
        project,
        {
          type: "edit-alarm-labels",
          edit: { op: "remove-table", id: TABLE },
        } as never,
        "edit",
      );
    expect(() => remove(next)).toThrow("この表は警報の一覧で使用中です");
    const all = update(next, { eventListTable: null });
    expect(last(all).shape).not.toHaveProperty("table");
    expect(remove(all).alarms?.tables).toBeUndefined();
    // 警報の履歴へ替えても表は残り、操作の履歴では外れる。
    const history = update(next, { eventListSource: "alarmHistory" });
    expect(last(history).shape).toMatchObject({
      source: "alarmHistory",
      table: TABLE,
    });
    expect(() => remove(history)).toThrow("この表は警報の一覧で使用中です");
    expect(
      last(update(history, { eventListTable: null })).shape,
    ).not.toHaveProperty("table");
    const operations = update(history, { eventListSource: "operationHistory" });
    expect(last(operations).shape).not.toHaveProperty("table");
    expect(() => update(operations, { eventListTable: TABLE })).toThrow(
      "出す表は警報の一覧にだけ設定できます",
    );

    const text = copyObjects(next, screenId, [last(next).id], "origin");
    expect(parseClipboard(text).project.alarms).toEqual({
      definitions: [],
      tables: [row],
    });
    const paste = (project: Project) =>
      applyCommand(
        project,
        {
          type: "paste",
          screenId,
          text,
          origin: "origin",
          center: { x: 100, y: 100 },
        } as never,
        "edit",
      );
    expect(last(paste(next)).shape).toEqual(last(next).shape);
    expect(() => paste(base)).toThrow("警報の一覧に出す表「故障」がありません");
  });

  it("switches to the history and back with the defaults, keeping the title", () => {
    const titled = added();
    (last(titled).shape as any).title = { text: "炉" };
    const history = update(titled, { eventListSource: "alarmHistory" });
    expect(last(history).shape).toEqual({
      type: "eventList",
      source: "alarmHistory",
      title: { text: "炉" },
      columns: ["time", "kind", "name", "message", "note"],
      style: { fontSize: 14 },
    });
    expect(parseProject(serializeProject(history))).toEqual(history);
    expect(
      last(update(history, { eventListColumns: ["name", "kind", "time"] }))
        .shape,
    ).toMatchObject({ columns: ["name", "kind", "time"] });
    for (const patch of [
      { eventListColumns: ["name", "kind", "time", "state"] },
      { eventListColumns: ["name", "kind"] },
      { eventListAck: true },
    ] as ObjectPatch[])
      expect(() => update(history, patch)).toThrow();
    // 同じものを選び直しても、列を戻さない。
    const same = update(
      update(titled, { eventListColumns: ["name", "state"] }),
      {
        eventListSource: "alarmCurrent",
      },
    );
    expect(last(same).shape).toMatchObject({ columns: ["name", "state"] });
    expect(
      last(update(history, { eventListSource: "alarmCurrent" })).shape,
    ).toEqual(last(titled).shape);
  });

  it("switches to the operation history with its own columns", () => {
    const next = update(added(), { eventListSource: "operationHistory" });
    expect(last(next).shape).toMatchObject({
      source: "operationHistory",
      columns: [
        "time",
        "user",
        "equipment",
        "operation",
        "value",
        "outcome",
        "reason",
      ],
    });
    expect(last(next).shape).not.toHaveProperty("ack");
    expect(parseProject(serializeProject(next))).toEqual(next);
    expect(() =>
      update(next, { eventListColumns: ["time", "equipment", "operation"] }),
    ).toThrow();
  });

  it("offers every column of the source, and the required ones", () => {
    for (const { columns, required } of Object.values(EVENT_LIST_SOURCES))
      expect(columns.map(([column]) => column)).toEqual(
        expect.arrayContaining([...required]),
      );
  });

  it("applies the Inspector form to the title, its translation and the size", () => {
    const next = added();
    const run = (project: Project, values: Record<string, string>) => {
      const object = last(project);
      const data = new Map(Object.entries(objectFormValues(object, false)));
      expect(data.has("fill")).toBe(false);
      data.delete("colorAlpha");
      for (const [key, value] of Object.entries(values)) data.set(key, value);
      return applyCommand(
        project,
        objectFormCommand(
          { get: (key) => data.get(key) ?? null, has: (key) => data.has(key) },
          { screenId, definition: false, selected: object },
        ),
        "edit",
      );
    };
    const titled = run(next, {
      eventListTitle: " 炉の警報 ",
      eventListTranslatedTitle: "Furnace alarms",
      eventListFontSize: "18",
    });
    expect(last(titled).shape).toEqual({
      ...newEventListShape(),
      title: { text: "炉の警報", textTranslations: { en: "Furnace alarms" } },
      style: { fontSize: 18 },
    });
    const object = last(titled);
    expect(objectFormValues(object, false)).toMatchObject({
      eventListTitle: "炉の警報",
      eventListTranslatedTitle: "Furnace alarms",
      eventListFontSize: "18",
    });
    const shown = displayProject(titled, "en").screens[0].objects.at(-1)!;
    expect(shown.shape).toMatchObject({ title: { text: "Furnace alarms" } });
    // 見出しを消すと、既定の見出しへ戻る。
    expect(
      last(run(titled, { eventListTitle: "", eventListTranslatedTitle: "" }))
        .shape,
    ).not.toHaveProperty("title");
    expect(() => run(titled, { eventListTitle: "" })).toThrow(
      "見出しも入力してください",
    );
    expect(() => run(titled, { eventListFontSize: "0" })).toThrow("文字サイズ");
  });

  it("can be copied with its title, but not pasted into a Symbol", () => {
    const next = update(added(), {
      eventList: {
        title: "炉の警報",
        translatedTitle: "Furnace alarms",
        fontSize: 14,
      },
    });
    const object = last(next);
    const text = copyObjects(next, screenId, [object.id], "a");
    expect(parseClipboard(text).project.screens[0].objects[0].shape).toEqual(
      object.shape,
    );
    const paste = (project: Project, definitionId?: string) =>
      applyCommand(
        project,
        {
          type: "paste",
          screenId,
          definitionId,
          text,
          origin: "b",
          center: { x: 400, y: 200 },
        },
        "edit",
      );
    expect(last(paste(next)).shape).toEqual(object.shape);
    // 原文の言語が違う Project では、原文と訳が入れ替わる。
    const english = parseProject(JSON.stringify(sample));
    english.manifest.schemaVersion = english.manifest.minRuntimeVersion =
      "0.38.0";
    english.localization = { defaultLocale: "en", locales: ["en", "ja"] };
    expect(last(paste(english)).shape).toMatchObject({
      title: { text: "Furnace alarms", textTranslations: { ja: "炉の警報" } },
    });
    expect(() => paste(next, next.symbols[0].id)).toThrow("警報の一覧");
  });
});

describe("the scope of a selection", () => {
  const snapshot = {
    monitored: { projectId: "p" },
    applied: { projectId: "p", projectRevision: 1 },
    engine: { session: { id: "s", generation: 1 }, seq: 1, conditions: {} },
    server: { connectionId: "c", scadaAck: true },
  };
  const scope = (
    change: (value: any) => void = () => {},
    {
      allow = true,
      user = 1 as number | null,
      project = "p",
      viewer = "a",
    } = {},
  ) => {
    const value = structuredClone(snapshot);
    change(value);
    return alarmAckScope(
      {
        feed: () => undefined,
        snapshot: () => value as any,
        snapshotCurrent: () => true,
        allowScadaAck: () => allow,
        ackGeneration: () => user ?? undefined,
        viewer: () => viewer,
        onrefresh: () => {},
      },
      project,
    );
  };
  it("stays while only the alarms change", () => {
    expect(scope((v) => (v.engine.seq = 9))).toBe(scope());
  });
  it.each([
    ["Project", scope(undefined, { project: "q" })],
    ["monitored Project", scope((v) => (v.monitored.projectId = "q"))],
    ["applied revision", scope((v) => (v.applied.projectRevision = 2))],
    ["connection", scope((v) => (v.server.connectionId = "d"))],
    ["Engine", scope((v) => (v.engine.session.id = "t"))],
    ["generation", scope((v) => (v.engine.session.generation = 2))],
    ["user", scope(undefined, { user: 2 })],
    ["account without an ACK generation", scope(undefined, { viewer: "b" })],
    ["logout", scope(undefined, { user: null })],
    ["permission", scope(undefined, { allow: false })],
  ])("changes with the %s", (_, changed) => {
    expect(changed).not.toBe(scope());
  });
});

describe("unacknowledged alarms outside the frame", () => {
  const rows = [0, 1, 2, 3, 4].map((index) => ({
    top: 20 + index * 20,
    height: 20,
    unacked: index !== 2,
  }));
  it("counts the rows above and below that are less than half visible", () => {
    expect(outsideUnacked(rows, 20, 120)).toBe(0);
    // 上の 1 行と下の 2 行が隠れる。
    expect(outsideUnacked(rows, 41, 81)).toBe(3);
    // 半分以上見えている行は数えない。
    expect(outsideUnacked(rows, 20, 111)).toBe(0);
    expect(outsideUnacked(rows, 20, 109)).toBe(1);
  });
  it("does not count the acknowledged ones", () => {
    expect(outsideUnacked([rows[2]], 200, 300)).toBe(0);
  });
});
