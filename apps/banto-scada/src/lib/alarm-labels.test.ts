import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import {
  alarmLabelValues,
  classDefaultsPending,
  matchesAlarmLabels,
  type AlarmLabelEdit,
  type AlarmLabelFilter,
} from "./alarm-labels";
import type { AlarmDefinition } from "./alarms";
import {
  alarmDefinitionFormCommand,
  alarmDefinitionFormValues,
} from "./designer/forms/alarm-definition-form";
import {
  alarmLabelAddCommand,
  alarmLabelNameCommand,
} from "./designer/forms/alarm-label-form";
import { applyCommand, type EditCommand } from "./editor";
import { parseProject, type Project } from "./project";

const id = (n: number) => `0199f6a1-0000-7000-8000-0000000000a${n}`;
const TABLE = "0199f6a1-0000-7000-8000-0000000000b1";
const bit = (n: number, patch: Partial<AlarmDefinition>): AlarmDefinition => ({
  id: id(n),
  name: `警報 ${n}`,
  enabled: true,
  severity: "high",
  source: { kind: "bit", tag: `T${n}`, activeWhen: true },
  ...patch,
});
const base = (): Project => ({
  ...parseProject(JSON.stringify(sample)),
  alarms: {
    classes: [
      { key: "major", name: "重故障", severity: "high", ackMode: "manual" },
      { key: "process", name: "工程", severity: "low", ackMode: "none" },
    ],
    labelKeys: [{ key: "area", name: "エリア" }],
    tables: [
      {
        id: TABLE,
        name: "故障",
        classes: ["major", "process"],
        view: "current",
      },
    ],
    definitions: [
      bit(1, { labels: { class: "major", area: "A棟" } }),
      bit(2, { labels: { class: "process" }, ackOnSilence: true }),
      {
        id: id(3),
        name: "警報 3",
        enabled: true,
        source: {
          kind: "threshold",
          tag: "T3",
          limits: { h: { value: 1, severity: "high" } },
        },
        labels: { class: "process", area: "B棟" },
      },
      bit(4, {}),
    ],
  },
});
const apply = (project: Project, command: EditCommand) =>
  applyCommand(project, command, "edit");
const edit = (project: Project, edit: AlarmLabelEdit) =>
  apply(project, { type: "edit-alarm-labels", edit });
const form = (values: Record<string, string>) => ({
  get: (key: string) => values[key] ?? null,
});

