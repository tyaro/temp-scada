import type { Point } from "./project";
import {
  handlePoint,
  resizeGeometry,
  type Geometry,
  type ResizeHandle,
} from "./resize";
import { snapCoordinate, vertexPosition } from "./snap";

type Bounds = Geometry;
type Flip = { flipX?: boolean; flipY?: boolean };
type Placement = { x: number; y: number; rotation?: number } & Flip;
type Layout = Placement & { width: number; height: number };
type Line = Placement & { shape: { points: Point[] } };

export function normalizeRotation(angle: number): number {
  if (!Number.isFinite(angle)) throw new Error("角度には有限の数値が必要です");
  const normalized = angle % 360;
  const positive = normalized < 0 ? normalized + 360 : normalized;
  return positive === 360 ? 0 : positive || 0;
}
export function rotationMatrix(angle: number) {
  const normalized = normalizeRotation(angle);
  if (normalized === 0) return { cos: 1, sin: 0 };
  if (normalized === 90) return { cos: 0, sin: 1 };
  if (normalized === 180) return { cos: -1, sin: 0 };
  if (normalized === 270) return { cos: 0, sin: -1 };
  const radians = (normalized * Math.PI) / 180;
  return { cos: Math.cos(radians), sin: Math.sin(radians) };
}
export function rotateVector(point: Point, angle: number): Point {
  const { cos, sin } = rotationMatrix(angle);
  return { x: point.x * cos - point.y * sin, y: point.x * sin + point.y * cos };
}
export function rotatePoint(point: Point, pivot: Point, angle: number): Point {
  if (normalizeRotation(angle) === 0) return { ...point };
  const delta = rotateVector(
    { x: point.x - pivot.x, y: point.y - pivot.y },
    angle,
  );
  return { x: pivot.x + delta.x, y: pivot.y + delta.y };
}
export function isFlipped(object: Flip): boolean {
  return object.flipX === true || object.flipY === true;
}
/** Placement without rotation or mirroring keeps every legacy fast path. */
function isIdentity(object: Placement): boolean {
  return !normalizeRotation(object.rotation ?? 0) && !isFlipped(object);
}
function mirrorVector(point: Point, flip: Flip): Point {
  return {
    x: flip.flipX === true ? -point.x : point.x,
    y: flip.flipY === true ? -point.y : point.y,
  };
}
/** Linear part local → owner: mirror first, then rotate. */
export function placementVector(object: Placement, vector: Point): Point {
  return rotateVector(mirrorVector(vector, object), object.rotation ?? 0);
}
/** Inverse of `placementVector`. */
export function placementVectorInverse(
  object: Placement,
  vector: Point,
): Point {
  return mirrorVector(rotateVector(vector, -(object.rotation ?? 0)), object);
}
/** Mirror around the pivot, then rotate around it (local coordinates). */
export function placePoint(
  point: Point,
  pivot: Point,
  object: Placement,
): Point {
  if (!isFlipped(object))
    return rotatePoint(point, pivot, object.rotation ?? 0);
  const delta = placementVector(object, {
    x: point.x - pivot.x,
    y: point.y - pivot.y,
  });
  return { x: pivot.x + delta.x, y: pivot.y + delta.y };
}
/**
 * Text, tables, clocks and switches keep a readable orientation inside a mirrored Symbol: the position is
 * mirrored by the parent, and the glyphs are mirrored back around the Text body
 * center (odd parity per axis only).
 */
export function readableChild<T extends Flip & { shape: { type: string } }>(
  child: T,
  parent: Flip,
): T {
  if (
    (child.shape.type !== "text" &&
      child.shape.type !== "table" &&
      child.shape.type !== "clock" &&
      child.shape.type !== "switch") ||
    !isFlipped(parent)
  )
    return child;
  return {
    ...child,
    flipX: (child.flipX === true) !== (parent.flipX === true),
    flipY: (child.flipY === true) !== (parent.flipY === true),
  };
}
/**
 * 面の図形の文字（`label`）を読める向きに戻す軸（#305）。軸ごとに「自身の反転 XOR 親の反転」で、
 * 真の軸だけ文字の領域の中心のまわりで鏡を打ち消す。画面の直下は `parent` 無し（自身の反転だけ）。
 * `readableChild` と違い配置は変えず、文字の `<g>` にだけ当てる。
 */
