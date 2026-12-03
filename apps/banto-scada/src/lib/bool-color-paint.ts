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

/** 線の取得不能の「!」の印の直径（線種・太さ・長さに依らない）。 */
export const BOOL_COLOR_BADGE_DIAMETER = 14;

/** 折れ線の経路の長さの中点（配置の中の座標）。長さ 0 なら最初の点。 */
export function polylineMidpoint(points: readonly { x: number; y: number }[]): {
  x: number;
  y: number;
} {
  const lengths = points
    .slice(1)
    .map((p, i) => Math.hypot(p.x - points[i].x, p.y - points[i].y));
  let rest = lengths.reduce((sum, length) => sum + length, 0) / 2;
  for (const [i, length] of lengths.entries()) {
    if (rest <= length && length > 0) {
      const t = rest / length;
      return {
        x: points[i].x + (points[i + 1].x - points[i].x) * t,
        y: points[i].y + (points[i + 1].y - points[i].y) * t,
      };
    }
    rest -= length;
  }
  return { x: points[0].x, y: points[0].y };
}

/**
 * 印を配置の中の点 `at` に正立させる transform。配置は「反転してから回転」で
 * world へ写すので（`objectToWorld`）、その逆（回転を戻し、反転を戻す）を当てる。
 */
export function uprightBadgeTransform(
  at: { x: number; y: number },
  object: { rotation: number; flipX?: boolean; flipY?: boolean },
): string {
  const sx = object.flipX ? -1 : 1;
  const sy = object.flipY ? -1 : 1;
  return `translate(${at.x} ${at.y}) scale(${sx} ${sy}) rotate(${-object.rotation})`;
}
