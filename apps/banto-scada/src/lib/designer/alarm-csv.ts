import {
  ALARM_LIMIT_KEYS,
  ALARM_SEVERITIES,
  MAX_ALARM_DEFINITIONS,
  validateAlarms,
  validateAlarmTagType,
  type AlarmDefinition,
} from "../alarms";
import {
  activeLabelKeys,
  ALARM_CLASS_LABEL,
  sameAlarmKey,
} from "../alarm-labels";
import { serializeHubCsv } from "../hub-tag-csv";
import type { Project, ProjectLocale } from "../project";
import {
  alarmDefinitionFormCommand,
  alarmDefinitionFormValues,
} from "./forms/alarm-definition-form";
import { escapeCell, unescapeCell } from "./template-csv";

// 警報の定義の CSV（#480、docs/design/runtime/alarm-csv.md）。1 行が 1 つの定義。
// 値の規則は詳細フォームと同じ（`alarm-definition-form.ts` に渡して組み立てる）。

/** 上限の件数・文字数まで使った書き出し（約 11 MB）も取り込める大きさ。 */
export const MAX_ALARM_CSV_BYTES = 16 * 1024 * 1024;
export const ALARM_CSV_FILE_NAME = "alarm-definitions.csv";

type Choice = readonly [value: string, label: string, ...aliases: string[]];
interface Column {
  /** 詳細フォームの欄の名前（`id`・`kind`・`enabled` は CSV だけの欄）。 */
  key: string;
  label: string;
  /** 自由な文字の上限。無いときは数か選択肢。 */
  maxLength?: number;
  choices?: readonly Choice[];
  /** この種類の定義だけの欄。 */
  only?: "threshold" | "bit";
  /** 種別。セルはキーで、名前は読む人のための添え書き。 */
  alarmClass?: true;
}

const SEVERITIES: readonly Choice[] = ALARM_SEVERITIES;
const yes = ["true", "1", "yes", "はい"],
  no = ["false", "0", "no", "いいえ"];

const CLASS_COLUMN: Column = {
  key: `labels.${ALARM_CLASS_LABEL}`,
  label: "種別",
  alarmClass: true,
};
/** キーに、読む人のための名前を添える。照合はキーだけで行う。 */
const named = ({ key, name }: { key: string; name: string }) =>
  `${key}（${name}）`;
