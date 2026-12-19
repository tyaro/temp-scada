import type { TableShape } from "../../project";
import type { TableCellState } from "../../table";
import {
  blinkFieldValues,
  DEFAULT_BOOL_DISPLAY,
  parseBoolDisplay,
} from "./bool-display";

/**
 * Inspector の「セルの状態表示」（Issue #303 第2段）。選べるセル全部の値を
 * 「セルごとの欄の名前 → 値」の JSON にして、表のフォームの hidden の入力 1 つ
 * （`TABLE_CELL_STATES_FIELD`）に持つ。実の入力欄は選んだセルの分だけ作り、
 * その変更で JSON を書き換える（大きな表で欄が数万になるのを避ける）。下書きは
 * ほかの欄と同じく drafts.track が hidden の入力から保ち、「変更を適用」で
 * 他の欄と一緒に 1 履歴にする。
 */

/** 全セルの状態表示の下書き（JSON）を持つ hidden の入力の名前。 */
export const TABLE_CELL_STATES_FIELD = "tableCellStates";

/** 下書きの JSON を読む（空や壊れた値は空の下書き）。 */
export function readTableCellStateDraft(text: string): Record<string, string> {
  if (!text) return {};
  try {
    const value: unknown = JSON.parse(text);
    if (value === null || typeof value !== "object" || Array.isArray(value))
      return {};
    return Object.fromEntries(
      Object.entries(value).filter(
        (entry): entry is [string, string] => typeof entry[1] === "string",
      ),
    );
  } catch {
    return {};
  }
}

/** 下書きの JSON の 1 欄を書き換える（ほかの欄の並びは保つ）。 */
export function writeTableCellStateDraft(
  text: string,
  field: string,
  value: string,
): string {
  return JSON.stringify({ ...readTableCellStateDraft(text), [field]: value });
}

/** 状態表示を編集できるセル（0 始まりの位置と、選択肢の名前）。 */
export interface TableCellStateCandidate {
  row: number;
  column: number;
  label: string;
}

/** セルごとの欄の名前（下書きの JSON の項目名）。 */
export function tableCellStateField(
  row: number,
  column: number,
  key: string,
): string {
  return `tableCell:${row}:${column}:${key}`;
}

/**
 * 下書きに無くてもよいセルの欄（画面の表の機器の slot、#312 W3a）。値の無い
 * セルでは下書きに項目を持たない（全セル分の欄で JSON を大きくしない）。
 */
export const OPTIONAL_TABLE_CELL_KEYS = [
  "trueTranslation_en",
  "trueTranslation_ja",
  "falseTranslation_en",
  "falseTranslation_ja",
  "equipmentId",
  "slotName",
  "press",
] as const;

/**
 * 選択肢: Symbol 定義の表は slotBinding のあるセル、画面の表は全セル（機器の
 * slot を割り当てられる、#312 W3a）。「行:列 · タグ名／slot 名／機器番号 slot 名」
 * （1 始まり）。保存済みの表から作る。
 */
export function tableCellStateCandidates(
  shape: TableShape,
  definition: boolean,
  equipmentCode: (equipmentId: string) => string | undefined = () => undefined,
): TableCellStateCandidate[] {
  return shape.cells.flatMap((cells, row) =>
    cells.flatMap((cell, column) => {
      const position = `${row + 1}:${column + 1}`;
      if (definition)
        return cell.slotBinding === undefined
          ? []
          : [
              {
                row,
                column,
                label: `${position} · ${cell.slotBinding.slotName}`,
              },
            ];
      const target = cell.equipmentSlot;
      const name =
        cell.binding?.externalName ??
        (target
          ? `${equipmentCode(target.equipmentId) ?? "?"} ${target.slotName}`
          : undefined);
      return [
        {
          row,
          column,
          // 値の無いセルも「行:列」だけにしない（選択肢の value の「行:列」と紛れない）。
          label: `${position} · ${name ?? "（値なし）"}`,
        },
      ];
    }),
  );
}

/** 機器の slot のセルの保存済みの状態の色（機器・slot と組で下書きに持つ）。 */
function savedStateColorsValue(
  equipmentId: string,
  slotName: string,
  unknownColor: string,
): string {
  return JSON.stringify([equipmentId, slotName, unknownColor]);
}

