import type { AlarmConditionState, AlarmSnapshot } from "./alarm-mirror";
import { ALARM_CLASS_LABEL } from "./alarm-labels";
import type { AlarmSettings, AlarmTable } from "./alarms";
import type { DisplayLocale } from "./localization.svelte";
import type { AlarmHistoryQuery } from "./project-file-service";

/**
 * アラーム一覧の窓の表のタブと、種別・区分の列と絞り込み（#480 L4b）の純関数。
 * 仕様: docs/design/runtime/alarm-labels.md §6.1・§6.2
 */

/** 警報の種別と区分の値。無い・null・`{}` はどれも値なし。 */
export type AlarmLabels = AlarmConditionState["labels"];

export type AlarmNameLang = DisplayLocale | "";

export interface AlarmLabelField {
  readonly key: string;
  /** 項目の名前。種別は null（文は画面の言語で出す）。 */
  readonly name: string | null;
  /** 名前の言語。分からなければ空。 */
  readonly lang: AlarmNameLang;
  /** 訳の無い値の言語。見出しが訳でも、値は原文のまま。 */
  readonly valueLang: AlarmNameLang;
  /** 「使わない」にした項目。履歴の絞り込みにだけ残す。 */
  readonly retired: boolean;
  /** 選べる値。`name` は表示の名前。 */
  readonly values: readonly {
    readonly value: string;
    readonly name: string;
    readonly lang: AlarmNameLang;
    readonly retired: boolean;
  }[];
}

export interface AlarmTableTab {
  readonly id: string;
  readonly name: string;
  readonly lang: AlarmNameLang;
  readonly view: AlarmTable["view"];
  /** 載せる種別。最初の表は、どの表にも載せていない種別も含む。 */
  readonly classes: readonly string[];
  /** 最初の表。種別の無い警報と、知らない種別も出す。 */
  readonly rest: boolean;
}

export interface AlarmLabelView {
  readonly tables: readonly AlarmTableTab[];
  readonly fields: readonly AlarmLabelField[];
}

const NONE: AlarmLabelView = { tables: [], fields: [] };

/**
 * 写しと Project から、出す表と列を決める。対応版の警報サーバーの写しでだけ出す。
 * 適用中の定義が別の Project のものなら、表も名前も当てず、キーのまま出す。
 * 名前に `locale` の訳があれば訳で出す。区分の値は訳を持たず、そのまま出す（D9）。
 */
export function alarmLabelView(
  snapshot: AlarmSnapshot | null,
  projectId: string,
  alarms: AlarmSettings | undefined,
  /** 出す言語（null なら原文のまま）と、Project の原文の言語。 */
  locale: DisplayLocale | null = null,
  originalLocale: DisplayLocale = "ja",
): AlarmLabelView {
  if (!snapshot?.server?.history || !snapshot.applied) return NONE;
  const own = snapshot.applied.projectId === projectId ? alarms : undefined;
  const original: AlarmNameLang = own ? originalLocale : "";
  const named = (row: Pick<AlarmTable, "name" | "nameTranslations">) => {
    const translation = locale && row.nameTranslations?.[locale];
    return translation
      ? { name: translation, lang: locale }
      : { name: row.name, lang: original };
  };
  const applied = new Map<string, Set<string>>();
  const see = (labels: AlarmLabels) => {
    for (const [key, value] of Object.entries(labels ?? {}))
      applied.set(key, (applied.get(key) ?? new Set()).add(value));
  };
  for (const { labels } of Object.values(snapshot.engine?.conditions ?? {}))
    see(labels);
  const inUse = new Set(applied.keys());
  const classesInUse = new Set(applied.get(ALARM_CLASS_LABEL));
  // 区分の候補には、まだ適用していない値も出す。
  for (const { labels } of own?.definitions ?? []) see(labels);

  const classes = own?.classes ?? [];
  const labelKeys = own?.labelKeys ?? [];
  const valuesOf = (key: string) =>
    [...(applied.get(key) ?? [])]
      .sort()
      .map((value) => ({ value, name: value, lang: original, retired: false }));
  const fields: AlarmLabelField[] = [];
  if (classes.length || inUse.has(ALARM_CLASS_LABEL))
    fields.push({
      key: ALARM_CLASS_LABEL,
      name: null,
      lang: original,
      valueLang: original,
      retired: false,
      values: [
        ...classes.map((row) => ({
          value: row.key,
          ...named(row),
          retired: !!row.retired && !classesInUse.has(row.key),
        })),
        ...valuesOf(ALARM_CLASS_LABEL).filter(
          ({ value }) => !classes.some((row) => row.key === value),
        ),
      ],
    });
  for (const row of labelKeys)
    fields.push({
      key: row.key,
      ...named(row),
      valueLang: original,
      // 適用中の定義がまだ使っていれば、使っている項目として出す。
      retired: !!row.retired && !inUse.has(row.key),
      values: valuesOf(row.key),
    });
  for (const key of [...inUse].sort())
    if (key !== ALARM_CLASS_LABEL && !labelKeys.some((row) => row.key === key))
      fields.push({
        key,
        name: key,
        lang: original,
        valueLang: original,
        retired: false,
        values: valuesOf(key),
      });

  const rows = own?.tables ?? [];
  const placed = new Set(rows.flatMap((table) => table.classes));
  const unplaced = (
    fields[0]?.key === ALARM_CLASS_LABEL ? fields[0].values : []
  )
    .map(({ value }) => value)
    .filter((value) => !placed.has(value));
  return {
    fields,
    tables: rows.map((table, index) => ({
      id: table.id,
      ...named(table),
      view: table.view,
      classes: index ? table.classes : [...table.classes, ...unplaced],
      rest: index === 0,
    })),
  };
}

