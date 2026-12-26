import { describe, expect, it } from "vitest";
import type { AlarmConditionState, AlarmSnapshot } from "./alarm-mirror";
import { alarmHistoryQuery } from "./alarm-list";
import { matchesHistory } from "./alarm-list/alarm-history-tail";
import type { AlarmSettings } from "./alarms";
import {
  ALARM_ROW_KINDS,
  alarmLabelConditions,
  alarmLabelText,
  alarmLabelView,
  inAlarmTable,
  matchesLabelConditions,
  type AlarmLabels,
} from "./alarm-tables";

// アラーム一覧の表と絞り込み。仕様: docs/design/runtime/alarm-labels.md §6.1・§6.2
const PROJECT = "p";
const alarms = {
  definitions: [
    { id: "a", labels: { class: "major", area: "C棟" } },
  ] as unknown as AlarmSettings["definitions"],
  classes: [
    { key: "major", name: "重故障", severity: "high", ackMode: "manual" },
    { key: "process", name: "工程", severity: "low", ackMode: "none" },
    {
      key: "old",
      name: "旧種別",
      severity: "low",
      ackMode: "none",
      retired: true,
    },
  ],
  labelKeys: [
    { key: "area", name: "エリア" },
    { key: "cause", name: "要因", retired: true },
  ],
  tables: [
    { id: "t1", name: "故障", classes: ["major"], view: "current" },
    { id: "t2", name: "記録", classes: ["process"], view: "events" },
    { id: "t3", name: "空", classes: [], view: "events" },
  ],
} satisfies AlarmSettings;

function snapshot(
  labels: AlarmLabels[],
  { project = PROJECT, placed = true } = {},
): AlarmSnapshot {
  return {
    applied: { projectId: project },
    server: placed ? { history: { id: "h", seq: 1 } } : {},
    engine: {
      conditions: Object.fromEntries(
        labels.map((value, i) => [
          `c${i}`,
          { labels: value } as AlarmConditionState,
        ]),
      ),
    },
  } as unknown as AlarmSnapshot;
}
const view = (...labels: AlarmLabels[]) =>
  alarmLabelView(snapshot(labels), PROJECT, alarms);

describe("表と列", () => {
  it("載せていない種別（使わないもの・知らないものも）は、最初の表に入れる", () => {
    const { tables } = view({ class: "strange" });
    expect(tables.map(({ classes, rest }) => [classes, rest])).toEqual([
      [["major", "old", "strange"], true],
      [["process"], false],
      [[], false],
    ]);
    const at = (labels: AlarmLabels) =>
      tables.filter((t) => inAlarmTable(labels, t, tables)).map((t) => t.id);
    expect(at({ class: "major" })).toEqual(["t1"]);
    expect(at({ class: "process" })).toEqual(["t2"]);
    for (const labels of <AlarmLabels[]>[
      { class: "old" },
      { class: "later" },
      { area: "A棟" },
      {},
      null,
      undefined,
    ])
      expect(at(labels)).toEqual(["t1"]);
  });

  it("区分の候補に、適用中の値と Project の値を出し、使わない項目は印を付ける", () => {
    const { fields } = view({ area: "A棟", line: "1" });
    expect(
      fields.map(({ key, name, retired, values }) => [
        key,
        name,
        retired,
        values.map(({ value }) => value),
      ]),
    ).toEqual([
      ["class", null, false, ["major", "process", "old"]],
      ["area", "エリア", false, ["A棟", "C棟"]],
      ["cause", "要因", true, []],
      ["line", "line", false, ["1"]],
    ]);
    expect(fields[0].values[2].retired).toBe(true);
    // 適用中の定義がまだ使っていれば、使っている項目として出す。
    const used = view({ class: "old", cause: "x" }).fields;
    expect(used[0].values[2].retired).toBe(false);
    expect(used.find((f) => f.key === "cause")?.retired).toBe(false);
  });

  it("別の Project の適用中は、表も名前も当てない", () => {
    const other = alarmLabelView(
      snapshot([{ class: "major" }], { project: "q" }),
      PROJECT,
      alarms,
    );
    expect(other.tables).toEqual([]);
    expect(alarmLabelText(other.fields[0], { class: "major" })).toEqual({
      text: "major",
      lang: "",
    });
    const own = view({ class: "major" }).fields[0];
    expect(alarmLabelText(own, { class: "major" })).toEqual({
      text: "重故障",
      lang: "ja",
    });
    expect(alarmLabelText(own, { class: "major" }, true)).toEqual({
      text: "major",
      lang: "",
    });
  });

  it("名前は訳で出し、訳の無い名前と区分の値は原文のまま出す", () => {
    const translated = structuredClone(alarms) as AlarmSettings;
    translated.classes![0].nameTranslations = { en: "Major" };
    translated.labelKeys![0].nameTranslations = { en: "Area" };
    translated.tables![0].nameTranslations = { en: "Faults" };
    const at = (locale: "ja" | "en" | null) =>
      alarmLabelView(
        snapshot([{ class: "major", area: "A棟" }]),
        PROJECT,
        translated,
        locale,
        "ja",
      );
    const { tables, fields } = at("en");
    expect(tables.map(({ name, lang }) => [name, lang])).toEqual([
      ["Faults", "en"],
      ["記録", "ja"],
      ["空", "ja"],
    ]);
    expect([fields[1].name, fields[1].lang]).toEqual(["Area", "en"]);
    expect(alarmLabelText(fields[0], { class: "major" })).toEqual({
      text: "Major",
      lang: "en",
    });
    expect(alarmLabelText(fields[0], { class: "process" }).text).toBe("工程");
    expect(alarmLabelText(fields[1], { area: "A棟" })).toEqual({
      text: "A棟",
      lang: "ja",
    });
    // 今の定義に無い過去の値も、見出しの訳の言語にしない。
    expect(alarmLabelText(fields[1], { area: "旧工場" })).toEqual({
      text: "旧工場",
      lang: "ja",
    });
    expect(alarmLabelText(fields[0], { class: "gone" }).lang).toBe("ja");
    expect(alarmLabelText(fields[1], { area: "x" }, true).lang).toBe("");
    for (const locale of ["ja", null] as const)
      expect(at(locale).tables[0].name).toBe("故障");
  });

  it("対応版の写しでなければ、何も出さない", () => {
    const none = { tables: [], fields: [] };
    expect(alarmLabelView(null, PROJECT, alarms)).toEqual(none);
    expect(
      alarmLabelView(
        snapshot([{ class: "major" }], { placed: false }),
        PROJECT,
        alarms,
      ),
    ).toEqual(none);
    // 種別を使わない Project は今のまま。
    expect(alarmLabelView(snapshot([null]), PROJECT, undefined)).toEqual(none);
  });
});