const KEY_COLUMN = "区分:";
/** `キー（名前）` を分ける。全角と半角の違いは見ない。 */
function splitNamed(text: string): { key: string; name?: string } {
  const [, key, name] = /^([^(]*)(?:\((.*)\))?$/su.exec(
    text.normalize("NFKC").trim(),
  ) ?? [, text];
  return { key: (key ?? "").trim(), name };
}
/** 使っている種別と区分の列。種別を作っていない Project の書き出しには、種別の列を出さない。 */
const labelColumns = (alarms: Project["alarms"]): Column[] => [
  ...(alarms?.classes?.some((row) => !row.retired) ? [CLASS_COLUMN] : []),
  ...activeLabelKeys(alarms).map((row) => ({
    key: `labels.${row.key}`,
    label: `${KEY_COLUMN}${named(row)}`,
    maxLength: 64,
  })),
];

function csvColumns(locale: ProjectLocale): Column[] {
  return [
    { key: "id", label: "id" },
    { key: "name", label: "名前", maxLength: 100 },
    { key: "translatedName", label: `名前@${locale}`, maxLength: 100 },
    {
      key: "kind",
      label: "種類",
      choices: [
        ["bit", "bit"],
        ["threshold", "しきい値"],
      ],
    },
    {
      key: "enabled",
      label: "有効",
      choices: [
        ["true", "有効", ...yes],
        ["false", "無効", ...no],
      ],
    },
    { key: "tag", label: "タグ", maxLength: 1024 },
    {
      key: "activeWhen",
      label: "発生の条件",
      only: "bit",
      choices: [
        ["true", "ON", "ONで発生", "1"],
        ["false", "OFF", "OFFで発生", "0"],
      ],
    },
    { key: "severity", label: "重要度", only: "bit", choices: SEVERITIES },
    { key: "message", label: "メッセージ", only: "bit", maxLength: 200 },
    {
      key: "translatedMessage",
      label: `メッセージ@${locale}`,
      only: "bit",
      maxLength: 200,
    },
    ...ALARM_LIMIT_KEYS.flatMap((limit): Column[] => {
      const name = limit.toUpperCase();
      const only = "threshold";
      return [
        { key: `${limit}.value`, label: `${name} の値`, only },
        {
          key: `${limit}.severity`,
          label: `${name} の重要度`,
          only,
          choices: SEVERITIES,
        },
        {
          key: `${limit}.message`,
          label: `${name} のメッセージ`,
          only,
          maxLength: 200,
        },
        {
          key: `${limit}.translatedMessage`,
          label: `${name} のメッセージ@${locale}`,
          only,
          maxLength: 200,
        },
      ];
    }),
    { key: "deadband", label: "deadband", only: "threshold" },
    { key: "onDelayMs", label: "発生の遅延（ms）" },
    { key: "offDelayMs", label: "復帰の遅延（ms）" },
    {
      key: "ackMode",
      label: "ACK",
      choices: [
        ["manual", "必要"],
        ["autoOnReturn", "必要（復帰で自動復旧）"],
        ["none", "不要（無音）"],
        ["noneWithSound", "不要（発生時に一度鳴らす）"],
      ],
    },
    {
      key: "ackOnSilence",
      label: "ブザー停止で自動 ACK",
      choices: [
        ["yes", "する", ...yes],
        ["no", "しない", ...no],
      ],
    },
  ];
}

/** 見出しと選択肢の比べ方。全角と半角、大文字と小文字、空白の違いは見ない。 */
const normalize = (text: string) =>
  text.normalize("NFKC").replace(/\s+/gu, "").toLowerCase();

type Values = Record<string, string>;

const noAck = (mode: string | undefined) =>
  mode === "none" || mode === "noneWithSound";

function csvValues(
  definition: AlarmDefinition,
  alarms: Project["alarms"],
): Values {
  const values: Values = {
    ...alarmDefinitionFormValues(
      definition,
      activeLabelKeys(alarms).map(({ key }) => key),
    ),
    id: definition.id,
    kind: definition.source.kind,
    enabled: String(definition.enabled),
    ackMode: definition.ackMode ?? "manual",
  };
  for (const limit of ALARM_LIMIT_KEYS)
    if (!values[`${limit}.value`]) values[`${limit}.severity`] = "";
  // ACK が不要の警報では使わない（詳細フォームも保存しない）。
  if (noAck(values.ackMode)) values.ackOnSilence = "no";
  return values;
}

/** CSV に無い列の、新しい定義での値。 */
const DEFAULTS: Values = {
  enabled: "true",
  activeWhen: "true",
  severity: "high",
  ackMode: "manual",
  ackOnSilence: "no",
  ...Object.fromEntries(
    ALARM_LIMIT_KEYS.map((limit) => [`${limit}.severity`, "medium"]),
  ),
};

const shown = (
  column: Column,
  value: string | undefined,
  alarms: Project["alarms"],
) => {
  if (column.alarmClass) {
    const row = alarms?.classes?.find(({ key }) => key === value);
    return row ? named(row) : (value ?? "");
  }
  return column.choices?.find(([key]) => key === value)?.[1] ?? value ?? "";
};

const translationLocale = (
  project: Pick<Project, "localization">,
): ProjectLocale =>
  project.localization?.defaultLocale === "en" ? "ja" : "en";

export function alarmCsv(
  project: Pick<Project, "alarms" | "localization">,
): string {
  const { alarms } = project;
  const columns = [
    ...csvColumns(translationLocale(project)),
    ...labelColumns(alarms),
  ];
  return serializeHubCsv([
    columns.map(({ label }) => label),
    ...(alarms?.definitions ?? []).map((definition) => {
      const values = csvValues(definition, alarms);
      return columns.map((column) => {
        const text = shown(column, values[column.key], alarms);
        return column.maxLength ? escapeCell(text) : text;
      });
    }),
  ]);
}

export interface AlarmCsvChange {
  name: string;
  /** 変わる欄。足す定義では空。 */
  fields: { label: string; from: string; to: string }[];
}
export interface AlarmCsvPlan {
  /** 適用する定義（足すものは id が空で、適用のときに付ける）。 */
  definitions: AlarmDefinition[];
  added: AlarmCsvChange[];
  changed: AlarmCsvChange[];
  unchanged: number;
  /** CSV に無く、そのまま残る定義。 */
  kept: number;
  /** 使わなかった列の見出し。 */
  ignored: string[];
  /** 種別・区分に添えた名前が、今の名前と違うところ。取り込みは止めない。 */
  notes: string[];
  /** 取り込めない理由。1 件でもあれば適用しない。 */
  problems: string[];
}

/** 読んだ CSV から、足す定義・変わる定義を求める。Project は変えない。 */
export function planAlarmCsv(
  project: Pick<Project, "alarms" | "localization">,
  header: readonly string[],
  records: readonly { line: number; fields: readonly string[] }[],
  tags?: readonly { externalName: string; type: string }[],
): AlarmCsvPlan {
  const locale = translationLocale(project);
  const { alarms } = project;
  const all = [
    ...csvColumns(locale),
    CLASS_COLUMN,
    ...labelColumns(alarms).filter((column) => column !== CLASS_COLUMN),
  ];
  // 既定の言語が違う Project の CSV は、原文と訳が逆になる（#678 レビュー）。
  const swapped = csvColumns(locale === "en" ? "ja" : "en").filter(
    ({ label }) => label.includes("@"),
  );
  const current = alarms?.definitions ?? [];
  const notes = new Set<string>();
  /** 添えた名前が今の名前と違えば知らせる。 */
  const compare = (
    written: { name?: string },
    row: { key: string; name: string },
    what: string,
  ) => {
    if (
      written.name !== undefined &&
      normalize(written.name) !== normalize(row.name)
    )
      notes.add(
        `${what}「${row.key}」の名前は、CSV では「${written.name}」、今は「${row.name}」です`,
      );
  };
  const labelHeader = (raw: string): Column | null => {
    const text = raw.normalize("NFKC").trim();
    const written = splitNamed(text.slice(KEY_COLUMN.length));
    const row = sameAlarmKey(alarms?.labelKeys, written.key);
    if (row && !row.retired) {
      compare(written, row, "区分");
      return all.find(({ key }) => key === `labels.${row.key}`)!;
    }
    plan.problems.push(
      row
        ? `見出し「${raw.trim()}」の区分「${row.name}」は、使わない区分です。「種別・表・区分」で戻すか、列を消してください`
        : `見出し「${raw.trim()}」のキーの区分がありません。先に「種別・表・区分」で足してください（名前でなくキーで照合します）`,
    );
    return null;
  };
  const plan: AlarmCsvPlan = {
    definitions: [],
    added: [],
    changed: [],
    unchanged: 0,
    kept: 0,
    ignored: [],
    notes: [],
    problems: [],
  };
  const reversed: string[] = [];
  const columns = header.map((raw) => {
    if (!raw.trim()) return null;
    if (raw.normalize("NFKC").trim().startsWith(KEY_COLUMN))
      return labelHeader(raw);
    const column = all.find(({ label }) => normalize(label) === normalize(raw));
    if (
      !column &&
      swapped.some(({ label }) => normalize(label) === normalize(raw))
    )
      reversed.push(raw.trim());
    else if (!column) plan.ignored.push(raw.trim());
    return column ?? null;
  });
  if (reversed.length)
    plan.problems.push(
      `見出し「${reversed.join("」「")}」は、この Project の既定の言語の訳です。既定の言語が違う Project の CSV は、原文と訳が逆になるので取り込めません。既定の言語が同じ Project で取り込むか、原文の列と訳の列の見出しを入れ替えてください（「名前」を「名前@${locale}」に、「名前@${locale === "en" ? "ja" : "en"}」を「名前」に）`,
    );
  for (const column of all)
    if (columns.filter((item) => item === column).length > 1)
      plan.problems.push(`見出し「${column.label}」が重複しています`);
  const has = (key: string) => columns.some((column) => column?.key === key);
  if (!has("id") && !has("name"))
    plan.problems.push(
      "見出しに「id」か「名前」の列が要ります。書き出した CSV の見出しに合わせてください",
    );
  // 見出しが違えば行の説明は当てにならないので、見出しの問題だけを示す。
  if (plan.problems.length) return plan;
  // 行に要る欄の数。右端の、見出しの無い列は数えない。
  const width = header.reduce(
    (last, text, index) => (text.trim() ? index + 1 : last),
    0,
  );
  const seen = new Set<string>();
  const planned: { line: number; definition: AlarmDefinition }[] = [];
  for (const { line, fields } of records) {
    const problems: string[] = [];
    if (fields.length > header.length)
      problems.push(
        "見出しより欄が多くあります（値のカンマは引用符で囲みます）",
      );
    // 足りない欄を空欄と読むと、メッセージや限界を黙って消してしまう。
    if (fields.length < width)
      problems.push(
        `欄が足りません（見出しは ${width} 列、この行は ${fields.length} 列）。空にする欄も、カンマは残してください`,
      );
    const cells: Values = {};
    columns.forEach((column, index) => {
      if (!column || index >= fields.length) return;
      const { key, label, choices, maxLength } = column;
      const text = unescapeCell(fields[index]);
      if (column.alarmClass && text.trim()) {
        const written = splitNamed(text);
        const row = sameAlarmKey(alarms?.classes, written.key);
        if (row && !row.retired) {
          cells[key] = row.key;
          compare(written, row, "種別");
        } else
          problems.push(
            row
              ? `「種別」の「${text.trim()}」は、使わない種別です`
              : `「種別」の「${text.trim()}」のキーの種別がありません。先に「種別・表・区分」で足してください（名前でなくキーで照合します）`,
          );
        return;
      }
      if (choices && text.trim()) {
        const choice = choices.find((words) =>
          words.some((word) => normalize(word) === normalize(text)),
        );
        if (choice) cells[key] = choice[0];
        else
          problems.push(
            `「${label}」の「${text.trim()}」は使えません（${choices.map((words) => words[1]).join("・")}）`,
          );
      } else {
        // タグの外部名は、前後の空白も名前の一部。
        cells[key] = key === "tag" ? text : text.trim();
        if (maxLength && Array.from(cells[key]).length > maxLength)
          problems.push(`「${label}」は ${maxLength} 文字までです`);
        // eslint-disable-next-line no-control-regex
        if (/[\u0000-\u001f\u007f\u2028\u2029]/u.test(cells[key]))
          problems.push(`「${label}」に改行・タブなどの制御文字があります`);
      }
    });
    const id = (cells.id ?? "").toLowerCase();
    const existing = id
      ? current.find((row) => row.id === id)
      : current.find((row) => row.name === cells.name);
    if (id && !existing)
      problems.push(
        "id がこの Project にありません。新しい警報として足すときや、別の Project の CSV を使うときは、id を空にします",
      );
    if (existing) {
      if (seen.has(existing.id))
        problems.push(`警報「${existing.name}」の行が 2 つあります`);
      seen.add(existing.id);
    }
    const saved = existing && csvValues(existing, alarms);
    const kind = cells.kind || (!has("kind") && saved?.kind) || "";
    if (!kind && !problems.some((text) => text.startsWith("「種類」")))
      problems.push("「種類」（bit・しきい値）を入れてください");
    if (kind)
      for (const column of all) {
        const cell = cells[column.key];
        if (cell === undefined || !has(column.key)) continue;
        if (column.only && column.only !== kind) {
          if (cell)
            problems.push(
              `「${column.label}」は${kind === "bit" ? " bit の警報" : "しきい値の警報"}では使いません。空にしてください`,
            );
          continue;
        }
        if (cell) continue;
        const [limit, part] = column.key.split(".");
        const required =
          column.key === "enabled" ||
          column.key === "activeWhen" ||
          column.key === "severity" ||
          (part === "severity" &&
            !!(cells[`${limit}.value`] ?? saved?.[`${limit}.value`]));
        if (required) problems.push(`「${column.label}」を入れてください`);
      }
    if (kind === "threshold")
      for (const limit of ALARM_LIMIT_KEYS)
        if (
          !(cells[`${limit}.value`] ?? saved?.[`${limit}.value`]) &&
          (cells[`${limit}.message`] || cells[`${limit}.translatedMessage`])
        )
          problems.push(
            `${limit.toUpperCase()} のメッセージがありますが、値がありません`,
          );
    // 足す警報で省いた重要度と ACK は、画面で種別を選んだときと同じく種別の標準。
    const chosen =
      !existing &&
      alarms?.classes?.find((row) => row.key === cells[CLASS_COLUMN.key]);
    const standard = chosen
      ? { severity: chosen.severity, ackMode: chosen.ackMode }
      : undefined;
    // 空のセルは「必要」。列が無ければ、今の値か種別の標準で確かめる。
    if (
      cells.ackOnSilence === "yes" &&
      noAck(cells.ackMode ?? (saved ?? standard)?.ackMode)
    )
      problems.push(
        "「ブザー停止で自動 ACK」は、ACK が要る警報だけで「する」にできます",
      );
    if (!problems.length) {
      const values: Values = { ...DEFAULTS };
      for (const source of [standard, saved, cells])
        for (const [key, value] of Object.entries(source ?? {}))
          // 空の選択肢は既定（使わない限界の重要度、ACK）。
          if (value || !all.find((column) => column.key === key)?.choices)
            values[key] = value;
      if (!cells.ackMode && has("ackMode")) values.ackMode = "manual";
      if (!cells.ackOnSilence && has("ackOnSilence"))
        values.ackOnSilence = "no";
      values.autoReturn = values.ackMode === "autoOnReturn" ? "yes" : "no";
      const enabled = values.enabled === "true";
      const source: AlarmDefinition["source"] =
        kind === "bit"
          ? { kind, tag: "", activeWhen: true }
          : { kind: "threshold", tag: "", limits: {} };
      try {
        const command = alarmDefinitionFormCommand(
          { get: (key) => values[key] ?? null },
          {
            id: existing?.id ?? "",
            name: "",
            enabled,
            source,
            // 列の無い種別と区分は、今の値のまま。
            ...(existing?.labels ? { labels: existing.labels } : {}),
          },
          undefined,
          locale,
          activeLabelKeys(alarms).map(({ key }) => key),
        );
        if (command.type !== "update-alarm-definition") throw new Error();
        const { definition } = command;
        validateAlarms({ ...alarms, definitions: [definition] });
        const next = csvValues(definition, alarms);
        const changes = all.flatMap((column) => {
          const from = shown(column, saved?.[column.key], alarms);
          const to = shown(column, next[column.key], alarms);
          return from === to ? [] : [{ label: column.label, from, to }];
        });
        if (existing && !changes.length) plan.unchanged++;
        else {
          // 変えない警報の型の違いは、ここでは止めない。
          if (tags) validateAlarmTagType(definition, tags);
          planned.push({ line, definition });
          (existing ? plan.changed : plan.added).push({
            name: existing?.name ?? definition.name,
            fields: existing ? changes : [],
          });
        }
      } catch (cause) {
        problems.push(cause instanceof Error ? cause.message : String(cause));
      }
    }
    plan.problems.push(...problems.map((text) => `${line} 行目: ${text}`));
  }
  plan.notes = [...notes];
  plan.definitions = planned.map(({ definition }) => definition);
  plan.kept = current.filter(({ id }) => !seen.has(id)).length;
  // 名前の重なりは、取り込んだ後の一覧で見る（2 つの名前の入れ替えは通す）。
  const updated = new Map(plan.definitions.map((row) => [row.id, row]));
  const names = new Map<string, number>();
  for (const row of [
    ...current.map((row) => updated.get(row.id) ?? row),
    ...plan.definitions.filter((row) => !row.id),
  ])
    names.set(row.name, (names.get(row.name) ?? 0) + 1);
  for (const { line, definition } of planned)
    if (names.get(definition.name)! > 1)
      plan.problems.push(
        `${line} 行目: 名前「${definition.name}」がほかの警報と重なります`,
      );
  const total = current.length + plan.added.length;
  if (total > MAX_ALARM_DEFINITIONS)
    plan.problems.push(
      `取り込むと警報の定義が ${total} 件になります。${MAX_ALARM_DEFINITIONS} 件までにしてください`,
    );
  return plan;
}
