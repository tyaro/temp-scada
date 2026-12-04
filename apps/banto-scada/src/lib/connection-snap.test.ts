// Issue #306 E3: 線の端のドラッグで anchor へ吸着する判定と、確定の 1 回の Undo。
import { expect, it } from "vitest";
import sample from "../../../../examples/connection.project.json";
import { parseProject, type PolylineObject, type Project } from "./project";
import { applyCommand } from "./editor";
import { objectToWorld } from "./rotation";
import { connectionAnchorPoint } from "./connection-geometry";
import { connectionAnchorLabel } from "./connections";
import {
  CONNECTION_SNAP_ATS,
  centeredSnap,
  findConnectionSnap,
  snappableEndpoint,
  withConnection,
} from "./connection-snap";

/** 見本の線から接続を外し、終点を (300, 320) へ置いた画面。 */
function fresh(): Project {
  const project: any = structuredClone(sample);
  const line = project.screens[0].objects[2];
  delete line.shape.connections;
  line.shape.points[3] = { x: 300, y: 320 };
  return parseProject(JSON.stringify(project));
}
const screenOf = (project: Project) => project.screens[0];
const lineOf = (project: Project) =>
  screenOf(project).objects[2] as PolylineObject;
const pump2 = (project: Project) => screenOf(project).objects[1] as any;

it("半径の中の最も近い anchor へ吸着し、外では吸着しない", () => {
  const project = fresh();
  const objects = screenOf(project).objects;
  const left = connectionAnchorPoint(pump2(project), "left"); // (360, 320)
  const near = findConnectionSnap(
    objects,
    lineOf(project),
    "end",
    { x: left.x - 5, y: left.y + 1 },
    12,
  );
  expect(near).toEqual({
    endpoint: "end",
    connection: { targetObjectId: pump2(project).id, anchor: "left" },
    point: left,
  });
  expect(
    findConnectionSnap(
      objects,
      lineOf(project),
      "end",
      { x: left.x - 13, y: left.y },
      12,
    ),
  ).toBeNull();
});

it("同じ距離なら前面の配置、次に anchor の順を選ぶ", () => {
  const project = fresh();
  const objects = screenOf(project).objects as any[];
  // ポンプ2 と同じ枠の矩形を前面に重ねる。
  const box = {
    ...structuredClone(objects[1]),
    id: "0199fd00-0000-7000-8000-0000000000aa",
    order: 9,
    shape: { type: "rectangle" },
  };
  delete box.fill;
  const snap = findConnectionSnap(
    [...objects, box],
    lineOf(project),
    "end",
    { x: 400, y: 320 }, // 中心。ほかの anchor は 20 以上離れる。
    30,
  );
  expect(snap?.connection).toEqual({
    targetObjectId: box.id,
    anchor: "center",
  });
});

it("非表示の配置・線自身・接続先でない配置は候補にしない", () => {
  const project = fresh();
  const objects = screenOf(project).objects.map((o, i) =>
    i === 1 ? { ...o, visible: false } : o,
  );
  expect(
    findConnectionSnap(objects, lineOf(project), "end", { x: 360, y: 320 }, 12),
  ).toBeNull();
});

it("両端が同じ点になる候補は除く", () => {
  const project: any = structuredClone(sample);
  const line = project.screens[0].objects[2];
  line.shape.points = [
    { x: 180, y: 220 },
    { x: 200, y: 220 },
  ];
  line.shape.connections = {
    start: {
      targetObjectId: project.screens[0].objects[0].id,
      anchor: "right",
    },
  };
  const parsed = parseProject(JSON.stringify(project));
  const objects = screenOf(parsed).objects;
  // 終点を始点と同じ anchor へ寄せても、その anchor には吸着しない（#313 P1 からは
  // 同じ辺の隣の位置が残る）。
  const snap = findConnectionSnap(
    objects,
    lineOf(parsed),
    "end",
    { x: 182, y: 220 },
    12,
  );
  expect(snap?.connection).toEqual({
    targetObjectId: project.screens[0].objects[0].id,
    anchor: "right",
    at: 0.375,
  });
  expect(
    findConnectionSnap(objects, lineOf(parsed), "end", { x: 182, y: 220 }, 4),
  ).toBeNull();
});