describe("履歴の条件", () => {
  const [first, second] = view().tables;
  const all = { from: "", to: "", kind: "" };

  it("最初の表は種別の無い行も引き、警報の出来事だけにする", () => {
    const built = alarmHistoryQuery(all, null, undefined, first);
    expect(built).toMatchObject({
      query: {
        labels: { class: ["major", "old"] },
        labelMissing: ["class"],
        kind: ALARM_ROW_KINDS.join(","),
      },
    });
    const plain = alarmHistoryQuery(all);
    expect("query" in plain && plain.query.kind).toBeNull();
    expect("query" in plain && plain.query).not.toHaveProperty("labels");
  });

  it("表では種別の絞り込みを使わず、区分は重ねる", () => {
    expect(
      alarmLabelConditions(second, { class: "major", area: "A棟" }),
    ).toEqual({ labels: { class: ["process"], area: ["A棟"] } });
    expect(alarmLabelConditions(null, { class: null })).toEqual({
      labelMissing: ["class"],
    });
  });

  it("条件が 64 個を超えたら、送る前に断る", () => {
    const wide = (count: number) => ({
      ...first,
      classes: Array.from({ length: count }, (_, i) => `k${i}`),
    });
    expect(alarmLabelConditions(wide(63), {})).not.toBeNull();
    expect(alarmHistoryQuery(all, null, undefined, wide(64))).toEqual({
      issue: "tooManyLabels",
    });
  });

  it("届いた出来事を、同じキーは OR、別のキーは AND で選ぶ", () => {
    const conditions = {
      labels: { class: ["major"], area: ["A棟"] },
      labelMissing: ["class"],
    };
    const match = (labels: AlarmLabels) =>
      matchesLabelConditions(labels, conditions);
    expect(match({ class: "major", area: "A棟" })).toBe(true);
    expect(match({ area: "A棟" })).toBe(true);
    expect(match({ class: "process", area: "A棟" })).toBe(false);
    expect(match({ class: "major" })).toBe(false);
    expect(match(null)).toBe(false);
    expect(matchesLabelConditions(undefined, {})).toBe(true);

    const built = alarmHistoryQuery(all, null, undefined, first);
    if (!("query" in built)) throw new Error("no query");
    const event = (kind: string) => ({
      seq: 1,
      sessionId: "",
      event: { atMs: 1, conditionId: null, kind, detail: {} },
      display: null,
    });
    expect(matchesHistory(event("occurred"), built.query)).toBe(true);
    expect(matchesHistory(event("definitionsApplied"), built.query)).toBe(
      false,
    );
  });
});
