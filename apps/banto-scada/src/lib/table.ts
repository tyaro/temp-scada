import type {
  NumericFormat,
  StateTextColors,
  TableCell,
  TableShape,
  TagBinding,
  TextBoolDisplay,
} from "./project";
import {
  MAX_FORMAT_DECIMALS,
  MAX_UNIT_LENGTH,
} from "./designer/forms/numeric-format";

/** 表の大きさの上限（schema と Rust の検査と同じ値）。 */
export const TABLE_LIMITS = {
  rows: 100,
  columns: 32,
  cellText: 256,
  weight: 1000,
  borderWidth: 32,
  externalName: 1024,
} as const;

const COLOR = /^#[0-9a-fA-F]{6}$/;
/** C0/C1 の制御文字と行・段落の区切り（schema の単位と同じ）。 */
function hasControl(text: string) {
  return [...text].some((char) => {
    const code = char.codePointAt(0)!;
    return (
      code < 0x20 ||
      (code >= 0x7f && code <= 0x9f) ||
      code === 0x2028 ||
      code === 0x2029
    );
  });
}
/** schema の maxLength・Rust と同じく、文字数は Unicode のコードポイントで数える。 */
const codePoints = (text: string) => [...text].length;
const CELL_TEXT = /^[^\t\n\r]*$/;

/**
 * 行・列の数と、cells の行列の形が一致すること（schema では表せない）。
 * 列幅・行の高さは比で、表の枠の幅・高さを比で分ける。
 */
export function validateTableShape(shape: TableShape, inSymbol = false) {
  const { rows, columns, cells } = shape;
  if (rows.length < 1 || rows.length > TABLE_LIMITS.rows)
    throw new Error(`表の行は1〜${TABLE_LIMITS.rows}行にしてください`);
  if (columns.length < 1 || columns.length > TABLE_LIMITS.columns)
    throw new Error(`表の列は1〜${TABLE_LIMITS.columns}列にしてください`);
  for (const weight of [...rows, ...columns])
    if (!Number.isFinite(weight) || weight <= 0 || weight > TABLE_LIMITS.weight)
      throw new Error(
        `表の列幅・行の高さは0より大きく${TABLE_LIMITS.weight}以下の比にしてください`,
      );
  if (
    cells.length !== rows.length ||
    cells.some((row) => row.length !== columns.length)
  )
    throw new Error("表のセルの数を行と列の数に合わせてください");
  for (const row of cells)
    for (const cell of row) {
      if (
        typeof cell.text !== "string" ||
        !CELL_TEXT.test(cell.text) ||
        codePoints(cell.text) > TABLE_LIMITS.cellText
      )
        throw new Error(
          `表のセルの文字は改行・タブを含まない${TABLE_LIMITS.cellText}文字以内にしてください`,
        );
      if (
        (cell.fill !== undefined && !COLOR.test(cell.fill)) ||
        (cell.color !== undefined && !COLOR.test(cell.color))
      )
        throw new Error("表のセルの色は #rrggbb で指定してください");
      if (cell.binding !== undefined) {
        if (!/\S/.test(cell.binding.externalName))
          throw new Error("表のセルのタグの外部名を入れてください");
        if (!CELL_TEXT.test(cell.binding.externalName))
          throw new Error("表のセルのタグの外部名にタブ・改行は使えません");
      }
      if (cell.binding !== undefined && cell.slotBinding !== undefined)
        throw new Error("表のセルにタグとslotを同時には結合できません");
      if (
        cell.equipmentSlot !== undefined &&
        (cell.binding !== undefined ||
          cell.slotBinding !== undefined ||
          cell.boolDisplay !== undefined)
      )
        throw new Error(
          "表のセルの機器のslotはタグ・slot・bool表示と同時に持てません",
        );
      const slotCell =
        cell.slotBinding !== undefined || cell.equipmentSlot !== undefined;
      if (cell.format !== undefined && cell.binding === undefined && !slotCell)
        throw new Error(
          "表のセルの書式はタグかslotのあるセルだけに付けられます",
        );
      if (cell.press !== undefined && !slotCell)
        throw new Error("押すと書く指定はslotのあるセルだけに付けられます");
      if (cell.stateColors !== undefined && !slotCell)
        throw new Error(
          "表のセルの取得不能の色はslotのあるセルだけに付けられます",
        );
      if (
        cell.boolDisplay !== undefined &&
        (cell.binding === undefined || cell.format !== undefined)
      )
        throw new Error(
          "表のセルのbool表示はタグのあるセルだけに付けられ、書式と同時に持てません",
        );
      if (
        cell.stateTarget !== undefined &&
        cell.boolDisplay === undefined &&
        cell.stateColors === undefined
      )
        throw new Error(
          "状態の色の使い先はbool表示か状態の色のあるセルだけに付けられます",
        );
    }
  validateTableSelect(shape, inSymbol);
}