/** フォームの初期値（drafts.track に渡す。hidden の入力 1 つ分）。 */
export function tableCellStateValues(
  shape: TableShape,
  definition: boolean,
): Record<string, string> {
  const values: Record<string, string> = {};
  for (const { row, column } of tableCellStateCandidates(shape, definition)) {
    const cell = shape.cells[row][column];
    const field = (key: string) => tableCellStateField(row, column, key);
    if (definition) {
      values[field("stateTarget")] = cell.stateTarget ?? "text";
      values[field("press")] = cell.press ?? "";
      continue;
    }
    const target = cell.equipmentSlot;
    if (target) {
      // 機器の slot のセル（#312 W3a）。
      values[field("equipmentId")] = target.equipmentId;
      values[field("slotName")] = target.slotName;
      if (cell.press) values[field("press")] = cell.press;
      if (cell.stateColors) {
        values[field("stateTarget")] = cell.stateTarget ?? "text";
        values[field("slotStateColors")] = savedStateColorsValue(
          target.equipmentId,
          target.slotName,
          cell.stateColors.unknownColor,
        );
      }
      continue;
    }
    if (!cell.binding) continue;
    values[field("stateTarget")] = cell.stateTarget ?? "text";
    const shown = cell.boolDisplay ?? DEFAULT_BOOL_DISPLAY;
    values[field("boolDisplayMode")] = cell.boolDisplay
      ? "enabled"
      : "disabled";
    for (const key of ["true", "false"] as const)
      for (const [locale, text] of Object.entries(
        shown[key].textTranslations ?? {},
      ))
        values[field(`${key}Translation_${locale}`)] = text;
    values[field("trueText")] = shown.true.text;
    values[field("trueColor")] = shown.true.color;
    values[field("falseText")] = shown.false.text;
    values[field("falseColor")] = shown.false.color;
    // 点滅（#310）も下書きの JSON に持ち、無変更の適用で消さない。
    for (const key of ["true", "false"] as const)
      for (const [name, value] of Object.entries(
        blinkFieldValues(key, shown[key]),
      ))
        values[field(name)] = value;
    values[field("unknownColor")] = shown.unknownColor;
  }
  return { [TABLE_CELL_STATES_FIELD]: JSON.stringify(values) };
}

/**
 * フォームの下書きの JSON からセルごとの状態表示を読む（rows × columns の位置で対応させる）。
 * 欄のないセルは undefined。使えないセルの値を外すのは buildTableCells が行う。
 */
export function parseTableCellStates(
  data: Pick<FormData, "get">,
  rows: number,
  columns: number,
  definition: boolean,
): (TableCellState | undefined)[][] {
  const stored = readTableCellStateDraft(
    String(data.get(TABLE_CELL_STATES_FIELD) ?? ""),
  );
  const draft = { get: (name: string) => stored[name] ?? null };
  return Array.from({ length: rows }, (_, row) =>
    Array.from({ length: columns }, (_, column) => {
      const field = (key: string) => tableCellStateField(row, column, key);
      const target = draft.get(field("stateTarget"));
      const equipmentId = definition
        ? ""
        : (draft.get(field("equipmentId")) ?? "");
      if (target === null && !equipmentId) return undefined;
      const where = `セルの状態表示の${row + 1}行${column + 1}列`;
      if (target !== null && target !== "text" && target !== "fill")
        throw new Error(`${where}の状態の色の使い先を選択してください。`);
      let equipmentSlot;
      let stateColors;
      if (equipmentId) {
        const slotName = draft.get(field("slotName")) ?? "";
        if (!slotName)
          throw new Error(`${where}の機器のslotを選択してください。`);
        equipmentSlot = { equipmentId, slotName };
        // 保存済みの状態の色は、同じ機器・slot のままのときだけ保つ。
        const saved = draft.get(field("slotStateColors"));
        if (saved !== null) {
          const [id, name, unknownColor] = JSON.parse(saved) as string[];
          if (id === equipmentId && name === slotName)
            stateColors = { unknownColor };
        }
      }
      let boolDisplay;
      if (!definition && draft.get(field("boolDisplayMode")) !== null)
        try {
          boolDisplay = parseBoolDisplay(draft, field) ?? undefined;
        } catch (error) {
          throw new Error(
            `${where}: ${error instanceof Error ? error.message : String(error)}`,
          );
        }
      return {
        ...(boolDisplay ? { boolDisplay } : {}),
        // 文字は既定（項目なし）なので保存しない。
        ...(target === "fill" ? { stateTarget: "fill" as const } : {}),
        ...(equipmentSlot ? { equipmentSlot } : {}),
        ...(stateColors ? { stateColors } : {}),
        // 押すとその場で書く（#312 W1a・W3a）。slot か機器の slot のセルだけ。
        ...((definition || equipmentSlot) &&
        draft.get(field("press")) === "write"
          ? { press: "write" as const }
          : {}),
      };
    }),
  );
}
