import { contrastRatio } from "./canvas-colors";
import type { BoolColor, ScreenObject } from "./project";
import { presentScreenBool } from "./screen-bool-display";
import type { StateBlink } from "./state-blink";
import type { TagReadings } from "./tag-presentation";

/**
 * 図形・線が bit のタグを直接見て色を替える描画の解決（#343 B2）。
 * 仕様: docs/design/graphics/shape-bit-color.md の「色の解決」「取得不能の印」。
 */

/** 取得不能の印の色。取得不能の色とのコントラスト比が大きい方（同点は白）。 */
export function unknownMarkColor(unknownColor: string): string {
  return contrastRatio("#ffffff", unknownColor) >=
    contrastRatio("#0f172a", unknownColor)
    ? "#ffffff"
    : "#0f172a";
}

/** 取得不能の印の幅と破線の刻み（面の外周の印も線そのものの破線も同じ）。 */
export const BOOL_COLOR_MARK_WIDTH = 2;
export const BOOL_COLOR_MARK_DASH = "6 4";

/** 取得不能のときの印と理由（`<title>` の文）。 */
export interface BoolColorUnavailable {
  text: string;
  markColor: string;
}

export interface BoolColorPaint {
  color: string;
  blink?: StateBlink;
  unavailable?: BoolColorUnavailable;
}

export function boolColorOf(
  object: ScreenObject,
): { binding: { externalName: string }; boolColor: BoolColor } | undefined {
  const shape = object.shape;
  if (
    (shape.type === "rectangle" ||
      shape.type === "ellipse" ||
      shape.type === "polygon" ||
      shape.type === "polyline") &&
    shape.binding &&
    shape.boolColor
  )
    return { binding: shape.binding, boolColor: shape.boolColor };
  return undefined;
}

/**
 * Good の bit は true／false の色と点滅、それ以外（読取なしを含む）は
 * `unknownColor`（点滅しない）と取得不能の印。`boolColor` を持たなければ undefined。
 */
export function resolveBoolColorPaint(
  object: ScreenObject,
  readings?: TagReadings,
): BoolColorPaint | undefined {
  const source = boolColorOf(object);
  if (!source) return undefined;
  const { boolColor } = source;
  const presented = presentScreenBool(
    {
      true: { text: "", ...boolColor.true },
      false: { text: "", ...boolColor.false },
      unknownColor: boolColor.unknownColor,
    },
    readings?.get(source.binding.externalName),
  );
  if (presented.evaluation.state === "known")
    return presented.blink
      ? { color: presented.color, blink: presented.blink }
      : { color: presented.color };
  return {
    color: boolColor.unknownColor,
    unavailable: {
      text: presented.text,
      markColor: unknownMarkColor(boolColor.unknownColor),
    },
  };
}
