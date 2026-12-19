import type { EditCommand } from "../../editor";
import { contrastRatio } from "../../canvas-colors";
import {
  isAreaShape,
  type ScreenObject,
  type ShapeLabel,
  type TextBoolDisplay,
  type TextStateDisplay,
} from "../../project";
import { boolColorSwatches } from "../../shape-label";
import {
  DEFAULT_BOOL_DISPLAY,
  blinkFieldValues,
  parseBoolDisplay,
} from "./bool-display";
import {
  STATE_DISPLAY_FIELD,
  parseStateDisplayDraft,
  stateDisplayDraft,
} from "./state-display";

// 図形の中の文字の「文字の状態表示」（#598 S4）。タグ（`label.binding`）と、真偽か状態の
// どちらか 1 つの表示を、1 つの update（1 履歴）で `label` ごと置く。タグを外す・「使わない」
// を選ぶと、タグと表示を一緒に外す。

export type ShapeLabelDisplayMode = "none" | "bool" | "state";
export const SHAPE_LABEL_DISPLAY_MODES: {
  value: ShapeLabelDisplayMode;
  label: string;
}[] = [
  { value: "none", label: "使わない" },
  { value: "bool", label: "真偽で文言と色" },
  { value: "state", label: "状態で文言と色" },
];

/** コントラスト比の下限（WCAG の通常の文字。これ未満は注記を出すだけで保存は拒否しない）。 */
export const LABEL_MIN_CONTRAST = 4.5;
const MAX_EXTERNAL_NAME = 1024;

export interface ShapeLabelDisplayInput {
  data: Pick<FormData, "get">;
  objectId?: string;
  targetKey?: string;
}
export interface ShapeLabelDisplayContext {
  generation: number;
  screenId: string;
  definition: boolean;
  selected: ScreenObject | undefined;
}

/** 保存の値から今の表示の選択。 */
export function shapeLabelDisplayMode(
  label: ShapeLabel | undefined,
): ShapeLabelDisplayMode {
  if (label?.stateDisplay) return "state";
  if (label?.boolDisplay) return "bool";
  return "none";
}

/** 図形のタグ（#343 の `binding`）。「図形と同じタグ」の写し元。 */
export function shapeBindingName(object: ScreenObject): string {
  const shape = object.shape;
  return isAreaShape(shape) ? (shape.binding?.externalName ?? "") : "";
}

/** フォームの基準値（drafts.track に渡す）。表示が無い間は既定の真偽の表示・空の表。 */
export function shapeLabelDisplayValues(
  object: ScreenObject,
  translationLocale: "ja" | "en" = "en",
): Record<string, string> {
  const label = isAreaShape(object.shape) ? object.shape.label : undefined;
  const bool: TextBoolDisplay = label?.boolDisplay ?? DEFAULT_BOOL_DISPLAY;
  return {
    externalName: label?.binding?.externalName ?? "",
    displayMode: shapeLabelDisplayMode(label),
    [`trueTranslation_${translationLocale}`]:
      bool.true.textTranslations?.[translationLocale] ?? "",
    [`falseTranslation_${translationLocale}`]:
      bool.false.textTranslations?.[translationLocale] ?? "",
    trueText: bool.true.text,
    trueColor: bool.true.color,
    falseText: bool.false.text,
    falseColor: bool.false.color,
    ...blinkFieldValues("true", bool.true),
    ...blinkFieldValues("false", bool.false),
    unknownColor: bool.unknownColor,
    [STATE_DISPLAY_FIELD]: stateDisplayDraft(label?.stateDisplay),
  };
}

/** 取得不能の色が真・偽の色と同じなら拒否の理由（保存の検査と同じ規則。大文字小文字を区別しない）。 */
export function boolUnknownColorProblem(
  display: TextBoolDisplay,
): string | undefined {
  const unknown = display.unknownColor.toLowerCase();
  return [display.true, display.false].some(
    (row) => row.color.toLowerCase() === unknown,
  )
    ? "取得不能の色は真・偽の色と別の色にしてください"
    : undefined;
}

/** フォームの欄の値から作った表示の見本の元（読めない間は undefined）。 */
export function readLabelDisplay(
  data: Pick<FormData, "get">,
  fallback?: TextBoolDisplay,
): { bool: TextBoolDisplay } | { state: TextStateDisplay } | undefined {
  const mode = String(data.get("displayMode") ?? "");
  try {
    if (mode === "bool") {
      const bool = parseBoolDisplay(
        {
          get: (key) => (key === "boolDisplayMode" ? "enabled" : data.get(key)),
        },
        undefined,
        fallback,
      );
      return bool ? { bool } : undefined;
    }
    if (mode === "state")
      return {
        state: parseStateDisplayDraft(
          String(data.get(STATE_DISPLAY_FIELD) ?? ""),
        ),
      };
  } catch {
    return undefined;
  }
  return undefined;
}

export interface LabelContrastNote {
  /** 文字色の行（例: 真・状態の行 2・該当なし・取得不能）。 */
  row: string;
  textColor: string;
  /** 重ねた塗り（例: 塗り・偽・取得不能）。 */
  fill: string;
  fillColor: string;
  ratio: number;
  low: boolean;
}

const COLOR = /^#[0-9a-fA-F]{6}$/;
const channels = (hex: string) =>
  [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16));
/** `front` を不透明度 `alpha` で `back` に重ねた色（hex）。 */
function over(front: string, alpha: number, back: string): string {
  const b = channels(back);
  return `#${channels(front)
    .map((c, i) =>
      Math.round(c * alpha + b[i] * (1 - alpha))
        .toString(16)
        .padStart(2, "0"),
    )
    .join("")}`;
}

