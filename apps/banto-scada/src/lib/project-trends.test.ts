import { it, expect } from "vitest";
import sample from "../../../../examples/minimal.project.json";
import trendSample from "../../../../examples/trend.project.json";
import {
  cases,
  trendPlacementCase,
} from "./__fixtures__/trend-placement-cases";
import { parseProject, serializeProject } from "./project";
import { applyCommand, newId } from "./editor";
import { copyObjects, parseClipboard } from "./clipboard";
import { emptyHistory, recordEdit, travelHistory } from "./history";
const fresh = () => parseProject(JSON.stringify(sample));
const placed = () => parseProject(JSON.stringify(trendSample));
const def = () => ({
  ...structuredClone(trendSample.trends[0]),
  mode: "raw" as const,
});
const frame = { x: 50, y: 50, width: 320, height: 120 };
it.each(cases)("native/TS Project Trend contract: $name", (fixture) => {
  const input = trendPlacementCase(fixture),
    before = structuredClone(input);
  if (fixture.accepted) {
    const project = parseProject(JSON.stringify(input));
    expect(parseProject(serializeProject(project))).toEqual(project);
  } else expect(() => parseProject(JSON.stringify(input))).toThrow();
  expect(input).toEqual(before);
});
it("creates the definition and first placement in one Undo transaction", () => {
  const project = fresh(),
    screenId = project.screens[0].id;
  const result = recordEdit(
    project,
    emptyHistory(),
    {
      type: "save-trend",
      create: true,
      definition: def(),
      placement: { screenId, frame },
    },
    "edit",
  );
  expect(result.history.past).toHaveLength(1);
  expect(result.project.trends).toEqual([def()]);
  expect(result.project.screens[0].objects.at(-1)?.shape).toEqual({
    type: "trend",
    trendId: def().id,
  });
  const undone = travelHistory(result.project, result.history, "undo", "edit");
  expect(undone.project.trends).toBeUndefined();
  expect(undone.project.screens[0].objects).toEqual(project.screens[0].objects);
  const redone = travelHistory(undone.project, undone.history, "redo", "edit");
  expect(redone.project.trends).toEqual(result.project.trends);
  expect(redone.project.manifest.projectRevision).toBeGreaterThan(
    result.project.manifest.projectRevision,
  );
});
it("validates definition and placement before committing either", () => {
  const p = fresh(),
    before = serializeProject(p);
  for (const command of [
    {
      type: "save-trend" as const,
      create: true,
      definition: { ...def(), name: " " },
      placement: { screenId: p.screens[0].id, frame },
    },
    {
      type: "save-trend" as const,
      create: true,
      definition: def(),
      placement: { screenId: "missing", frame },
    },
    {
      type: "save-trend" as const,
      create: true,
      definition: def(),
      placement: { screenId: p.screens[0].id, frame: { ...frame, width: -1 } },
    },
  ])
    expect(() => applyCommand(p, command, "edit")).toThrow();
  expect(serializeProject(p)).toBe(before);
});
it("updates shared definitions, rejects stale create/update and protects referenced deletion", () => {
  const p = placed(),
    value = { ...def(), name: "共有変更" };
  const next = applyCommand(
    p,
    { type: "save-trend", create: false, definition: value },
    "edit",
  );
  expect(next.trends?.[0].name).toBe("共有変更");
  expect(p.trends?.[0].name).toBe(def().name);
  expect(
    applyCommand(
      next,
      { type: "save-trend", create: false, definition: value },
      "edit",
    ),
  ).toBe(next);
  expect(() =>
    applyCommand(
      p,
      { type: "save-trend", create: true, definition: def() },
      "edit",
    ),
  ).toThrow();
  expect(() =>
    applyCommand(
      p,
      {
        type: "save-trend",
        create: false,
        definition: { ...def(), id: "missing" },
      },
      "edit",
    ),
  ).toThrow();
  expect(() =>
    applyCommand(p, { type: "remove-trend", trendId: def().id }, "edit"),
  ).toThrow(/参照/);
  const removed = applyCommand(
    p,
    {
      type: "remove",
      screenId: p.screens[0].id,
      objectId: p.screens[0].objects.at(-1)!.id,
    },
    "edit",
  );
  expect(removed.trends).toHaveLength(1);
  expect(
    applyCommand(removed, { type: "remove-trend", trendId: def().id }, "edit")
      .trends,
  ).toEqual([]);
});
it("keeps definition references for placement/screen duplication but gives an independent definition new IDs", () => {
  const p = placed(),
    screenId = p.screens[0].id,
    objectId = p.screens[0].objects.at(-1)!.id;
  const duplicate = applyCommand(
    p,
    { type: "duplicate", screenId, objectId },
    "edit",
  );
  expect(duplicate.screens[0].objects.at(-1)?.shape).toEqual({
    type: "trend",
    trendId: def().id,
  });
  expect(duplicate.trends).toHaveLength(1);
  const screen = applyCommand(
    p,
    { type: "duplicate-screen", screenId },
    "edit",
  );
  expect(screen.screens.at(-1)?.objects.at(-1)?.shape).toEqual({
    type: "trend",
    trendId: def().id,
  });
  const unique = applyCommand(
    p,
    { type: "make-trend-unique", screenId, objectId },
    "edit",
  );
  expect(unique.trends).toHaveLength(2);
  expect(unique.trends?.[1].id).not.toBe(def().id);
  expect(unique.trends?.[1].pens[0].id).not.toBe(def().pens[0].id);
  expect(unique.trends?.[1].historianNamespace).toBe(def().historianNamespace);
  expect(unique.trends?.[1].pens[0].seriesId).toBe(def().pens[0].seriesId);
});
it("guards locks, preview, missing references, Symbol targets and generic color atomically", () => {
  const p = placed(),
    screenId = p.screens[0].id,
    objectId = p.screens[0].objects.at(-1)!.id;
  expect(() =>
    applyCommand(
      p,
      { type: "make-trend-unique", screenId, objectId },
      "preview",
    ),
  ).toThrow();
  expect(() =>
    applyCommand(
      p,
      { type: "update", screenId, objectId, patch: { trendId: "missing" } },
      "edit",
    ),
  ).toThrow();
  expect(() =>
    applyCommand(
      p,
      {
        type: "set-color",
        screenId,
        objectIds: [p.screens[0].objects[0].id, objectId],
        fill: "#ffffff",
      },
      "edit",
    ),
  ).toThrow();
  const locked = applyCommand(
    p,
    { type: "set-lock", screenId, objectId, locked: true },
    "edit",
  );
  expect(() =>
    applyCommand(
      locked,
      { type: "make-trend-unique", screenId, objectId },
      "edit",
    ),
  ).toThrow(/ロック/);
  const symbol = applyCommand(
    p,
    { type: "create-symbol", name: "test", width: 300, height: 150 },
    "edit",
  );
  expect(() =>
    applyCommand(
      symbol,
      {
        type: "save-trend",
        create: false,
        definition: def(),
        placement: { screenId: symbol.symbols[0].id, frame },
      },
      "edit",
    ),
  ).toThrow();
});
const paste = (text: string, screenId: string, origin = "local") => ({
  type: "paste" as const,
  screenId,
  text,
  origin,
  center: { x: 300, y: 200 },
});
const trendOf = (p: ReturnType<typeof placed>) =>
  p.screens[0].objects.at(-1)!.id;
