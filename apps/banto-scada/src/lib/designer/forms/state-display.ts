import type { SlotStateLabel } from "../../equipment";
import type { TextStateDisplay } from "../../project";
import {
  NONE_COLOR,
  STATE_ROW_LIMIT,
  labelProblem,
  stateRowProblem,
} from "../../slot-display-edit";

// 状態の表（#598 D6）の欄の下書き。共有の部品 `StateDisplayFields.svelte` が
// hidden の入力 1 つ（JSON）に持ち、フォームの下書き（drafts.track）はその文字列を
// 保存値と比べる。画面直下の Text（S2）と図形の中の文字（S4）で使い回す。

/** 状態の表の欄の hidden の項目名の既定。 */
export const STATE_DISPLAY_FIELD = "stateDisplay";
/** 状態の表を新しく使うときの取得不能の色（真偽の表示の既定と同じ）。 */
export const DEFAULT_STATE_UNKNOWN_COLOR = "#d97706";
const COLOR = /^#[0-9a-fA-F]{6}$/;

export function emptyTextStateDisplay(): TextStateDisplay {
  return {
    source: "value",
    rows: [],
    otherwise: { text: "", color: NONE_COLOR },
    unknownColor: DEFAULT_STATE_UNKNOWN_COLOR,
  };
}

/** 項目の順を決めて写す（同じ内容は同じ JSON になり、戻すと未適用が消える）。 */
function label(value: Partial<SlotStateLabel> | undefined): SlotStateLabel {
  return {
    text: typeof value?.text === "string" ? value.text : "",
    ...(value?.textTranslations
      ? { textTranslations: value.textTranslations }
      : {}),
    color: typeof value?.color === "string" ? value.color : "",
    ...(value?.blink === true ? { blink: true as const } : {}),
    ...(value?.blink === true && typeof value.blinkColor === "string"
      ? { blinkColor: value.blinkColor }
      : {}),
  };
}

function normalize(value: Partial<TextStateDisplay>): TextStateDisplay {
  return {
    source: value.source === "bits" ? "bits" : "value",
    rows: (Array.isArray(value.rows) ? value.rows : []).map((row) => ({
      // 入力途中の整数でない値は NaN（JSON では null）で持つ。
      match:
        typeof row?.match === "number" && Number.isFinite(row.match)
          ? row.match
          : Number.NaN,
      ...label(row),
    })),
    otherwise: label(value.otherwise),
    unknownColor:
      typeof value.unknownColor === "string" ? value.unknownColor : "",
  };
}

/** 下書きの文字列（保存値、無ければ空の表）。 */
export function stateDisplayDraft(display?: TextStateDisplay | null): string {
  return JSON.stringify(normalize(display ?? emptyTextStateDisplay()));
}

/** 下書きの文字列を読む。読めない文字列は空の表。 */
export function readStateDisplayDraft(text: string): TextStateDisplay {
  try {
    const value = JSON.parse(text);
    if (value && typeof value === "object") return normalize(value);
  } catch {
    // 下の空の表へ。
  }
  return emptyTextStateDisplay();
}

/**
 * 取得不能の色が状態の行・該当なしの色と同じなら拒否の理由（大文字小文字を区別しない。
 * 保存の検査 `validateScreenTextDisplays` と同じ規則）。
 */
export function stateUnknownColorProblem(
  display: TextStateDisplay,
): string | undefined {
  const unknown = display.unknownColor.toLowerCase();
  return [...display.rows, display.otherwise].some(
    (row) => row.color.toLowerCase() === unknown,
  )
    ? "取得不能の色は状態の行・該当なしの色と別の色にしてください"
    : undefined;
}

/** 下書きを検査して保存の形にする。問題があれば行の番号を付けて投げる。 */
export function parseStateDisplayDraft(text: string): TextStateDisplay {
  const display = readStateDisplayDraft(text);
  if (display.rows.length > STATE_ROW_LIMIT)
    throw new Error(`状態の行は${STATE_ROW_LIMIT}件以下にしてください。`);
  for (let index = 0; index < display.rows.length; index++) {
    const problem = stateRowProblem(display, index);
    if (problem) throw new Error(`状態の行${index + 1}: ${problem}。`);
  }
  const otherwise = labelProblem(display.otherwise);
  if (otherwise) throw new Error(`該当なし: ${otherwise}。`);
  if (!COLOR.test(display.unknownColor))
    throw new Error("取得不能の色は #RRGGBB で指定してください。");
  const same = stateUnknownColorProblem(display);
  if (same) throw new Error(`${same}。`);
  return display;
}