/**
 * 行の選択と一括の操作（#312 W4a、screen-write-entry §6）。選択の列のセルは値の
 * 出どころを持たず、選べる行（`equipmentSlot` のセルのある行）では文字も持たない。
 * 1 行の機器は 1 つ。`actions` の slot・ボタンが行の機器の種別にあるかは保存時に
 * 見ず host が行ごとに確かめる。Rust の `validate_table_select` と同じ順と文言。
 */
export function validateTableSelect(shape: TableShape, inSymbol: boolean) {
  const { select } = shape;
  if (!select) return;
  if (inSymbol)
    throw new Error("表の行の選択と一括の操作は画面直下の表だけに設定できます");
  if (select.column >= shape.columns.length)
    throw new Error("表の選択の列が表の外です");
  let selectable = false;
  for (const row of shape.cells) {
    const equipment = row.flatMap((cell) =>
      cell.equipmentSlot ? [cell.equipmentSlot.equipmentId] : [],
    );
    if (equipment.some((id) => id !== equipment[0]))
      throw new Error("表の選択の行に複数の機器があります");
    const cell = row[select.column];
    if (!cell) continue;
    if (cell.binding || cell.slotBinding || cell.equipmentSlot)
      throw new Error("表の選択の列のセルにはタグ・slotを持てません");
    if (equipment.length) {
      selectable = true;
      if (cell.text !== "")
        throw new Error("表の選べる行の選択の列のセルは文字を空にしてください");
    }
  }
  if (!selectable)
    throw new Error("表に選べる行（機器のslotのセルのある行）がありません");
}

/** 比 `weights` で `length` を分けたときの各区切りの位置（先頭0・末尾length）。 */
export function tableEdges(weights: readonly number[], length: number) {
  const total = weights.reduce((sum, weight) => sum + weight, 0);
  const edges = [0];
  let acc = 0;
  for (const weight of weights) {
    acc += weight;
    edges.push((acc / total) * length);
  }
  edges[edges.length - 1] = length;
  return edges;
}

export interface TableCellBox {
  row: number;
  column: number;
  x: number;
  y: number;
  width: number;
  height: number;
  cell: TableCell;
}

/** 一括のボタンの帯の上の余白（#312 W4b）。 */
export const TABLE_ACTION_GAP = 6;

/**
 * 一括のボタンの帯の高さ（#312 W4b、screen-write-entry §6）。ボタンは配置の
 * 矩形の中の下端に描き、表の格子はその上の残りに描く（当たり・選択の枠・吸着を
 * 配置の矩形のままにする）。文字サイズの 2 倍と余白で、配置の高さの半分まで。
 */
export function tableActionBand(shape: TableShape, height: number) {
  if (!shape.actions?.length) return 0;
  return Math.min(
    Math.max(0, height) / 2,
    shape.style.fontSize * 2 + TABLE_ACTION_GAP,
  );
}

/** 格子（セル）を描く高さ（配置の高さから一括のボタンの帯を除いたもの）。 */
export function tableGridHeight(shape: TableShape, height: number) {
  return height - tableActionBand(shape, height);
}

/**
 * 選べる行（`equipmentSlot` のセルのある行）。選択の列を持つ表でだけ意味を持つ
 * （#312 W4a の検査と同じ判定）。
 */
export function tableSelectableRows(shape: TableShape): boolean[] {
  return shape.cells.map((row) =>
    row.some((cell) => cell.equipmentSlot !== undefined),
  );
}

