import type { ScreenTemplateCommand } from "../editor/commands";
import { serializeHubCsv } from "../hub-tag-csv";
import type { Project, ProjectLocale, Screen } from "../project";
import type { ScreenTemplate } from "../screen-template";
import { templateTranslationLocale } from "./forms/screen-template-form";
import { templateEquipmentColumns } from "./template-equipment";

// ひな形の表の CSV（#536 T3、docs/design/editor/screen-template.md の「表の CSV」）。
// 見出しは `id`、引数の名前、訳は `名前@言語`、機器の列は `機器:機器番号`。

/** 見出しを除いた行の上限（表の行は 100 件までで、取り込みは行を消さない）。 */
export const MAX_TEMPLATE_CSV_RECORDS = 100;
export const MAX_TEMPLATE_CSV_BYTES = 5 * 1024 * 1024;

type ImportCommand = Extract<
  ScreenTemplateCommand,
  { type: "import-template-rows" }
>;
export type TemplateCsvRow = ImportCommand["rows"][number];

/**
 * 表計算ソフトが数式として読む値の頭に `'` を足す。もとから `'=…` の値にも足すので、
 * 取り込みで 1 つ外せば必ず元の値に戻る。
 */
export const escapeCell = (text: string) =>
  /^'*[=+\-@]/u.test(text) ? `'${text}` : text;
export const unescapeCell = (text: string) =>
  /^'+[=+\-@]/u.test(text) ? text.slice(1) : text;

/** 引数の見出し。`id` という名前の引数は、行の id の列と分けるため `{id}` と書く。 */
const parameterHeader = (name: string) =>
  name.toLowerCase() === "id" ? `{${name}}` : name;

const otherLocale = (project: Pick<Project, "localization">): ProjectLocale =>
  project.localization?.defaultLocale === "en" ? "ja" : "en";

export function templateCsv(
  project: Pick<Project, "localization" | "equipment">,
  screen: Pick<Screen, "objects">,
  template: ScreenTemplate,
): string {
  const locale = templateTranslationLocale(project, template);
  const names = template.parameters.map(({ name }) => name);
  const columns = templateEquipmentColumns(screen, template);
  const codes = new Map(project.equipment?.map((item) => [item.id, item.code]));
  const code = (id: string | undefined) => (id && codes.get(id)) || "";
  return serializeHubCsv([
    [
      "id",
      ...names.flatMap((name) => [
        parameterHeader(name),
        ...(locale ? [`${parameterHeader(name)}@${locale}`] : []),
      ]),
      ...columns.map((from) => `機器:${code(from)}`),
    ],
    ...template.instances.map((row) => [
      row.id,
      ...names.flatMap((name) => [
        escapeCell(row.values[name] ?? ""),
        ...(locale
          ? [escapeCell(row.valueTranslations?.[locale]?.[name] ?? "")]
          : []),
      ]),
      ...columns.map((from) => escapeCell(code(row.equipment?.[from]))),
    ]),
  ]);
}

export function templateCsvFileName(screenName: string) {
  // eslint-disable-next-line no-control-regex
  const safe = screenName.replace(/[\\/:*?"<>|\u0000-\u001F]/g, "_").trim();
  return `template-${safe || "screen"}.csv`;
}

export interface TemplateCsvPlan {
  /** 適用する行（足す行と、変わる行だけ）。 */
  rows: TemplateCsvRow[];
  added: number;
  changed: number;
  unchanged: number;
  /** CSV に無く、そのまま残る行。 */
  kept: number;
  /** 使わなかった列の見出し。 */
  ignored: string[];
  /** 取り込めない理由。1 件でもあれば適用しない。 */
  problems: string[];
}

type Column =
  | { kind: "id" }
  | { kind: "value"; name: string }
  | { kind: "translation"; name: string }
  | { kind: "equipment"; from: string };

/** 読んだ CSV から、足す行・変わる行を求める。Project は変えない。 */
export function planTemplateCsv(
  project: Pick<Project, "localization" | "equipment">,
  template: ScreenTemplate,
  header: readonly string[],
  records: readonly { line: number; fields: readonly string[] }[],
): TemplateCsvPlan {
  const locale = otherLocale(project);
  const names = new Set(template.parameters.map(({ name }) => name));
  const byCode = new Map(project.equipment?.map((item) => [item.code, item]));
  const existing = new Map(template.instances.map((row) => [row.id, row]));
  const ignored: string[] = [];
  const problems: string[] = [];
  const seenColumns = new Set<string>();
  const columns = header.map((raw): Column | null => {
    const text = raw.trim();
    if (!text) return null;
    const column = ((): Column | null => {
      if (text.toLowerCase() === "id") return { kind: "id" };
      const equipment = /^機器[:：](.*)$/u.exec(text);
      if (equipment) {
        const item = byCode.get(equipment[1].trim());
        if (item) return { kind: "equipment", from: item.id };
        problems.push(
          `見出し「${text}」の機器が台帳にありません。機器番号を確かめてください`,
        );
        return null;
      }
      const [, name, language] =
        /^\{?([A-Za-z][A-Za-z0-9_]*)\}?(?:@([a-z]+))?$/u.exec(text) ?? [];
      if (name && names.has(name)) {
        if (language === undefined) return { kind: "value", name };
        if (language === locale) return { kind: "translation", name };
      }
      ignored.push(text);
      return null;
    })();
    if (!column) return null;
    const key = JSON.stringify(column);
    if (seenColumns.has(key))
      problems.push(`見出し「${text}」が重複しています`);
    seenColumns.add(key);
    return column;
  });
  const missing = [...names].filter(
    (name) => !columns.some((c) => c?.kind === "value" && c.name === name),
  );
  const plan = { added: 0, changed: 0, unchanged: 0 };
  const rows: TemplateCsvRow[] = [];
  const seenRows = new Set<string>();
  if (!columns.some((column) => column !== null))
    problems.push(
      "見出しに、この表の列がありません。書き出した CSV の見出しに合わせてください",
    );
  // 行に要る欄の数。右端の、見出しの無い列は数えない。
  const width = header.reduce(
    (last, text, index) => (text.trim() ? index + 1 : last),
    0,
  );
  // 見出しが違えば行の説明は当てにならないので、見出しの問題だけを示す。
  if (!problems.length)
    for (const { line, fields } of records) {
      const at = (problem: string) => problems.push(`${line} 行目: ${problem}`);
      const row: Required<TemplateCsvRow> = {
        rowId: null,
        values: {},
        translations: { locale, values: {} },
        equipment: {},
      };
      if (fields.length > header.length)
        at("見出しより欄が多くあります（値のカンマは引用符で囲みます）");
      // 足りない欄を空欄と読むと、訳や機器の対応を黙って消してしまう（#670 レビュー）。
      if (fields.length < width) {
        at(
          `欄が足りません（見出しは ${width} 列、この行は ${fields.length} 列）。空にする欄も、カンマは残してください`,
        );
        if (columns[0]?.kind === "id" && fields[0].trim())
          seenRows.add(fields[0].trim().toLowerCase());
        continue;
      }
      columns.forEach((column, index) => {
        if (!column) return;
        const cell = fields[index] ?? "";
        if (column.kind === "id") row.rowId = cell.trim().toLowerCase() || null;
        else if (column.kind === "equipment") {
          const code = unescapeCell(cell).trim();
          const item = byCode.get(code);
          if (code && !item) at(`機器「${code}」が台帳にありません`);
          else row.equipment[column.from] = item?.id ?? "";
        } else {
          const value = unescapeCell(cell);
          const label = header[index].trim();
          if (value.length > 200) at(`「${label}」は 200 文字までです`);
          // eslint-disable-next-line no-control-regex
          else if (/[\u0000-\u001f\u007f\u2028\u2029]/u.test(value))
            at(`「${label}」に改行・タブなどの制御文字があります`);
          else if (column.kind === "value") row.values[column.name] = value;
          else row.translations.values[column.name] = value;
        }
      });
      if (row.rowId === null) {
        if (missing.length)
          at(`新しい行には、引数「${missing.join("」「")}」の列が要ります`);
        plan.added++;
        rows.push(row);
        continue;
      }
      if (seenRows.has(row.rowId)) at("同じ id の行が 2 つあります");
      seenRows.add(row.rowId);
      const current = existing.get(row.rowId);
      if (!current) {
        at("id が表にありません。新しい行として足すときは id を空にします");
        continue;
      }
      const translated = current.valueTranslations?.[locale];
      const differs = (
        next: Record<string, string>,
        now: Record<string, string> | undefined,
      ) =>
        Object.entries(next).some(
          ([key, value]) => value !== (now?.[key] ?? ""),
        );
      if (
        differs(row.values, current.values) ||
        differs(row.translations.values, translated) ||
        differs(row.equipment, current.equipment)
      ) {
        plan.changed++;
        rows.push(row);
      } else plan.unchanged++;
    }
  return {
    ...plan,
    rows,
    kept: template.instances.filter(({ id }) => !seenRows.has(id)).length,
    ignored,
    problems,
  };
}