it("copies a trend with only the definition it shows, and pastes a placement of the current one", () => {
  const p = applyCommand(
    placed(),
    {
      type: "save-trend",
      create: true,
      definition: { ...def(), id: newId(), name: "使わない定義" },
    },
    "edit",
  );
  const screenId = p.screens[0].id;
  const text = copyObjects(p, screenId, [trendOf(p)], "local");
  expect(parseClipboard(text).project.trends).toEqual([def()]);
  // コピーの後に直した定義を、貼り付けで前に戻さない。定義も増やさない。
  const edited = applyCommand(
    p,
    {
      type: "save-trend",
      create: false,
      definition: { ...def(), name: "直した定義" },
    },
    "edit",
  );
  const result = recordEdit(
    edited,
    emptyHistory(),
    paste(text, screenId),
    "edit",
  );
  expect(result.project.trends).toEqual(edited.trends);
  const copy = result.project.screens[0].objects.at(-1)!;
  expect(copy.id).not.toBe(trendOf(p));
  expect(copy.shape).toEqual({ type: "trend", trendId: def().id });
  expect(result.history.past).toHaveLength(1);
});
it("does not paste where the definition is missing, naming it, and changes nothing", () => {
  const p = placed();
  const screenId = p.screens[0].id;
  const text = copyObjects(p, screenId, [trendOf(p)], "local");
  const other = fresh();
  const before = serializeProject(other);
  expect(() =>
    applyCommand(other, paste(text, other.screens[0].id, "other"), "edit"),
  ).toThrow(def().name);
  expect(serializeProject(other)).toBe(before);
  // 切り取った後に定義を消した同じ Project。
  const removed = applyCommand(
    applyCommand(p, { type: "remove", screenId, objectId: trendOf(p) }, "edit"),
    { type: "remove-trend", trendId: def().id },
    "edit",
  );
  expect(() => applyCommand(removed, paste(text, screenId), "edit")).toThrow(
    "トレンドの定義",
  );
});
it("refuses a clipboard whose definitions are not exactly those it shows, and a Symbol target", () => {
  const p = placed();
  const screenId = p.screens[0].id;
  const text = copyObjects(p, screenId, [trendOf(p)], "local");
  const extra = JSON.parse(text);
  extra.project.trends.push({ ...def(), id: newId(), name: "余分" });
  expect(() => parseClipboard(JSON.stringify(extra))).toThrow(/トレンド/);
  const missing = JSON.parse(text);
  delete missing.project.trends;
  expect(() => parseClipboard(JSON.stringify(missing))).toThrow();
  const symbol = applyCommand(
    p,
    { type: "create-symbol", name: "test", width: 300, height: 150 },
    "edit",
  );
  const definitionId = symbol.symbols.at(-1)!.id;
  expect(() =>
    applyCommand(
      symbol,
      { ...paste(text, definitionId), definitionId },
      "edit",
    ),
  ).toThrow(/トレンド/);
});
it("copies an embedded screen with a trend, and checks the definition when that screen is imported", () => {
  const p = placed(),
    source = p.screens[0].id;
  const next = applyCommand(
    p,
    { type: "create-screen", name: "view", width: 960, height: 540 },
    "edit",
  );
  const screenId = next.screens[1].id;
  const embedded = applyCommand(
    next,
    { type: "add-screen-view", screenId, sourceScreenId: source, frame },
    "edit",
  );
  const text = copyObjects(
    embedded,
    screenId,
    [embedded.screens[1].objects[0].id],
    "local",
  );
  expect(parseClipboard(text).project.trends).toEqual([def()]);
  // 同じ作業の中では埋め込む画面を増やさない。
  const same = applyCommand(embedded, paste(text, screenId), "edit");
  expect(same.screens).toHaveLength(2);
  const other = fresh();
  expect(() =>
    applyCommand(other, paste(text, other.screens[0].id, "other"), "edit"),
  ).toThrow(def().name);
  // 定義を引き継いだ別の Project へは、画面ごと取り込む。
  const heir = applyCommand(
    other,
    { type: "save-trend", create: true, definition: def() },
    "edit",
  );
  const imported = applyCommand(
    heir,
    paste(text, heir.screens[0].id, "other"),
    "edit",
  );
  expect(imported.screens).toHaveLength(heir.screens.length + 1);
  expect(imported.trends).toEqual([def()]);
});
it("adds a trend from the palette on the first definition, and only on a screen with one", () => {
  const p = placed(),
    screenId = p.screens[0].id;
  const added = applyCommand(
    p,
    { type: "add", screenId, kind: "trend", center: { x: 400, y: 300 } },
    "edit",
  );
  expect(added.screens[0].objects.at(-1)).toMatchObject({
    x: 240,
    y: 240,
    width: 320,
    height: 120,
    shape: { type: "trend", trendId: def().id },
  });
  const none = fresh();
  expect(() =>
    applyCommand(
      none,
      { type: "add", screenId: none.screens[0].id, kind: "trend" },
      "edit",
    ),
  ).toThrow("定義を作成");
  const symbol = applyCommand(
    p,
    { type: "create-symbol", name: "test", width: 300, height: 150 },
    "edit",
  );
  const definitionId = symbol.symbols.at(-1)!.id;
  expect(() =>
    applyCommand(
      symbol,
      {
        type: "add",
        screenId: definitionId,
        definitionId,
        kind: "trend",
      } as never,
      "edit",
    ),
  ).toThrow("Symbol定義");
});
it("switches an existing placement reference without changing its geometry", () => {
  const p = placed(),
    second = { ...def(), id: newId(), name: "別の定義" };
  const both = applyCommand(
    p,
    { type: "save-trend", create: true, definition: second },
    "edit",
  );
  const object = both.screens[0].objects.at(-1)!;
  const switched = applyCommand(
    both,
    {
      type: "update",
      screenId: both.screens[0].id,
      objectId: object.id,
      patch: { trendId: second.id },
    },
    "edit",
  );
  expect(switched.screens[0].objects.at(-1)).toEqual({
    ...object,
    shape: { type: "trend", trendId: second.id },
  });
});
