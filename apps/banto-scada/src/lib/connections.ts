import type {
  Project,
  Screen,
  ScreenObject,
  PolylineObject,
  SymbolDefinition,
} from "./project";
import {
  CONNECTION_DEFAULT_AT,
  validConnectionAt,
  connectionAnchorPoint,
  isConnectionTarget,
  followPolylineEndpoints,
  sameConnectionPoint,
} from "./connection-geometry";
import { objectToWorld } from "./rotation";
export {
  CONNECTION_ANCHORS,
  CONNECTION_TARGET_TYPES,
  isConnectionTarget,
  type ConnectionAnchor,
  type ConnectionTargetType,
} from "./connection-geometry";
const targetKinds: Record<
  import("./connection-geometry").ConnectionTargetType,
  string
> = { symbol: "Symbol", rectangle: "矩形", ellipse: "楕円", polygon: "多角形" };
/** 接続先の候補・使用先に併記する種類の名前。接続先でない配置は undefined。 */
export function connectionTargetKind(object: ScreenObject): string | undefined {
  return isConnectionTarget(object)
    ? targetKinds[object.shape.type]
    : undefined;
}
/**
 * 接続先の候補・接続中の表示の名前（#306 E2）。名前の無い図形は型名（`rectangle · 3`）にせず
 * 種類だけを出し、配置順で見分ける。名前の無い Symbol 配置は定義の名前を使う。
 */
export function connectionTargetLabel(
  target: ScreenObject,
  symbols: readonly SymbolDefinition[] = [],
): string {
  const kind = connectionTargetKind(target);
  const shape = target.shape;
  const name =
    target.name ||
    (shape.type === "symbol"
      ? (symbols.find((d) => d.id === shape.symbolId)?.name ?? "Symbol")
      : undefined);
  const order = `配置${target.order + 1}`;
  return name ? `${name}（${kind}） · ${order}` : `${kind} · ${order}`;
}
export type ConnectionEnd = "start" | "end";
export interface EndpointConnection {
  targetObjectId: string;
  anchor: import("./connection-geometry").ConnectionAnchor;
  /** 辺の上の位置（0 < at < 1、辺の anchor だけ）。無い＝0.5。0.5 は保存しない（#313 P1）。 */
  at?: number;
}
const anchorLabels: Record<
  import("./connection-geometry").ConnectionAnchor,
  string
> = { top: "上", right: "右", bottom: "下", left: "左", center: "中心" };
/** 接続先の辺と位置の表示（例「左 · 25%」）。中央（`at` 無し）は辺だけ。 */
export function connectionAnchorLabel(
  connection: Pick<EndpointConnection, "anchor" | "at">,
): string {
  const edge = anchorLabels[connection.anchor];
  return connection.at === undefined
    ? edge
    : `${edge} · ${Math.round(connection.at * 1000) / 10}%`;
}
/**
 * 保存の前の正規化。`at` が 0.5 なら消す（同じ形に 2 つの書き方を作らない）。`at` は辺の
 * anchor だけに、0 より大きく 1 より小さい数で持てる。
 */