/** 図形の塗りとして見せる色の一覧。#343 の真・偽・取得不能の塗りがあればそのすべて、無ければ今の塗り。 */
function fillSwatches(
  object: ScreenObject,
  background: string,
): { label: string; color: string; alpha: number }[] {
  const shape = object.shape;
  if (!isAreaShape(shape)) return [];
  const fill = shape.paint.fill;
  const alpha = fill.paint.type === "solid" ? fill.paint.alpha : 1;
  if (shape.boolColor)
    return boolColorSwatches(shape.boolColor, alpha).map((s) => ({
      label: s.label,
      color: s.color,
      alpha: s.alpha,
    }));
  if (fill.enabled && fill.paint.type === "solid")
    return [{ label: "塗り", color: fill.paint.color, alpha }];
  return [{ label: "背景", color: background, alpha: 1 }];
}

/** 表示の各行の文字色（点滅の 2 つめの色を含む）。 */
function textRows(
  display: { bool: TextBoolDisplay } | { state: TextStateDisplay },
): { row: string; color: string }[] {
  const rows: { row: string; color: string }[] = [];
  const add = (row: string, label: { color: string; blinkColor?: string }) => {
    rows.push({ row, color: label.color });
    if (label.blinkColor)
      rows.push({ row: `${row}（点滅）`, color: label.blinkColor });
  };
  if ("bool" in display) {
    add("真", display.bool.true);
    add("偽", display.bool.false);
    rows.push({ row: "取得不能", color: display.bool.unknownColor });
  } else {
    display.state.rows.forEach((row, index) => add(`行${index + 1}`, row));
    add("該当なし", display.state.otherwise);
    rows.push({ row: "取得不能", color: display.state.unknownColor });
  }
  return rows;
}

/**
 * 各行の文字色を図形の塗りの色の上に置いたときのコントラスト比（見本と注記用）。
 * Renderer は塗りと文字を 1 つのグループに描いてから配置の不透明度を 1 度だけ掛ける。
 * そのため、塗りの画素は塗りの α×不透明度で、文字の画素（グループ内では不透明）は
 * 不透明度で、それぞれ背景へ 1 度だけ重ねて比べる。
 */
export function labelContrastNotes(
  object: ScreenObject,
  display: { bool: TextBoolDisplay } | { state: TextStateDisplay },
  background: string,
): LabelContrastNote[] {
  const opacity = object.opacity ?? 1;
  const fills = fillSwatches(object, background).filter((s) =>
    COLOR.test(s.color),
  );
  const notes: LabelContrastNote[] = [];
  for (const text of textRows(display)) {
    if (!COLOR.test(text.color)) continue;
    for (const fill of fills) {
      const seenFill = over(fill.color, fill.alpha * opacity, background);
      const seenText = over(text.color, opacity, background);
      const ratio = contrastRatio(seenText, seenFill);
      notes.push({
        row: text.row,
        textColor: text.color,
        fill: fill.label,
        fillColor: seenFill,
        ratio,
        low: ratio < LABEL_MIN_CONTRAST,
      });
    }
  }
  return notes;
}

/** 文字のフォームの label から表示を除いたもの。 */
function withoutDisplay(label: ShapeLabel): ShapeLabel {
  const { binding: _b, boolDisplay: _o, stateDisplay: _s, ...rest } = label;
  void _b;
  void _o;
  void _s;
  return rest;
}

/** 図形の中の文字の状態表示。適用で 1 履歴（`label` を丸ごと置く）。 */
export function shapeLabelDisplayCommand(
  input: ShapeLabelDisplayInput,
  context: ShapeLabelDisplayContext,
): EditCommand {
  const selected = context.selected;
  if (
    !selected ||
    input.targetKey !==
      `${context.generation}:${context.screenId}:${context.definition}` ||
    selected.id !== input.objectId ||
    context.definition ||
    !isAreaShape(selected.shape)
  )
    throw new Error(
      "文字の状態表示の適用先が変更されています。選択し直してください。",
    );
  const saved = selected.shape.label;
  if (!saved)
    throw new Error("先に図形の文言を入れてから状態表示を設定してください。");
  const mode = String(input.data.get("displayMode") ?? "");
  if (mode !== "none" && mode !== "bool" && mode !== "state")
    throw new Error("表示を選択してください。");
  const externalName = String(input.data.get("externalName") ?? "").trim();
  const update = (label: ShapeLabel): EditCommand => ({
    type: "update",
    screenId: context.screenId,
    objectId: selected.id,
    patch: { label },
  });
  // 「使わない」またはタグを空にすると、タグと表示を一緒に外す。
  if (mode === "none" || !externalName) return update(withoutDisplay(saved));
  if (externalName.length > MAX_EXTERNAL_NAME)
    throw new Error(
      `タグ（外部名）は${MAX_EXTERNAL_NAME}文字以内にしてください。`,
    );
  const base = withoutDisplay(saved);
  if (mode === "state")
    return update({
      ...base,
      binding: { externalName },
      stateDisplay: parseStateDisplayDraft(
        String(input.data.get(STATE_DISPLAY_FIELD) ?? ""),
      ),
    });
  const boolDisplay = parseBoolDisplay(
    {
      get: (key) =>
        key === "boolDisplayMode" ? "enabled" : input.data.get(key),
    },
    undefined,
    saved.boolDisplay,
  );
  const same = boolDisplay && boolUnknownColorProblem(boolDisplay);
  if (same) throw new Error(`${same}。`);
  return update({
    ...base,
    binding: { externalName },
    ...(boolDisplay ? { boolDisplay } : {}),
  });
}
