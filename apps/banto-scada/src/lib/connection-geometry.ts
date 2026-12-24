import { cornerDepth, cornerRadius } from "./rectangle-form";
import {
  validatePolygonPoints,
  type LayoutObject,
  type Point,
  type PolylineObject,
  type ScreenObject,
} from "./project";
import {
  objectToWorld,
  worldToObject,
  rotationPivot,
  placementVector,
} from "./rotation";

export const CONNECTION_ANCHORS = [
  "top",
  "right",
  "bottom",
  "left",
  "center",
] as const;
export type ConnectionAnchor = (typeof CONNECTION_ANCHORS)[number];
/** Absolute world-coordinate tolerance, also used for repeated no-op resolution. */
export const CONNECTION_EPSILON = 1e-7;
function finitePoint(point: Point) {
  if (!Number.isFinite(point.x) || !Number.isFinite(point.y))
    throw new Error("接続点には有限の座標が必要です");
}
export function sameConnectionPoint(left: Point, right: Point): boolean {
  finitePoint(left);
  finitePoint(right);
  return (
    Math.abs(left.x - right.x) <= CONNECTION_EPSILON &&
    Math.abs(left.y - right.y) <= CONNECTION_EPSILON
  );
}
/** 接続先にできる配置の種類（Symbol と面の図形）。Rust の `connections.rs` と同じ集合。 */
export const CONNECTION_TARGET_TYPES = [
  "symbol",
  "rectangle",
  "ellipse",
  "polygon",
] as const;
export type ConnectionTargetType = (typeof CONNECTION_TARGET_TYPES)[number];
/** 接続先にできる配置かどうかの唯一の判定。 */
export function isConnectionTarget(
  object: ScreenObject,
): object is LayoutObject & { shape: { type: ConnectionTargetType } } {
  return (
    "width" in object &&
    (CONNECTION_TARGET_TYPES as readonly string[]).includes(object.shape.type)
  );
}

/** 辺の anchor（`center` 以外）。 */
export type ConnectionEdge = Exclude<ConnectionAnchor, "center">;
export function isConnectionEdge(
  anchor: ConnectionAnchor,
): anchor is ConnectionEdge {
  return (
    anchor === "top" ||
    anchor === "right" ||
    anchor === "bottom" ||
    anchor === "left"
  );
}
/** 辺の上の位置（`at`）の既定。保存しない（Issue #313 P1）。 */
export const CONNECTION_DEFAULT_AT = 0.5;
/** 辺の上の位置として有効か（0 より大きく 1 より小さい有限の数）。 */
export function validConnectionAt(at: unknown): at is number {
  return typeof at === "number" && Number.isFinite(at) && at > 0 && at < 1;
}

/**
 * 多角形の辺の anchor（割合の空間）。辺に沿う線（`top`・`bottom` は `u = at`、
 * `left`・`right` は `v = at`、`at` の既定は 0.5）と外周の交点のうち、その辺に最も近い点。
 * 閉区間を厳密に比べ、許容誤差は使わない。辺が線に重なるときは両端を交点に数える。Rust の
 * `polygon_anchor_ratio` と同じ順序・同じ式。前提を満たさない頂点は例外を投げる。
 */
export function polygonAnchorRatio(
  points: readonly Point[],
  anchor: ConnectionEdge,
  at: number = CONNECTION_DEFAULT_AT,
): Point {
  validatePolygonPoints(points);
  const vertical = anchor === "top" || anchor === "bottom";
  // 縦の線では a = u・b = v、横の線では入れ替える。
  const along = (p: Point) => (vertical ? p.x : p.y);
  const across = (p: Point) => (vertical ? p.y : p.x);
  const hits: number[] = [];
  for (let i = 0; i < points.length; i++) {
    const a = points[i],
      b = points[(i + 1) % points.length];
    const aa = along(a),
      ba = along(b);
    if (!(Math.min(aa, ba) <= at && at <= Math.max(aa, ba))) continue;
    if (aa === ba) hits.push(across(a), across(b));
    else {
      const t = (at - aa) / (ba - aa);
      hits.push(across(a) + t * (across(b) - across(a)));
    }
  }
  if (!hits.length) throw new Error("多角形の接続位置の線が外周と交わりません");
  const pick = anchor === "top" || anchor === "left" ? Math.min : Math.max;
  const value = pick(...hits);
  return vertical ? { x: at, y: value } : { x: value, y: at };
}

/**
 * 接続先の anchor の割合の空間の点（Issue #313 P1）。矩形・Symbol は辺の上の割合の点
 * （角丸の矩形は、角の丸みの上の点。Issue #344）、
 * 楕円は外周と辺に沿う線（`u = at`・`v = at`）の交点、多角形は `polygonAnchorRatio`。
 * Rust の `anchor_ratio` と同じ順序・同じ式。
 */