export function labelMirror(
  object: Flip,
  parent?: Flip,
): { flipX: boolean; flipY: boolean } {
  return {
    flipX: (object.flipX === true) !== (parent?.flipX === true),
    flipY: (object.flipY === true) !== (parent?.flipY === true),
  };
}
export function rotationPivot(object: Layout | Line): Point {
  if ("width" in object) return { x: object.width / 2, y: object.height / 2 };
  const xs = object.shape.points.map((p) => p.x),
    ys = object.shape.points.map((p) => p.y);
  return {
    x: (Math.min(...xs) + Math.max(...xs)) / 2,
    y: (Math.min(...ys) + Math.max(...ys)) / 2,
  };
}
export function objectToWorld(object: Layout | Line, point: Point): Point {
  const local = placePoint(point, rotationPivot(object), object);
  return { x: object.x + local.x, y: object.y + local.y };
}
export function worldToObject(object: Layout | Line, point: Point): Point {
  const local = { x: point.x - object.x, y: point.y - object.y };
  const pivot = rotationPivot(object);
  if (!isFlipped(object))
    return rotatePoint(local, pivot, -(object.rotation ?? 0));
  const delta = placementVectorInverse(object, {
    x: local.x - pivot.x,
    y: local.y - pivot.y,
  });
  return { x: pivot.x + delta.x, y: pivot.y + delta.y };
}
/** Mirror and rotate the conservative painted rectangle; keep the result local to x/y. */
export function rotatedBounds(
  bounds: Bounds,
  pivot: Point,
  angle: number,
  flip: Flip = {},
): Bounds {
  if (isFlipped(flip))
    bounds = {
      x: flip.flipX === true ? 2 * pivot.x - bounds.x - bounds.width : bounds.x,
      y:
        flip.flipY === true ? 2 * pivot.y - bounds.y - bounds.height : bounds.y,
      width: bounds.width,
      height: bounds.height,
    };
  if (normalizeRotation(angle) === 0) return { ...bounds };
  const points = [
    { x: bounds.x, y: bounds.y },
    { x: bounds.x + bounds.width, y: bounds.y },
    { x: bounds.x + bounds.width, y: bounds.y + bounds.height },
    { x: bounds.x, y: bounds.y + bounds.height },
  ].map((point) => rotatePoint(point, pivot, angle));
  const xs = points.map((p) => p.x),
    ys = points.map((p) => p.y);
  return {
    x: Math.min(...xs),
    y: Math.min(...ys),
    width: Math.max(...xs) - Math.min(...xs),
    height: Math.max(...ys) - Math.min(...ys),
  };
}

/** Own-axis resize, with the opposite edge fixed in the owner's coordinates. */
export function resizeRotated(
  original: Layout,
  handle: ResizeHandle,
  delta: Point,
  step: number | null,
): Geometry {
  if (isIdentity(original))
    return resizeGeometry(original, handle, delta, step);
  if (![delta.x, delta.y].every(Number.isFinite))
    throw new Error("有限の移動量が必要です");
  if (!delta.x && !delta.y)
    return {
      x: original.x,
      y: original.y,
      width: original.width,
      height: original.height,
    };
  const start = objectToWorld(original, {
    x: handlePoint(original, handle).x - original.x,
    y: handlePoint(original, handle).y - original.y,
  });
  let change = delta;
  if (handle.length === 1) {
    const normal = placementVector(
      original,
      handle === "e" || handle === "w" ? { x: 1, y: 0 } : { x: 0, y: 1 },
    );
    let distance = delta.x * normal.x + delta.y * normal.y;
    if (Math.abs(distance) < 1e-12)
      return {
        x: original.x,
        y: original.y,
        width: original.width,
        height: original.height,
      };
    if (step !== null) {
      const axis = Math.abs(normal.x) >= Math.abs(normal.y) ? "x" : "y";
      distance =
        (snapCoordinate(start[axis] + normal[axis] * distance, step) -
          start[axis]) /
        normal[axis];
    }
    change = { x: normal.x * distance, y: normal.y * distance };
  } else if (step !== null)
    change = {
      x: snapCoordinate(start.x + delta.x, step) - start.x,
      y: snapCoordinate(start.y + delta.y, step) - start.y,
    };
  const localDelta = placementVectorInverse(original, change);
  const raw = resizeGeometry(original, handle, localDelta, null, false);
  const beforeCenter = {
    x: original.x + original.width / 2,
    y: original.y + original.height / 2,
  };
  const localCenterDelta = {
    x: raw.x + raw.width / 2 - beforeCenter.x,
    y: raw.y + raw.height / 2 - beforeCenter.y,
  };
  const centerDelta = placementVector(original, localCenterDelta);
  return {
    x: beforeCenter.x + centerDelta.x - raw.width / 2,
    y: beforeCenter.y + centerDelta.y - raw.height / 2,
    width: raw.width,
    height: raw.height,
  };
}