export function normalizeEndpointConnection(
  connection: EndpointConnection,
): EndpointConnection {
  if (connection.at === undefined) return connection;
  if (connection.anchor === "center" || !validConnectionAt(connection.at))
    throw new Error(
      "辺の上の接続位置は上・右・下・左の接続で、0より大きく1より小さい数にしてください",
    );
  if (connection.at !== CONNECTION_DEFAULT_AT) return connection;
  const { at: _at, ...rest } = connection;
  return rest;
}
export interface LineConnections {
  start?: EndpointConnection;
  end?: EndpointConnection;
}
const ends = ["start", "end"] as const;
export function connectedVertex(object: ScreenObject, index: number): boolean {
  return (
    object.shape.type === "polyline" &&
    !!(index === 0
      ? object.shape.connections?.start
      : index === object.shape.points.length - 1
        ? object.shape.connections?.end
        : undefined)
  );
}
function targets(
  object: PolylineObject,
  byId: ReadonlyMap<string, ScreenObject>,
) {
  const result: {
    start?: { x: number; y: number };
    end?: { x: number; y: number };
  } = {};
  for (const end of ends) {
    const connection = object.shape.connections?.[end];
    if (!connection) continue;
    const target = byId.get(connection.targetObjectId);
    if (!target || !isConnectionTarget(target))
      throw new Error(
        `接続先（Symbol配置・矩形・楕円・多角形）が見つかりません（配管: ${object.name ?? object.id}）。先に接続を解除するか、参照中の線も一緒に削除してください。`,
      );
    result[end] = connectionAnchorPoint(
      target,
      connection.anchor,
      connection.at,
    );
  }
  return result;
}
/** Resolve a complete candidate screen, including temporary pointer previews. No mutation. */
export function resolveConnectionObjects(
  objects: readonly ScreenObject[],
): ScreenObject[] {
  const byId = new Map(objects.map((o) => [o.id, o]));
  return objects.map((object) => {
    if (object.shape.type !== "polyline" || !object.shape.connections)
      return object;
    const result = followPolylineEndpoints(
      object as PolylineObject,
      targets(object as PolylineObject, byId),
    );
    if (object.locked && result !== object)
      throw new Error(
        "接続中の配管がロックされているため移動できません。配管のロックを解除してください。",
      );
    return result;
  });
}
/** Validation never repairs saved points or removes dangling references. Called after schema/groups. */
export function validateConnections(project: Project): void {
  for (const definition of project.symbols)
    if (
      definition.objects.some(
        (o) => o.shape.type === "polyline" && o.shape.connections,
      )
    )
      throw new Error("Symbol定義内の配管接続には対応していません");
  for (const screen of project.screens) {
    const connected = screen.objects.filter(
      (o) => o.shape.type === "polyline" && o.shape.connections,
    );
    if (!connected.length) continue;
    const byId = new Map(screen.objects.map((o) => [o.id, o]));
    for (const object of connected) {
      if (object.shape.type !== "polyline" || !object.shape.connections)
        continue;
      if (screen.groups.some((g) => g.memberIds.includes(object.id)))
        throw new Error(
          "接続中の配管はグループへ入れられません。先に接続を解除してください。",
        );
      const world = object.shape.points.map((point) =>
        objectToWorld(object, point),
      );
      if (
        world.some(
          (point) => !Number.isFinite(point.x) || !Number.isFinite(point.y),
        )
      )
        throw new Error("接続点には有限の座標が必要です");
      const points = targets(object as PolylineObject, byId);
      for (const end of ends) {
        const target = points[end];
        if (
          target &&
          !sameConnectionPoint(
            objectToWorld(
              object,
              object.shape.points[
                end === "start" ? 0 : object.shape.points.length - 1
              ],
            ),
            target,
          )
        )
          throw new Error("保存された配管端点が接続先の位置と一致していません");
      }
    }
  }
}
/** Candidate only. Reader validation and final serialization remain the caller's responsibility. */
export function followProjectConnections(project: Project): void {
  for (const screen of project.screens)
    if (
      screen.objects.some(
        (o) => o.shape.type === "polyline" && o.shape.connections,
      )
    )
      screen.objects = resolveConnectionObjects(screen.objects);
}
/** Copies retain only connections whose targets belong to the copied set. */
export function remapConnections(
  object: ScreenObject,
  ids: ReadonlyMap<string, string>,
): void {
  if (object.shape.type !== "polyline" || !object.shape.connections) return;
  const next: LineConnections = {};
  for (const end of ends) {
    const source = object.shape.connections[end];
    const id = source && ids.get(source.targetObjectId);
    if (source && id) next[end] = { ...source, targetObjectId: id };
  }
  object.shape = { ...object.shape };
  if (next.start || next.end) object.shape.connections = next;
  else delete object.shape.connections;
}
export function connectionUsages(
  screen: Pick<Screen, "objects">,
  targetId: string,
) {
  return screen.objects.flatMap((object) =>
    object.shape.type === "polyline"
      ? ends.flatMap((end) =>
          object.shape.type === "polyline" &&
          object.shape.connections?.[end]?.targetObjectId === targetId
            ? [
                {
                  objectId: object.id,
                  name: object.name,
                  end,
                  anchor: object.shape.connections[end]!.anchor,
                  at: object.shape.connections[end]!.at,
                },
              ]
            : [],
        )
      : [],
  );
}
