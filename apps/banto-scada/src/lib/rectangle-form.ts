import type { RectangleForm } from "./project";

interface Frame {
  width: number;
  height: number;
  shape: {
    type: string;
    form?: RectangleForm;
    paint?: { stroke?: { width: number } | null };
  };
}
const formOf = (object: Frame) =>
  object.shape.type === "rectangle" ? object.shape.form : undefined;

/** 角の丸みの半径（画面の単位）。角丸でなければ 0。 */
export function cornerRadius(object: Frame): number {
  const form = formOf(object);
  return form?.type === "rounded"
    ? form.ratio * Math.min(object.width, object.height)
    : 0;
}

/**
 * 両脇の縦線の、枠の左右からの距離。縦線が無ければ 0。枠を縮めても中に場所が残るよう、
 * 幅の 4 分の 1 までに抑える（保存した値は変えない）。
 */
export function sideLineInset(object: Frame): number {
  const form = formOf(object);
  return form?.type === "sideLines"
    ? Math.min(form.inset, object.width / 4)
    : 0;
}

/**
 * 文字の領域を左右から狭める量。縦線の内側（線の太さの半分も除く。枠の幅の 8 分の 3 まで）に収め、角丸では角の丸みにかからない分だけ狭める
 * （四分円に内接する正方形の角の位置）。上下は狭めない。
 */
export function rectangleLabelInset(object: Frame): number {
  const side = sideLineInset(object);
  if (side) {
    const half = (object.shape.paint?.stroke?.width ?? 0) / 2;
    return Math.min(side + half, (object.width * 3) / 8);
  }
  return cornerRadius(object) * (1 - Math.SQRT1_2);
}

/**
 * 角丸の矩形の辺の上の位置（端からの距離 `along`、辺の長さ `length`）で、外周が辺から
 * 内へ入る量。丸みの外（辺のまっすぐな部分）では 0。Rust の `corner_depth` と同じ式。
 */
export function cornerDepth(
  along: number,
  length: number,
  radius: number,
): number {
  const near = Math.min(along, length - along);
  if (near >= radius) return 0;
  const d = radius - near;
  return radius - Math.sqrt(radius * radius - d * d);
}