/** Replace a local vertex and compensate the implicit pivot. Keyboard callers supply their own exact target. */
export function replaceRotatedVertex(
  original: Line,
  index: number,
  point: Point,
): { x: number; y: number; points: Point[] } {
  if (
    !original.shape.points[index] ||
    ![point.x, point.y].every(Number.isFinite)
  )
    throw new Error("頂点と有限の座標が必要です");
  const points = original.shape.points.map((p, i) =>
    i === index ? { ...point } : { ...p },
  );
  const before = rotationPivot(original),
    after = rotationPivot({ ...original, shape: { points } });
  const pivotDelta = { x: before.x - after.x, y: before.y - after.y };
  const rotatedDelta = placementVector(original, pivotDelta);
  return {
    x: original.x + (pivotDelta.x - rotatedDelta.x),
    y: original.y + (pivotDelta.y - rotatedDelta.y),
    points,
  };
}

/** Pointer drag: preserve the existing dead zone, delta rounding, and two-axis snap. */
export function moveRotatedVertex(
  original: Line,
  index: number,
  delta: Point,
  step: number | null,
): { x: number; y: number; points: Point[] } {
  const vertex = original.shape.points[index];
  if (!vertex || ![delta.x, delta.y].every(Number.isFinite))
    throw new Error("頂点と有限の移動量が必要です");
  if (Math.hypot(delta.x, delta.y) <= 0.5)
    return {
      x: original.x,
      y: original.y,
      points: original.shape.points.map((p) => ({ ...p })),
    };
  if (isIdentity(original))
    return replaceRotatedVertex(
      original,
      index,
      vertexPosition(original, vertex, delta, step),
    );
  const start = objectToWorld(original, vertex);
  const target = vertexPosition({ x: 0, y: 0 }, start, delta, step);
  return replaceRotatedVertex(original, index, worldToObject(original, target));
}

export function rotationTransform(object: Layout | Line): string | undefined {
  const angle = normalizeRotation(object.rotation ?? 0);
  if (!angle && !isFlipped(object)) return undefined;
  const pivot = rotationPivot(object);
  const parts: string[] = [];
  if (angle) parts.push(`rotate(${angle} ${pivot.x} ${pivot.y})`);
  if (isFlipped(object)) {
    const [sx, ex] = object.flipX === true ? [-1, 2 * pivot.x] : [1, 0];
    const [sy, ey] = object.flipY === true ? [-1, 2 * pivot.y] : [1, 0];
    parts.push(`matrix(${sx} 0 0 ${sy} ${ex} ${ey})`);
  }
  return parts.join(" ");
}
export function objectTransform(object: Layout | Line): string {
  const rotation = rotationTransform(object);
  return `translate(${object.x} ${object.y})${rotation ? ` ${rotation}` : ""}`;
}

/** Standard resize cursor nearest to the actual mirrored and rotated handle direction. */
export function rotatedResizeCursor(
  handle: ResizeHandle,
  angle: number,
  flip: Flip = {},
): string {
  const directions = ["e", "se", "s", "sw", "w", "nw", "n", "ne"] as const;
  let index = directions.indexOf(handle);
  if (flip.flipX === true) index = (12 - index) % 8;
  if (flip.flipY === true) index = (8 - index) % 8;
  return `${directions[Math.round(normalizeRotation(index * 45 + angle) / 45) % 8]}-resize`;
}