export function connectionAnchorRatio(
  object: LayoutObject & { shape: { type: ConnectionTargetType } },
  anchor: ConnectionAnchor,
  at: number = CONNECTION_DEFAULT_AT,
): Point {
  if (anchor === "center") return { x: 0.5, y: 0.5 };
  if (!isConnectionEdge(anchor)) throw new Error("接続位置が不正です");
  if (!validConnectionAt(at))
    throw new Error("辺の上の接続位置は0より大きく1より小さい数にしてください");
  if (object.shape.type === "polygon")
    return polygonAnchorRatio(object.shape.points, anchor, at);
  const vertical = anchor === "top" || anchor === "bottom";
  const low = anchor === "top" || anchor === "left";
  let edge: number;
  if (object.shape.type === "ellipse") {
    // 中心 (0.5, 0.5)・半径 0.5 の円と線の交点。at = 0.5 なら 0・1 に一致する。
    const d = at - 0.5;
    const half = Math.sqrt(0.25 - d * d);
    edge = low ? 0.5 - half : 0.5 + half;
  } else {
    edge = low ? 0 : 1;
    const radius = cornerRadius(object);
    if (radius > 0) {
      const { width, height } = object;
      const depth = vertical
        ? cornerDepth(at * width, width, radius) / height
        : cornerDepth(at * height, height, radius) / width;
      edge = low ? depth : 1 - depth;
    }
  }
  return vertical ? { x: at, y: edge } : { x: edge, y: at };
}

/**
 * 接続先の anchor の world 座標。割合の点（`connectionAnchorRatio`）に枠の幅・高さを掛ける。
 * Symbol の絵柄・contain の余白・枠線の幅・文字からは求めない。
 */
export function connectionAnchorPoint(
  object: LayoutObject,
  anchor: ConnectionAnchor,
  at: number = CONNECTION_DEFAULT_AT,
): Point {
  if (!isConnectionTarget(object))
    throw new Error(
      "接続先はSymbol配置・矩形・楕円・多角形のいずれかを指定してください",
    );
  finitePoint(object);
  if (
    ![object.width, object.height, object.rotation].every(Number.isFinite) ||
    object.width <= 0 ||
    object.height <= 0
  )
    throw new Error("接続先の幅・高さ・角度が不正です");
  const ratio = connectionAnchorRatio(object, anchor, at);
  const result = objectToWorld(object, {
    x: ratio.x * object.width,
    y: ratio.y * object.height,
  });
  finitePoint(result);
  return result;
}

/**
 * Resolve both ends against the ORIGINAL line transform in one step. Compensate
 * the changed implicit pivot so every untouched vertex keeps its world position.
 * No snapping, routing, ID lookup, lock decisions or Project mutation happens here.
 */
export function followPolylineEndpoints(
  original: PolylineObject,
  endpoints: { start?: Point; end?: Point },
): PolylineObject {
  finitePoint(original);
  if (
    original.shape.type !== "polyline" ||
    !Number.isFinite(original.rotation) ||
    original.shape.points.length < 2
  )
    throw new Error("接続線には2点以上の折れ線が必要です");
  const points = original.shape.points;
  points.forEach(finitePoint);
  if (points.every((p) => p.x === points[0].x && p.y === points[0].y))
    throw new Error("接続線には異なる2点が必要です");
  const originalWorld = points.map((point) => objectToWorld(original, point));
  originalWorld.forEach(finitePoint);
  const targets = new Map<number, Point>();
  if (endpoints.start) targets.set(0, endpoints.start);
  if (endpoints.end) targets.set(points.length - 1, endpoints.end);
  for (const target of targets.values()) finitePoint(target);
  if (
    [...targets].every(([index, target]) =>
      sameConnectionPoint(originalWorld[index], target),
    )
  )
    return original;
  const nextPoints = points.map((point, index) => {
    const target = targets.get(index);
    return target ? worldToObject(original, target) : { ...point };
  });
  nextPoints.forEach(finitePoint);
  if (
    nextPoints.every((p) => p.x === nextPoints[0].x && p.y === nextPoints[0].y)
  )
    throw new Error("接続線には異なる2点を残してください");
  const before = rotationPivot(original);
  const after = rotationPivot({ ...original, shape: { points: nextPoints } });
  const delta = { x: before.x - after.x, y: before.y - after.y };
  const rotated = placementVector(original, delta);
  const result = {
    ...original,
    x: original.x + delta.x - rotated.x,
    y: original.y + delta.y - rotated.y,
    shape: { ...original.shape, points: nextPoints },
  };
  finitePoint(result);
  nextPoints.forEach((point, index) => {
    const expected = targets.get(index) ?? originalWorld[index];
    if (!sameConnectionPoint(objectToWorld(result, point), expected))
      throw new Error("座標の精度不足により接続点・中間点を保持できません");
  });
  return result;
}