/** 今出ている警報が、その表に載るか。 */
export function inAlarmTable(
  labels: AlarmLabels,
  table: AlarmTableTab,
  tables: readonly AlarmTableTab[],
): boolean {
  const value = labels?.[ALARM_CLASS_LABEL];
  if (value === undefined) return table.rest;
  return (
    table.classes.includes(value) ||
    (table.rest && !tables.some((other) => other.classes.includes(value)))
  );
}

/** 絞り込み。キーごとの値で、`null` はその値の無いもの。無いキーは絞らない。 */
export type AlarmLabelChoice = Readonly<Record<string, string | null>>;

export const matchesLabelChoice = (
  labels: AlarmLabels,
  choice: AlarmLabelChoice,
): boolean =>
  Object.entries(choice).every(
    ([key, value]) => (labels?.[key] ?? null) === value,
  );

/** 列に出す文字と、その言語（空は不明）。知らない値はそのまま。 */
export function alarmLabelText(
  field: AlarmLabelField,
  labels: AlarmLabels,
  /** 行が別の Project のものなら、名前を当てない。 */
  raw = false,
): { readonly text: string; readonly lang: AlarmNameLang } {
  const value = labels?.[field.key];
  if (value === undefined) return { text: "", lang: "" };
  if (raw) return { text: value, lang: "" };
  const known = field.values.find((item) => item.value === value);
  return { text: known?.name ?? value, lang: known?.lang ?? field.valueLang };
}

/** 警報の出来事の種類。未接続・定義の適用など、警報でないものは含まない。 */
export const ALARM_ROW_KINDS: readonly string[] = [
  "occurred",
  "reoccurred",
  "returned",
  "acked",
  "autoAcked",
  "unavailableStarted",
  "unavailableEnded",
  "ended",
];

/** 警報サーバーが 1 回の照会で受ける、分類の条件の数。 */
export const MAX_LABEL_CONDITIONS = 64;

export type AlarmLabelConditions = Pick<
  AlarmHistoryQuery,
  "labels" | "labelMissing"
>;

/**
 * 履歴の照会の、分類の条件。`table` は起きた順の表（「履歴」なら null）で、種別は表が
 * 決め、`choice` の種別は使わない。条件が多過ぎれば null。
 */
export function alarmLabelConditions(
  table: AlarmTableTab | null,
  choice: AlarmLabelChoice,
): AlarmLabelConditions | null {
  const labels: Record<string, readonly string[]> = {};
  const labelMissing: string[] = [];
  if (table) {
    if (table.classes.length) labels[ALARM_CLASS_LABEL] = table.classes;
    if (table.rest) labelMissing.push(ALARM_CLASS_LABEL);
  }
  for (const [key, value] of Object.entries(choice)) {
    if (table && key === ALARM_CLASS_LABEL) continue;
    if (value === null) labelMissing.push(key);
    else labels[key] = [value];
  }
  const count = Object.values(labels).reduce(
    (sum, values) => sum + values.length,
    labelMissing.length,
  );
  if (count > MAX_LABEL_CONDITIONS) return null;
  return {
    ...(Object.keys(labels).length ? { labels } : {}),
    ...(labelMissing.length ? { labelMissing } : {}),
  };
}

/** 出来事が分類の条件に合うか（警報サーバーと同じ: 同じキーは OR、別のキーは AND）。 */
export function matchesLabelConditions(
  labels: AlarmLabels,
  conditions: AlarmLabelConditions,
): boolean {
  const missing = conditions.labelMissing ?? [];
  const keys = new Set([...Object.keys(conditions.labels ?? {}), ...missing]);
  return [...keys].every((key) => {
    const value = labels?.[key];
    return value === undefined
      ? missing.includes(key)
      : (conditions.labels?.[key] ?? []).includes(value);
  });
}
