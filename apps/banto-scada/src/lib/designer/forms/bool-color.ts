import type { EditCommand } from "../../editor";
import {
  isAreaShape,
  type BoolColor,
  type BoolColorState,
  type ScreenObject,
} from "../../project";
import { supportsStateColor } from "../../state-color";
import { blinkMode, DEFAULT_BLINK_COLOR } from "../../slot-display-edit";

/** 真・取得不能の既定の色（`boolDisplay` の既定と揃える。#343）。 */
export const BOOL_COLOR_TRUE = "#16a34a";
export const BOOL_COLOR_UNKNOWN = "#d97706";
/** 偽の色の既定が取得不能の既定と重なるときの代わり（保存の検査で同じ色を拒否するため）。 */
const BOOL_COLOR_FALSE_FALLBACK = "#64748b";

export interface BoolColorInput {
  data: Pick<FormData, "get">;
  objectId?: string;
  targetKey?: string;
}
export interface BoolColorContext {
  generation: number;
  screenId: string;
  definition: boolean;
  selected: ScreenObject | undefined;
}

const COLOR = /^#[0-9a-fA-F]{6}$/;
const MAX_EXTERNAL_NAME = 1024;

/** タグの色を持てる図形（画面直下の矩形・楕円・多角形・線）。 */
export function supportsBoolColorShape(object: ScreenObject): boolean {
  return isAreaShape(object.shape) || object.shape.type === "polyline";
}

/** 今の塗り（線は線の色）。偽の色の既定にする。 */
function baseColor(object: ScreenObject): string {
  const shape = object.shape;
  if (isAreaShape(shape) && shape.paint.fill.paint.type === "solid")
    return shape.paint.fill.paint.color.toLowerCase();
  // 線の色は配置の fill（無ければ描画と同じ黒）。
  return (
    shape.type === "polyline"
      ? (object.fill ?? "#000000")
      : BOOL_COLOR_FALSE_FALLBACK
  ).toLowerCase();
}

/** 保存済みの色か、まだ無ければ既定の色（偽は今の塗り・線の色）。 */
export function boolColorOrDefault(object: ScreenObject): BoolColor {
  const shape = object.shape;
  if ("boolColor" in shape && shape.boolColor) return shape.boolColor;
  let off = baseColor(object);
  if (off === BOOL_COLOR_UNKNOWN || off === BOOL_COLOR_TRUE)
    off = BOOL_COLOR_FALSE_FALLBACK;
  return {
    true: { color: BOOL_COLOR_TRUE },
    false: { color: off },
    unknownColor: BOOL_COLOR_UNKNOWN,
  };
}

/** フォームの基準値（drafts.track に渡す）。 */
export function boolColorFormValues(
  object: ScreenObject,
): Record<string, string> {
  const shape = object.shape;
  const colors = boolColorOrDefault(object);
  const row = (key: "true" | "false", state: BoolColorState) => ({
    [`${key}Color`]: state.color.toLowerCase(),
    [`${key}Blink`]: blinkMode({ text: "", ...state }),
    [`${key}BlinkColor`]: (
      state.blinkColor ?? DEFAULT_BLINK_COLOR
    ).toLowerCase(),
  });
  return {
    boolDisplayMode:
      "boolColor" in shape && shape.boolColor ? "enabled" : "disabled",
    externalName:
      "binding" in shape && shape.binding ? shape.binding.externalName : "",
    ...row("true", colors.true),
    ...row("false", colors.false),
    unknownColor: colors.unknownColor.toLowerCase(),
  };
}

function state(
  data: Pick<FormData, "get">,
  key: "true" | "false",
  name: string,
): BoolColorState {
  const color = String(data.get(`${key}Color`) ?? "");
  if (!COLOR.test(color))
    throw new Error(`${name}の色は #RRGGBB で指定してください。`);
  const mode = String(data.get(`${key}Blink`) ?? "none");
  if (mode === "none") return { color };
  if (mode === "fade") return { color, blink: true };
  if (mode !== "color") throw new Error(`${name}の点滅を選択してください。`);
  const blinkColor = String(data.get(`${key}BlinkColor`) ?? "");
  if (!COLOR.test(blinkColor))
    throw new Error(`${name}の点滅の2つめの色は #RRGGBB で指定してください。`);
  return { color, blink: true, blinkColor };
}

/**
 * フォームのタグと色。「使用しない」なら null（タグと色を外す）。保存の検査
 * （`validateBoolColors`）と同じ理由を、適用の前に日本語で返す。
 */
export function parseBoolColor(
  data: Pick<FormData, "get">,
): { binding: { externalName: string }; boolColor: BoolColor } | null {
  const mode = data.get("boolDisplayMode");
  if (mode === "disabled") return null;
  if (mode !== "enabled") throw new Error("タグの色の使用を選択してください。");
  const externalName = String(data.get("externalName") ?? "").trim();
  if (!externalName) throw new Error("タグ（外部名）を入力してください。");
  if (externalName.length > MAX_EXTERNAL_NAME)
    throw new Error(
      `タグ（外部名）は${MAX_EXTERNAL_NAME}文字以内にしてください。`,
    );
  const unknownColor = String(data.get("unknownColor") ?? "");
  if (!COLOR.test(unknownColor))
    throw new Error("取得不能の色は #RRGGBB で指定してください。");
  const boolColor: BoolColor = {
    true: state(data, "true", "真"),
    false: state(data, "false", "偽"),
    unknownColor,
  };
  const unknown = unknownColor.toLowerCase();
  if (
    unknown === boolColor.true.color.toLowerCase() ||
    unknown === boolColor.false.color.toLowerCase()
  )
    throw new Error("取得不能の色は真・偽の色と別の色にしてください。");
  return { binding: { externalName }, boolColor };
}

/** 画面直下の図形・線のタグの色（#343 B3）。適用で 1 履歴。 */
export function boolColorCommand(
  input: BoolColorInput,
  context: BoolColorContext,
): EditCommand {
  const selected = context.selected;
  if (
    input.targetKey !==
      `${context.generation}:${context.screenId}:${context.definition}` ||
    selected?.id !== input.objectId ||
    context.definition ||
    !selected ||
    !supportsBoolColorShape(selected)
  )
    throw new Error(
      "タグの色の適用先が変更されています。選択し直してください。",
    );
  const tagColor = parseBoolColor(input.data);
  if (tagColor) {
    if ("stateColor" in selected.shape && selected.shape.stateColor)
      throw new Error(
        "状態表示の色に追従している図形です。タグの色を使うには、先に追従を解除してください。",
      );
    if (!supportsStateColor(selected))
      throw new Error(
        "タグの色には有効な単色塗りが必要です。先に塗りを単色にしてください。",
      );
  }
  return {
    type: "update",
    screenId: context.screenId,
    objectId: selected.id,
    patch: { tagColor },
  };
}
