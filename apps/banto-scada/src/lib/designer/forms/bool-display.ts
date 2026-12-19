import type { SlotStateLabel } from "../../equipment";
import type { TextBoolDisplay } from "../../project";
import { blinkMode, DEFAULT_BLINK_COLOR } from "../../slot-display-edit";

export const MAX_BOOL_LABEL_LENGTH = 64;
export const DEFAULT_BOOL_DISPLAY: TextBoolDisplay = {
  true: { text: "運転", color: "#16a34a" },
  false: { text: "停止", color: "#64748b" },
  unknownColor: "#d97706",
};

const COLOR = /^#[0-9a-fA-F]{6}$/;
function label(
  data: Pick<FormData, "get">,
  key: "true" | "false",
  name: string,
  field: (key: string) => string,
  previous?: SlotStateLabel,
): SlotStateLabel {
  const text = String(data.get(field(`${key}Text`)) ?? "");
  const color = String(data.get(field(`${key}Color`)) ?? "");
  if ([...text].length > MAX_BOOL_LABEL_LENGTH)
    throw new Error(
      `${name}の文字は${MAX_BOOL_LABEL_LENGTH}文字以内にしてください。`,
    );
  if (/[\r\n\u2028\u2029]/.test(text))
    throw new Error(`${name}の文字に改行は使えません。`);
  if (!COLOR.test(color))
    throw new Error(`${name}の色は #RRGGBB で指定してください。`);
  let translations = previous?.textTranslations;
  for (const locale of ["ja", "en"] as const) {
    const input = data.get(field(`${key}Translation_${locale}`));
    if (input == null) continue;
    const value = String(input);
    if (/[^\s\u0085]/u.test(value)) {
      if (!/[^\s\u0085]/u.test(text))
        throw new Error(`${name}の文字の訳には原文が必要です。`);
      if (
        [...value].length > MAX_BOOL_LABEL_LENGTH ||
        /[\r\n\u2028\u2029]/.test(value)
      )
        throw new Error(
          `${name}の文字の訳は改行せず64文字以内にしてください。`,
        );
      translations = { [locale]: value };
    } else if (translations?.[locale]) translations = undefined;
  }
  const row = {
    text,
    color,
    ...(translations ? { textTranslations: translations } : {}),
  };
  // 点滅（#310）。欄の無いフォームは保存済みの点滅をそのまま保つ。
  const given = data.get(field(`${key}Blink`));
  if (given === null || given === undefined)
    return {
      ...row,
      ...(previous?.blink ? { blink: true as const } : {}),
      ...(previous?.blink && previous.blinkColor !== undefined
        ? { blinkColor: previous.blinkColor }
        : {}),
    };
  const mode = String(given);
  if (mode !== "none" && mode !== "fade" && mode !== "color")
    throw new Error(`${name}の点滅を選択してください。`);
  if (mode === "none") return row;
  if (mode === "fade") return { ...row, blink: true };
  const blinkColor = String(data.get(field(`${key}BlinkColor`)) ?? "");
  if (!COLOR.test(blinkColor))
    throw new Error(`${name}の点滅の2つめの色は #RRGGBB で指定してください。`);
  return { ...row, blink: true, blinkColor };
}

/** 1 つの状態の行の点滅の欄の値（`trueBlink`・`trueBlinkColor` など。#310）。 */
export function blinkFieldValues(
  key: "true" | "false",
  label: SlotStateLabel,
): Record<string, string> {
  return {
    [`${key}Blink`]: blinkMode(label),
    [`${key}BlinkColor`]: label.blinkColor ?? DEFAULT_BLINK_COLOR,
  };
}

/**
 * The display from the form; null when "使用しない" is chosen (the display is removed).
 * `field` maps the item names (the table cells prefix them per cell).
 * `previous` is the saved display: a row whose blink fields the form does not
 * carry keeps its saved blink (#310).
 */
export function parseBoolDisplay(
  data: Pick<FormData, "get">,
  field: (key: string) => string = (key) => key,
  previous?: TextBoolDisplay,
): TextBoolDisplay | null {
  const mode = data.get(field("boolDisplayMode"));
  if (mode === "disabled") return null;
  if (mode !== "enabled")
    throw new Error("bool の表示の使用を選択してください。");
  const unknownColor = String(data.get(field("unknownColor")) ?? "");
  if (!COLOR.test(unknownColor))
    throw new Error("取得不能の色は #RRGGBB で指定してください。");
  return {
    true: label(data, "true", "true", field, previous?.true),
    false: label(data, "false", "false", field, previous?.false),
    unknownColor,
  };
}

/**
 * 取得不能の色が真・偽の色と同じなら注意の文（適用と読込みは拒否しない。旧版の保存を開けるため。#598 S1）。
 * 同じでないなら null。
 */
export function boolDisplayUnknownColorWarning(
  display: TextBoolDisplay | null | undefined,
): string | null {
  if (!display) return null;
  const unknown = display.unknownColor.toLowerCase();
  return [display.true, display.false].some(
    (label) => label.color.toLowerCase() === unknown,
  )
    ? "取得不能の色が真（偽）の色と同じです。取得不能を色で見分けられません。"
    : null;
}