describe("警報の種別・表・区分の編集", () => {
  it("使わない種別は、1 つの編集で警報と表からも外れる", () => {
    const project = base();
    const next = edit(project, { op: "retire", target: "class", key: "major" });
    expect(next.alarms!.classes![0].retired).toBe(true);
    expect(next.alarms!.definitions[0].labels).toEqual({ area: "A棟" });
    // 重要度と ACK は変えない。
    expect(next.alarms!.definitions[0].severity).toBe("high");
    expect(next.alarms!.tables![0].classes).toEqual(["process"]);
    // 元の Project はそのまま（1 回の Undo で戻る）。
    expect(project).toEqual(base());
    // 最後の種別を外しても、空の表は残る。
    const empty = edit(next, { op: "retire", target: "class", key: "process" });
    expect(empty.alarms!.tables![0].classes).toEqual([]);
    // 最後の値を外した警報は、空の labels でなく欄を持たない。
    expect(empty.alarms!.definitions[1]).not.toHaveProperty("labels");
    // 戻しても、外した値は戻らない。
    const back = edit(empty, { op: "restore", target: "class", key: "major" });
    expect(back.alarms!.classes![0]).not.toHaveProperty("retired");
    expect(back.alarms!.definitions[0].labels).toEqual({ area: "A棟" });
  });

  it("使わない区分は、その値だけを警報から外す", () => {
    const next = edit(base(), {
      op: "retire",
      target: "labelKey",
      key: "area",
    });
    expect(next.alarms!.definitions.map((row) => row.labels)).toEqual([
      { class: "major" },
      { class: "process" },
      { class: "process" },
      undefined,
    ]);
    expect(next.alarms!.tables).toEqual(base().alarms!.tables);
  });

  it("同じキーを別の項目に使わない", () => {
    const row = { key: "Area", name: "別の意味" };
    expect(() => edit(base(), { op: "add-label-key", row })).toThrow(
      "「エリア」で使っています",
    );
    const retired = edit(base(), {
      op: "retire",
      target: "labelKey",
      key: "area",
    });
    expect(() => edit(retired, { op: "add-label-key", row })).toThrow(
      "その項目を戻してください",
    );
    expect(() =>
      edit(base(), { op: "add-label-key", row: { key: "1a", name: "x" } }),
    ).toThrow("英字で始め");
  });

  it("完全に消せるのは、使わない項目だけ", () => {
    const remove = { op: "delete", target: "class", key: "major" } as const;
    expect(() => edit(base(), remove)).toThrow("先に「使わない」");
    const retired = edit(base(), { ...remove, op: "retire" });
    expect(
      edit(retired, remove).alarms!.classes!.map((row) => row.key),
    ).toEqual(["process"]);
  });

  it("種別の標準は、当てる操作をしたときだけ警報に入る", () => {
    const project = base();
    const changed = edit(project, {
      op: "update-class",
      row: { ...project.alarms!.classes![1], severity: "medium" },
    });
    expect(changed.alarms!.definitions).toEqual(project.alarms!.definitions);
    const { definitions, classes } = changed.alarms!;
    expect(classDefaultsPending(definitions, classes![1])).toBe(2);
    const next = edit(changed, { op: "apply-class", key: "process" });
    expect(next.alarms!.definitions[1]).toEqual(
      bit(2, {
        severity: "medium",
        ackMode: "none",
        labels: { class: "process" },
      }),
    );
    // しきい値の警報は ACK だけ。
    expect(next.alarms!.definitions[2]).toEqual({
      ...definitions[2],
      ackMode: "none",
    });
    expect(next.alarms!.definitions[0]).toEqual(definitions[0]);
    expect(classDefaultsPending(next.alarms!.definitions, classes![1])).toBe(0);
  });

  it("追加と名前のフォームからコマンドを作る", () => {
    let project = base();
    project = apply(
      project,
      alarmLabelAddCommand(form({ key: " upkeep ", name: "保守" }), "class"),
    );
    expect(project.alarms!.classes![2]).toEqual({
      key: "upkeep",
      name: "保守",
      severity: "medium",
      ackMode: "manual",
    });
    project = apply(
      project,
      alarmLabelAddCommand(form({ key: "line", name: "ライン" }), "labelKey"),
    );
    project = apply(
      project,
      alarmLabelAddCommand(form({ name: "運転の記録" }), "table"),
    );
    expect(project.alarms!.tables![1]).toMatchObject({
      name: "運転の記録",
      classes: [],
      view: "current",
    });
    for (const [target, key] of [
      ["class", "major"],
      ["labelKey", "line"],
      ["table", TABLE],
    ])
      project = apply(
        project,
        alarmLabelNameCommand(
          form({ name: "新" }),
          target,
          key,
          project.alarms,
        ),
      );
    expect(project.alarms!.classes![0].name).toBe("新");
    expect(project.alarms!.labelKeys![1]).toEqual({ key: "line", name: "新" });
    expect(project.alarms!.tables![0].name).toBe("新");
    // 訳を入れると、使う言語にも足す。空にすると訳を外す。
    const translate = (translatedName: string) =>
      apply(
        project,
        alarmLabelNameCommand(
          form({ name: "新", translatedName }),
          "class",
          "major",
          project.alarms,
          "en",
        ),
      );
    project = translate(" Major ");
    expect(project.alarms!.classes![0]).toMatchObject({
      name: "新",
      severity: "high",
      nameTranslations: { en: "Major" },
    });
    expect(project.localization).toEqual({
      defaultLocale: "ja",
      locales: ["ja", "en"],
    });
    expect(translate(" ").alarms!.classes![0]).not.toHaveProperty(
      "nameTranslations",
    );
    expect(() =>
      alarmLabelNameCommand(form({ name: "x" }), "class", "?", project.alarms),
    ).toThrow("見つかりません");
    expect(() =>
      alarmLabelAddCommand(form({ key: "a", name: " " }), "class"),
    ).toThrow("名前を入力");
  });

  it("警報の詳細で種別と区分を変え、空にした値は残さない", () => {
    const project = base();
    const [definition] = project.alarms!.definitions;
    const values = alarmDefinitionFormValues(definition, ["area"]);
    expect(values).toMatchObject({
      "labels.class": "major",
      "labels.area": "A棟",
    });
    const submit = (patch: Record<string, string>) =>
      apply(
        project,
        alarmDefinitionFormCommand(
          form({ ...values, ...patch }),
          definition,
          undefined,
          "en",
          ["area"],
        ),
      ).alarms!.definitions[0].labels;
    expect(
      submit({ "labels.class": "process", "labels.area": " C棟 " }),
    ).toEqual({ class: "process", area: "C棟" });
    expect(submit({ "labels.class": "" })).toEqual({ area: "A棟" });
    expect(submit({ "labels.class": "", "labels.area": "" })).toBeUndefined();
  });

  it("一覧を種別と区分で絞る", () => {
    const { definitions } = base().alarms!;
    const shown = (filter: AlarmLabelFilter) =>
      definitions
        .filter((row) => matchesAlarmLabels(row, filter))
        .map((row) => row.name.slice(-1))
        .join("");
    expect(shown({})).toBe("1234");
    expect(shown({ class: "process" })).toBe("23");
    expect(shown({ class: "process", area: "B棟" })).toBe("3");
    expect(shown({ area: null })).toBe("24");
    expect(alarmLabelValues(definitions, "area")).toEqual(["A棟", "B棟"]);
  });

  it("全部消すと、alarms に空の一覧を残さない", () => {
    const project = parseProject(JSON.stringify(sample));
    const row = { key: "area", name: "エリア" };
    let next = edit(project, { op: "add-label-key", row });
    expect(next.alarms).toEqual({ definitions: [], labelKeys: [row] });
    next = edit(next, { op: "retire", target: "labelKey", key: "area" });
    next = edit(next, { op: "delete", target: "labelKey", key: "area" });
    expect(next).not.toHaveProperty("alarms");
  });
});
