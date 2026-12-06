import type { Project, TableAction, TableShape } from "../../project";
import { tableSelectableRows } from "../../table";

/**
 * Inspector の「行を選んで一括」（#312 W4b、screen-write-entry §6）。選択の列と
 * 一括のボタンを JSON にして、表のフォームの hidden の入力 1 つ
 * （`TABLE_BATCH_FIELD`）に持つ。下書き・「変更を適用」はほかの欄と同じ。
 */

/** 選択の列と一括のボタンの下書き（JSON）を持つ hidden の入力の名前。 */
export const TABLE_BATCH_FIELD = "tableBatch";

/** 一括のボタンの数の上限（schema の `actions.maxItems`）。 */
export const MAX_TABLE_ACTIONS = 4;
/** ボタンの番号の上限（schema の `buttonIndex.maximum` + 1）。 */
export const MAX_TABLE_ACTION_BUTTONS = 4;
/** 一括のボタンの見出しの文字数の上限（schema の `maxLength`）。 */
export const MAX_TABLE_ACTION_LABEL = 16;

/** 下書きの形（欄の値は文字列。列が空なら選択なし）。 */
export interface TableBatchDraft {
  column: string;
  actions: { label: string; slotName: string; buttonIndex: string }[];
}

/** 保存済みの表から下書きを作る。 */
export function tableBatchDraft(shape: TableShape): TableBatchDraft {
  return {
    column: shape.select ? String(shape.select.column) : "",
    actions: (shape.actions ?? []).map((action) => ({
      label: action.label,
      slotName: action.slotName,
      buttonIndex: String(action.buttonIndex),
    })),
  };
}

/** フォームの初期値（drafts.track に渡す。hidden の入力 1 つ分）。 */
export function tableBatchValues(shape: TableShape): Record<string, string> {
  return { [TABLE_BATCH_FIELD]: JSON.stringify(tableBatchDraft(shape)) };
}

/** 下書きの JSON を読む（空や壊れた値は選択なし）。 */
export function readTableBatchDraft(text: string): TableBatchDraft {
  const empty: TableBatchDraft = { column: "", actions: [] };
  if (!text) return empty;
  try {
    const value = JSON.parse(text) as Partial<TableBatchDraft> | null;
    if (value === null || typeof value !== "object") return empty;
    return {
      column: typeof value.column === "string" ? value.column : "",
      actions: Array.isArray(value.actions)
        ? value.actions.map((action) => ({
            label: String(action?.label ?? ""),
            slotName: String(action?.slotName ?? ""),
            buttonIndex: String(action?.buttonIndex ?? "0"),
          }))
        : [],
    };
  } catch {
    return empty;
  }
}

/**
 * 下書きから `select`・`actions` を読む。列が空なら両方とも持たない（組で持つ、
 * W4a の `dependentRequired`）。列が表の外・選べる行の有無・セルの値などは
 * 適用時の検査（`validateTableSelect`）に任せる。
 */
export function parseTableBatch(
  data: Pick<FormData, "get">,
  columns: number,
): Pick<TableShape, "select" | "actions"> {
  const draft = readTableBatchDraft(String(data.get(TABLE_BATCH_FIELD) ?? ""));
  if (draft.column === "") return {};
  const column = Number(draft.column);
  if (!Number.isInteger(column) || column < 0 || column >= columns)
    throw new Error("行を選ぶ列が表の外です。列を選び直してください。");
  if (!draft.actions.length)
    throw new Error(
      "行を選ぶ列を使うときは、一括のボタンを1つ以上足してください。",
    );
  const actions: TableAction[] = draft.actions.map((action, index) => {
    const where = `一括のボタン${index + 1}`;
    const label = action.label.trim();
    if (!label) throw new Error(`${where}の見出しを入力してください。`);
    if ([...label].length > MAX_TABLE_ACTION_LABEL)
      throw new Error(
        `${where}の見出しは${MAX_TABLE_ACTION_LABEL}文字までにしてください。`,
      );
    if (!action.slotName) throw new Error(`${where}のslotを選択してください。`);
    const buttonIndex = Number(action.buttonIndex);
    if (
      !Number.isInteger(buttonIndex) ||
      buttonIndex < 0 ||
      buttonIndex >= MAX_TABLE_ACTION_BUTTONS
    )
      throw new Error(`${where}のボタンを選択してください。`);
    return { label, slotName: action.slotName, buttonIndex };
  });
  return { select: { column }, actions };
}

/** 選択の列の選択肢（値を持つセルのある列は理由を付けて選べなくする）。 */
export interface TableBatchColumnOption {
  column: number;
  label: string;
  /** 選べない理由（選べるなら undefined）。 */
  reason?: string;
}

/**
 * 選択の列の選択肢を保存済みの表から作る。W4a の検査で拒まれる列（タグ・slot・
 * 機器の slot のセルがある、選べる行のセルに文字がある）は理由付きで選べない。
 */
export function tableBatchColumnOptions(
  shape: TableShape,
): TableBatchColumnOption[] {
  const selectable = tableSelectableRows(shape);
  return shape.columns.map((_, column) => {
    const cells = shape.cells.map((row) => row[column]);
    const label = `${column + 1}列目`;
    if (
      cells.some(
        (cell) => cell?.binding || cell?.slotBinding || cell?.equipmentSlot,
      )
    )
      return { column, label, reason: "タグ・slotのセルがあります" };
    if (cells.some((cell, row) => selectable[row] && cell && cell.text !== ""))
      return { column, label, reason: "機器の行のセルに文字があります" };
    return { column, label };
  });
}

/** 一括のボタンの slot の候補（見出しと、ボタンの番号ごとの見出し）。 */
export interface TableBatchSlotOption {
  slotName: string;
  label: string;
  /** ボタンの番号ごとの見出し（種別ごとに違えば「／」で並べる）。 */
  buttons: string[];
}

/**
 * slot の候補: 選べる行の機器の種別の slot のうち `write.buttons` を持つもの
 * （行ごとに種別が違えば和集合）。保存時に種別と照合しない W4a の分担を守り、
 * 候補にない保存済みの slot も欄では残す（`TableBatchFields`）。
 */
export function tableBatchSlotOptions(
  shape: TableShape,
  project: Pick<Project, "equipment" | "equipmentTypes"> | undefined,
): TableBatchSlotOption[] {
  const typeIds = new Set<string>();
  for (const row of shape.cells)
    for (const cell of row) {
      const id = cell.equipmentSlot?.equipmentId;
      const typeId = project?.equipment?.find((item) => item.id === id)?.typeId;
      if (typeId) typeIds.add(typeId);
    }
  const options = new Map<string, { label: string; buttons: Set<string>[] }>();
  for (const type of project?.equipmentTypes ?? []) {
    if (!typeIds.has(type.id)) continue;
    for (const slot of type.slots) {
      const buttons = slot.write?.buttons;
      if (!buttons?.length) continue;
      const option = options.get(slot.name) ?? {
        label: slot.label ?? slot.name,
        buttons: [],
      };
      buttons.slice(0, MAX_TABLE_ACTION_BUTTONS).forEach((button, index) => {
        (option.buttons[index] ??= new Set()).add(button.label);
      });
      options.set(slot.name, option);
    }
  }
  return [...options].map(([slotName, option]) => ({
    slotName,
    label:
      option.label === slotName ? slotName : `${option.label}（${slotName}）`,
    buttons: option.buttons.map((labels) => [...labels].join("／")),
  }));
}
