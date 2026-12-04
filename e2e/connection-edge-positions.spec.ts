import { expect, test, type Page } from "@playwright/test";
import sample from "../examples/connection.project.json" with { type: "json" };
import cases from "../examples/connection-cases.json" with { type: "json" };
import { mainCanvas, chooseTheme, selectPanel } from "./helpers/designer";
import {
  openProject,
  downloadProject,
  downloadBytes,
} from "./helpers/project-files";

// Issue #313 P1: 辺の上の位置を選べる接続点。AND の初期形と同じ高さ 100 の図形の左辺へ、
// 4 本の線を 1/8 刻みの別々の位置へ吸着してつなぎ分ける。
const gateId = "0199fd00-0000-7000-8000-0000000001a0";
const lineIds = [1, 2, 3, 4].map(
  (n) => `0199fd00-0000-7000-8000-0000000001a${n}`,
);
const ats = [0.125, 0.375, 0.625, 0.875];
const data = (() => {
  const project = structuredClone(sample) as any;
  const objects = project.screens[0].objects;
  const rectangle = structuredClone(
    (cases as any[]).find((c) => c.name === "rectangle-target").patches[0]
      .value,
  );
  const gate = {
    ...rectangle,
    id: gateId,
    order: 3,
    name: "AND",
    x: 600,
    y: 100,
    width: 80,
    height: 100,
  };
  const lines = lineIds.map((id, index) => {
    const line = structuredClone(objects[2]);
    delete line.shape.connections;
    const y = 100 + ats[index] * 100;
    return {
      ...line,
      id,
      order: 4 + index,
      name: `入力${index + 1}`,
      x: 0,
      y: 0,
      shape: {
        ...line.shape,
        points: [
          { x: 450, y },
          { x: 520, y },
        ],
      },
    };
  });
  project.screens[0].objects = [...objects, gate, ...lines];
  return project;
})();

const button = (p: Page, name: string) =>
  p.getByRole("button", { name, exact: true });
async function start(p: Page, project: object) {
  await p.setViewportSize({ width: 1920, height: 1080 });
  await p.goto("/");
  await button(p, "編集").click();
  await openProject(p, {
    name: "edge-positions.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
}
async function select(p: Page, id: string) {
  await selectPanel(p, "レイヤー");
  await p.locator(`[data-layer-id="${id}"]`).click();
}
async function point(p: Page, x: number, y: number) {
  return mainCanvas(p).evaluate(
    (svg, { x, y }) => {
      const q = new DOMPoint(x, y).matrixTransform(
        (svg as SVGSVGElement).getScreenCTM()!,
      );
      return { x: q.x, y: q.y };
    },
    { x, y },
  );
}
/** 線の終点の world 座標（0.001 で丸める）。 */
async function endOf(p: Page, id: string) {
  return mainCanvas(p)
    .locator(`:scope > [data-object-id="${id}"] polyline`)
    .first()
    .evaluate((el) => {
      const line = el as SVGPolylineElement,
        root = line.ownerSVGElement!;
      const q = new DOMPoint(line.points[1].x, line.points[1].y)
        .matrixTransform(line.getScreenCTM()!)
        .matrixTransform(root.getScreenCTM()!.inverse());
      return {
        x: Math.round(q.x * 1e3) / 1e3,
        y: Math.round(q.y * 1e3) / 1e3,
      };
    });
}
async function saved(p: Page) {
  return JSON.parse((await downloadBytes(await downloadProject(p))).toString());
}
const connectionsOf = (project: any) =>
  lineIds.map(
    (id) =>
      project.screens[0].objects.find((o: any) => o.id === id).shape
        .connections,
  );
const expected = ats.map((at) => ({
  end: { targetObjectId: gateId, anchor: "left", at },
}));

for (const theme of ["light", "dark"])
  test(`four lines snap to separate positions on one edge, follow the shape and survive save and reload in ${theme}`, async ({
    page: p,
  }) => {
    await start(p, data);
    await chooseTheme(p, theme);
    const ring = mainCanvas(p).locator(".connection-snap");
    for (const [index, id] of lineIds.entries()) {
      const at = ats[index];
      await select(p, id);
      await mainCanvas(p)
        .locator(`[data-vertex-object-id="${id}"][data-vertex-index="1"]`)
        .waitFor();
      const from = await point(p, 520, 100 + at * 100);
      // 候補の少し外から寄せる（隣の候補とは 12.5 離れている）。
      const to = await point(p, 597, 100 + at * 100 + 4);
      await p.mouse.move(from.x, from.y);
      await p.mouse.down();
      await p.mouse.move(to.x, to.y, { steps: 5 });
      await expect(ring).toHaveAttribute("data-snap-target-id", gateId);
      await expect(ring).toHaveAttribute("data-snap-anchor", "left");
      await expect(ring).toHaveAttribute("data-snap-at", String(at));
      await p.mouse.up();
      await expect(ring).toHaveCount(0);
      await expect
        .poll(() => endOf(p, id))
        .toEqual({ x: 600, y: 100 + at * 100 });
    }
    // Inspector の接続先側に辺と位置が出る。
    await select(p, gateId);
    const usages = p.getByRole("region", { name: "この配置に接続中の配管" });
    for (const label of [
      "左 · 12.5%",
      "左 · 37.5%",
      "左 · 62.5%",
      "左 · 87.5%",
    ])
      await expect(usages).toContainText(label);
    // 図形を動かし・大きさを変えても、同じ辺・同じ割合に付いたまま追従する。
    await p.getByLabel("Y", { exact: true }).fill("300");
    await p.getByLabel("Y", { exact: true }).press("Enter");
    await p.getByLabel("高さ", { exact: true }).fill("200");
    await p.getByLabel("高さ", { exact: true }).press("Enter");
    for (const [index, id] of lineIds.entries())
      await expect
        .poll(() => endOf(p, id))
        .toEqual({ x: 600, y: 300 + ats[index] * 200 });
    const first = await saved(p);
    expect(connectionsOf(first)).toEqual(expected);
    // 保存したファイルを読み直しても同じ位置に付いている。
    await start(p, first);
    for (const [index, id] of lineIds.entries())
      await expect
        .poll(() => endOf(p, id))
        .toEqual({ x: 600, y: 300 + ats[index] * 200 });
    expect(connectionsOf(await saved(p))).toEqual(expected);
  });