export interface TableActionBox {
  index: number;
  label: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 一括のボタンの位置（ローカル座標、帯の中に左から等分に並べる）。 */
export function tableActionBoxes(
  shape: TableShape,
  width: number,
  height: number,
): TableActionBox[] {
  const actions = shape.actions ?? [];
  const band = tableActionBand(shape, height);
  if (!actions.length || band <= TABLE_ACTION_GAP) return [];
  const gap = TABLE_ACTION_GAP;
  const each = Math.max(
    0,
    (width - gap * (actions.length - 1)) / actions.length,
  );
  return actions.map((action, index) => ({
    index,
    label: action.label,
    x: index * (each + gap),
    y: height - band + gap,
    width: each,
    height: band - gap,
  }));
}

/** 一括のボタンの見出しの左右の余白の合計（px）。 */
const ACTION_LABEL_PADDING = 8;

/** 見出しの描画幅の推定（全角は文字サイズ×1、半角は×0.6）。 */
export function estimateLabelWidth(label: string, fontSize: number): number {
  let width = 0;
  for (const char of label)
    width += (char.charCodeAt(0) < 0x100 ? 0.6 : 1) * fontSize;
  return width;
}

/**
 * 見出しの全文がボタンに収まらない一括のボタンの番号（W4b レビュー）。
 * ボタンは帯を等分するので、幅の狭い表では見出しが切れる。推定による警告用。
 */
export function tableActionOverflows(
  labels: string[],
  width: number,
  fontSize: number,
): number[] {
  if (!labels.length || !(width > 0) || !(fontSize > 0)) return [];
  const each = Math.max(
    0,
    (width - TABLE_ACTION_GAP * (labels.length - 1)) / labels.length,
  );
  return labels.flatMap((label, index) =>
    estimateLabelWidth(label, fontSize) + ACTION_LABEL_PADDING > each
      ? [index]
      : [],
  );
}

/** 描画用のセルの位置（ローカル座標）。一括のボタンの帯は除く。 */
export function tableCellBoxes(
  shape: TableShape,
  width: number,
  height: number,
): TableCellBox[] {
  const xs = tableEdges(shape.columns, width);
  const ys = tableEdges(shape.rows, tableGridHeight(shape, height));
  return shape.cells.flatMap((row, r) =>
    row.map((cell, c) => ({
      row: r,
      column: c,
      x: xs[c],
      y: ys[r],
      width: xs[c + 1] - xs[c],
      height: ys[r + 1] - ys[r],
      cell,
    })),
  );
}

function splitLines(text: string): string[] {
  const lines = text.replace(/\r\n?/g, "\n").split("\n");
  // 表計算ソフトからの貼付けは末尾に改行が付く。
  if (lines.length > 1 && lines[lines.length - 1] === "") lines.pop();
  return lines;
}

/**
 * タブ区切り（行は改行）の文字から、セルの文字の行列を作る。
 * 列の数は最も長い行に合わせ、足りないセルは空にする。
 */
export function parseTableText(text: string): string[][] {
  const grid = splitLines(text).map((line) => line.split("\t"));
  const columns = Math.max(...grid.map((row) => row.length));
  if (grid.length > TABLE_LIMITS.rows)
    throw new Error(`表の行は${TABLE_LIMITS.rows}行までです`);
  if (columns > TABLE_LIMITS.columns)
    throw new Error(`表の列は${TABLE_LIMITS.columns}列までです`);
  for (const row of grid)
    for (const cell of row)
      if (codePoints(cell) > TABLE_LIMITS.cellText)
        throw new Error(
          `表のセルの文字は${TABLE_LIMITS.cellText}文字以内にしてください`,
        );
  return grid.map((row) => [
    ...row,
    ...Array<string>(columns - row.length).fill(""),
  ]);
}

/**
 * 文字の表に重ねる行列（タブ区切り）を読む。空のセルは undefined。
 * 文字の表より大きい表は誤り。各セルは既定で trim してから `read` に渡す
 * （`keepSpaces` なら前後の空白を保つ。空白だけのセルは空として扱う）。
 */
function parseTableGrid<T>(
  text: string,
  rows: number,
  columns: number,
  label: string,
  read: (token: string, where: string) => T,
  keepSpaces = false,
): (T | undefined)[][] {
  const lines = text.trim() === "" ? [] : splitLines(text);
  if (lines.length > rows)
    throw new Error(`${label}の行が表の行（${rows}行）より多くなっています`);
  const grid = lines.map((line) => line.split("\t"));
  if (grid.some((row) => row.length > columns))
    throw new Error(`${label}の列が表の列（${columns}列）より多くなっています`);
  return Array.from({ length: rows }, (_, r) =>
    Array.from({ length: columns }, (_, c) => {
      const raw = grid[r]?.[c] ?? "";
      const token = keepSpaces ? raw : raw.trim();
      return raw.trim() === ""
        ? undefined
        : read(token, `${label}の${r + 1}行${c + 1}列「${token}」`);
    }),
  );
}

/**
 * セルの色の行列（タブ区切り）。空のセルは色なし。文字の表より大きい色の表は誤り。
 */
export function parseTableColors(
  text: string,
  rows: number,
  columns: number,
  label: string,
): (string | undefined)[][] {
  return parseTableGrid(text, rows, columns, label, (token, where) => {
    if (!COLOR.test(token))
      throw new Error(`${where}は #rrggbb で書いてください`);
    return token.toLowerCase();
  });
}

/** セルのタグ（外部名）の行列。外部名は trim せずそのまま保つ。空白だけのセルは結合なし。 */
export function parseTableTags(
  text: string,
  rows: number,
  columns: number,
): (TagBinding | undefined)[][] {
  return parseTableGrid(
    text,
    rows,
    columns,
    "セルのタグ",
    (token, where) => {
      if (codePoints(token) > TABLE_LIMITS.externalName)
        throw new Error(
          `${where}は${TABLE_LIMITS.externalName}文字以内にしてください`,
        );
      return { externalName: token };
    },
    true,
  );
}

/**
 * セルの slot 名の行列。空のセルは結合なし。`declared` にない slot 名は誤り。
 */
export function parseTableSlots(
  text: string,
  rows: number,
  columns: number,
  declared: readonly string[],
): ({ slotName: string } | undefined)[][] {
  return parseTableGrid(text, rows, columns, "セルのslot", (token, where) => {
    if (!declared.includes(token))
      throw new Error(`${where}は宣言済みの読取slotではありません`);
    return { slotName: token };
  });
}

/**
 * セルの書式の行列。各セルは「小数桁;単位」。最初の `;` で分け、左が空なら
 * 小数桁なし（0〜6の整数のみ）、右が空なら単位なし。空のセルは書式なし。
 */
export function parseTableFormats(
  text: string,
  rows: number,
  columns: number,
): (NumericFormat | undefined)[][] {
  return parseTableGrid(text, rows, columns, "セルの書式", (token, where) => {
    const at = token.indexOf(";");
    if (at < 0)
      throw new Error(`${where}は「小数桁;単位」の形で書いてください`);
    const decimalsText = token.slice(0, at).trim();
    const unit = token.slice(at + 1).trim();
    const format: NumericFormat = {};
    if (decimalsText !== "") {
      const decimals = /^\d+$/.test(decimalsText) ? Number(decimalsText) : NaN;
      if (!(decimals <= MAX_FORMAT_DECIMALS))
        throw new Error(
          `${where}の小数桁は0〜${MAX_FORMAT_DECIMALS}の整数にしてください`,
        );
      format.decimals = decimals;
    }
    if (unit !== "") {
      if (codePoints(unit) > MAX_UNIT_LENGTH)
        throw new Error(
          `${where}の単位は${MAX_UNIT_LENGTH}文字以内にしてください`,
        );
      if (hasControl(unit))
        throw new Error(`${where}の単位に制御文字は使えません`);
      format.unit = unit;
    }
    return format;
  });
}

/**
 * 列幅・行の高さの比（カンマか空白で区切る）。空欄はすべて1。
 * 数が足りなければ1で補い、多ければ後ろを捨てる（行・列を減らしたとき）。
 */
export function parseTableWeights(
  text: string,
  count: number,
  label: string,
): number[] {
  const tokens = text
    .split(/[\s,、]+/)
    .map((token) => token.trim())
    .filter((token) => token !== "");
  const weights = tokens.map((token) => {
    const value = Number(token);
    if (
      !/^[+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/.test(token) ||
      !Number.isFinite(value) ||
      value <= 0 ||
      value > TABLE_LIMITS.weight
    )
      throw new Error(
        `${label}「${token}」は0より大きく${TABLE_LIMITS.weight}以下の数にしてください`,
      );
    return value;
  });
  return Array.from({ length: count }, (_, i) => weights[i] ?? 1);
}

/** 入力欄用: セルの文字をタブ区切りにする。 */
export function formatTableText(shape: TableShape): string {
  const text = shape.cells
    .map((row) => row.map((cell) => cell.text).join("\t"))
    .join("\n");
  // 1列の表の最後の行が空だと末尾が改行になり、読み込みで貼付けの改行として
  // 捨てられる。改行を1つ足して、行の数を保つ。
  return shape.cells.length > 1 && text.endsWith("\n") ? `${text}\n` : text;
}

/** 入力欄用: セルごとの文字をタブ区切りにし、末尾の空のセル・行を落とす。 */
function formatTableGrid(
  shape: TableShape,
  token: (cell: TableCell) => string,
): string {
  const lines = shape.cells.map((row) => row.map(token).join("\t"));
  while (lines.length > 0 && /^\t*$/.test(lines[lines.length - 1])) lines.pop();
  return lines.map((line) => line.replace(/\t+$/, "")).join("\n");
}

/** 入力欄用: セルの色をタブ区切りにする。色が1つもなければ空。 */
export function formatTableColors(
  shape: TableShape,
  key: "fill" | "color",
): string {
  return formatTableGrid(shape, (cell) => cell[key] ?? "");
}

/** 入力欄用: セルのタグ（外部名）をタブ区切りにする。 */
export function formatTableTags(shape: TableShape): string {
  return formatTableGrid(shape, (cell) => cell.binding?.externalName ?? "");
}

/** 入力欄用: セルの slot 名をタブ区切りにする。 */
export function formatTableSlots(shape: TableShape): string {
  return formatTableGrid(shape, (cell) => cell.slotBinding?.slotName ?? "");
}

/** 入力欄用: セルの取得不能の色（状態の色に従うセル）をタブ区切りにする。 */
export function formatTableUnknownColors(shape: TableShape): string {
  return formatTableGrid(shape, (cell) => cell.stateColors?.unknownColor ?? "");
}

/** 入力欄用: セルの書式を「小数桁;単位」でタブ区切りにする。 */
export function formatTableFormats(shape: TableShape): string {
  return formatTableGrid(shape, (cell) =>
    cell.format === undefined
      ? ""
      : `${cell.format.decimals ?? ""};${cell.format.unit ?? ""}`,
  );
}

export function formatTableWeights(weights: readonly number[]): string {
  return weights.every((weight) => weight === 1) ? "" : weights.join(", ");
}

/** Symbol 定義内の表のセルの slot と取得不能の色の行列。 */
export interface TableSlotGrids {
  slots: ({ slotName: string } | undefined)[][];
  unknownColors: (string | undefined)[][];
  /** slot が bool か state なら true（取得不能の色を書けるセル）。 */
  isStateSlot: (slotName: string) => boolean;
}

/** Inspector の「セルの状態表示」で編集した、1 セルの bool の表示と状態の色の使い先。 */
export interface TableCellState {
  boolDisplay?: TextBoolDisplay;
  stateTarget?: "text" | "fill";
  /** 押すとその場で書く（#312 W1a・W3a。slot か機器の slot のセルだけ）。 */
  press?: "write";
  /** 画面の表のセルが表す機器の slot（#312 W3a。タグとは同時に持てない）。 */
  equipmentSlot?: { equipmentId: string; slotName: string };
  /**
   * 機器の slot のセルの保存済みの状態の色。Inspector では作らず、同じ機器・slot
   * のままなら保つ（`parseTableCellStates` が機器・slot を替えたら外す）。
   */
  stateColors?: StateTextColors;
}

/**
 * 文字・色・タグ・書式（Symbol 定義では slot・取得不能の色）・状態表示の行列から
 * cells を組み立てる（値のない key は保存しない）。タグも slot もないセルの書式、
 * bool・state 以外の slot のセルの取得不能の色、bool の表示と書式の両方を持つ
 * セルは誤り。タグを外したセルの bool の表示、bool の表示も取得不能の色もない
 * セルの状態の色の使い先は同じ適用で外す。
 */
export function buildTableCells(
  texts: string[][],
  fills: (string | undefined)[][],
  colors: (string | undefined)[][],
  tags: (TagBinding | undefined)[][] = [],
  formats: (NumericFormat | undefined)[][] = [],
  slotGrids?: TableSlotGrids,
  states: (TableCellState | undefined)[][] = [],
): TableCell[][] {
  return texts.map((row, r) =>
    row.map((text, c) => {
      const binding = tags[r]?.[c];
      const slotBinding = slotGrids?.slots[r]?.[c];
      const unknownColor = slotGrids?.unknownColors[r]?.[c];
      const format = formats[r]?.[c];
      const where = `${r + 1}行${c + 1}列`;
      const state = states[r]?.[c];
      // bool の表示は画面の表のタグのあるセルだけ（Symbol 定義では持たない）。
      const boolDisplay =
        !slotGrids && binding ? state?.boolDisplay : undefined;
      // 機器の slot は画面の表のセルだけ（#312 W3a）。
      const equipmentSlot = !slotGrids ? state?.equipmentSlot : undefined;
      const savedStateColors = equipmentSlot ? state?.stateColors : undefined;
      const stateTarget =
        boolDisplay || unknownColor || savedStateColors
          ? state?.stateTarget
          : undefined;
      if (binding && equipmentSlot)
        throw new Error(
          `セルのタグの${where}は機器のslotを割り当てたセルです。タグか機器のslotのどちらかを外してください`,
        );
      if (boolDisplay && format && Object.keys(format).length)
        throw new Error(
          `セルの書式の${where}はbool の表示を使うセルです。書式を消すか、bool の表示を使わないにしてください`,
        );
      if (format && !binding && !slotBinding && !equipmentSlot)
        throw new Error(
          slotGrids
            ? `セルの書式の${where}はslotのないセルです。書式はslotのあるセルだけに付けてください`
            : `セルの書式の${where}はタグも機器のslotもないセルです。書式はタグか機器のslotのあるセルだけに付けてください`,
        );
      if (
        unknownColor &&
        !(slotBinding && slotGrids?.isStateSlot(slotBinding.slotName))
      )
        throw new Error(
          `セルの取得不能の色の${where}はboolかstateのslotのセルではありません`,
        );
      return {
        text,
        ...(fills[r]?.[c] ? { fill: fills[r][c] } : {}),
        ...(colors[r]?.[c] ? { color: colors[r][c] } : {}),
        ...(binding ? { binding } : {}),
        ...(slotBinding ? { slotBinding } : {}),
        ...(equipmentSlot ? { equipmentSlot: { ...equipmentSlot } } : {}),
        ...(unknownColor
          ? { stateColors: { unknownColor } }
          : savedStateColors
            ? { stateColors: { ...savedStateColors } }
            : {}),
        ...(format && Object.keys(format).length ? { format } : {}),
        ...(boolDisplay ? { boolDisplay } : {}),
        ...(stateTarget ? { stateTarget } : {}),
        ...((slotBinding || equipmentSlot) && state?.press
          ? { press: state.press }
          : {}),
      };
    }),
  );
}

/**
 * タブ区切りの入力欄の文字から、1 セル（r 行 c 列、0 始まり）の値を消す。
 * bool の表示を使うにしたセルの書式を消すのに使う。末尾の空のセル・行は落とす。
 */
export function clearTableGridCell(text: string, r: number, c: number): string {
  const lines = text.split(/\r?\n/).map((line) => line.split("\t"));
  if (lines[r]?.[c] === undefined || lines[r][c] === "") return text;
  lines[r][c] = "";
  const joined = lines.map((cells) => cells.join("\t").replace(/\t+$/, ""));
  while (joined.length > 0 && joined[joined.length - 1] === "") joined.pop();
  return joined.join("\n");
}

/** 表のセルが結合した slot 名（行優先の順、重複を含む）。 */
export function tableCellSlotNames(shape: TableShape): string[] {
  return shape.cells.flatMap((row) =>
    row.flatMap((cell) =>
      cell.slotBinding ? [cell.slotBinding.slotName] : [],
    ),
  );
}

/** 表の結合したセルのタグ（行優先の順）。 */
export function tableCellBindings(shape: TableShape): TagBinding[] {
  return shape.cells.flatMap((row) =>
    row.flatMap((cell) => (cell.binding ? [cell.binding] : [])),
  );
}