it("吸着の対象は画面直下の線の接続していない端だけ", () => {
  const project = fresh();
  const screen = screenOf(project);
  const line = lineOf(project);
  expect(snappableEndpoint(screen, line, 0)).toBe("start");
  expect(snappableEndpoint(screen, line, 3)).toBe("end");
  expect(snappableEndpoint(screen, line, 1)).toBeUndefined();
  expect(
    snappableEndpoint(screen, { ...line, locked: true }, 0),
  ).toBeUndefined();
  const connected = withConnection(line, {
    endpoint: "start",
    connection: { targetObjectId: screen.objects[0].id, anchor: "right" },
    point: { x: 180, y: 220 },
  });
  expect(snappableEndpoint(screen, connected, 0)).toBeUndefined();
  const grouped = {
    ...screen,
    groups: [{ id: "g", memberIds: [line.id, screen.objects[0].id] }],
  } as any;
  expect(snappableEndpoint(grouped, line, 0)).toBeUndefined();
});

it("確定は set-line-connection 1 回で端点が anchor へ移り、Undo 1 回で戻る", () => {
  const project = fresh();
  const line = lineOf(project);
  const snap = findConnectionSnap(
    screenOf(project).objects,
    line,
    "end",
    { x: 357, y: 318 },
    12,
  )!;
  const result = applyCommand(
    project,
    {
      type: "set-line-connection",
      screenId: screenOf(project).id,
      objectId: line.id,
      endpoint: snap.endpoint,
      connection: snap.connection,
    },
    "edit",
  );
  const next = lineOf(result);
  expect(next.shape.connections?.end).toEqual(snap.connection);
  expect(objectToWorld(next, next.shape.points[3])).toEqual(snap.point);
  // 中間の頂点は world の位置を保つ。
  expect(objectToWorld(next, next.shape.points[2])).toEqual(
    objectToWorld(line, line.shape.points[2]),
  );
  // 編集の前の Project は変わらない（Undo はこの 1 件を戻す）。
  expect(lineOf(project).shape.connections).toBeUndefined();
});

it("判定は保存済みの線で行う。丸めで両端が重なった途中の線では有効な anchor も落ちる", () => {
  // #372 のレビュー: 2 点の線 (360,330)→(300,330) の終点をポンプ2 の left (360,320)
  // の近く (361,326) へ寄せると、グリッド 10 の途中の終点は始点 (360,330) に重なる。
  // Renderer は保存済みの線を渡す（ブラウザの経路は e2e/connections.spec.ts）。
  const project: any = structuredClone(sample);
  const line = project.screens[0].objects[2];
  delete line.shape.connections;
  line.shape.points = [
    { x: 360, y: 330 },
    { x: 300, y: 330 },
  ];
  const parsed = parseProject(JSON.stringify(project));
  const objects = screenOf(parsed).objects;
  const committed = lineOf(parsed);
  const pointer = { x: 361, y: 326 };
  expect(
    findConnectionSnap(objects, committed, "end", pointer, 12)?.connection,
  ).toEqual({ targetObjectId: pump2(parsed).id, anchor: "left", at: 0.625 });
  const collapsed = {
    ...committed,
    shape: {
      ...committed.shape,
      points: [
        { x: 360, y: 330 },
        { x: 360, y: 330 },
      ],
    },
  };
  expect(findConnectionSnap(objects, collapsed, "end", pointer, 12)).toBeNull();
});

it("高さ 100 の図形の左辺は 1/8 刻みの位置へ吸着し分け、中央だけ at を持たない (#313 P1)", () => {
  const project = fresh();
  const objects = [...screenOf(project).objects] as any[];
  // AND の初期形と同じ高さ 100 の矩形を空いた所へ置く。
  const gate = {
    ...structuredClone(objects[0]),
    id: "0199fd00-0000-7000-8000-0000000000bb",
    order: 9,
    x: 600,
    y: 100,
    width: 80,
    height: 100,
    shape: { type: "rectangle" },
  };
  const all = [...objects, gate];
  const picked = CONNECTION_SNAP_ATS.map((at) => {
    // 候補の真上から 5 ずらして（隣の候補とは 12.5 離れる）寄せる。
    const snap = findConnectionSnap(
      all,
      lineOf(project),
      "end",
      { x: 597, y: 100 + at * 100 + 5 },
      12,
    )!;
    expect(snap.point).toEqual({ x: 600, y: 100 + at * 100 });
    expect(centeredSnap(snap)).toBe(at === 0.5);
    return connectionAnchorLabel(snap.connection);
  });
  expect(picked).toEqual([
    "左 · 12.5%",
    "左 · 25%",
    "左 · 37.5%",
    "左",
    "左 · 62.5%",
    "左 · 75%",
    "左 · 87.5%",
  ]);
});
