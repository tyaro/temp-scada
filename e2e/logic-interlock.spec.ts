import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/logic-interlock.project.json" with { type: "json" };
import base from "../examples/connection.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  mainCanvas,
  selectPanel,
} from "./helpers/designer";
import { fixtureEntry } from "./helpers/read-harness";
import {
  openProject,
  downloadProject,
  downloadBytes,
} from "./helpers/project-files";

// Issue #313 P3: 論理記号でつないだインターロック図のサンプル。
const objects = sample.screens[0].objects as any[];
// 画面の下の注記（Text）はタグを持たないので、取得不能の印は付かない。
const tagged = objects.filter((o) => o.shape.type !== "text");
const byName = (name: string) => objects.find((o) => o.name === name)!;
const tagOf = (o: any) => o.shape.binding?.externalName as string | undefined;
const button = (p: Page, name: string) =>
  p.getByRole("button", { name, exact: true });
const style = (locator: Locator, property: string) =>
  locator.evaluate(
    (node, property) => getComputedStyle(node).getPropertyValue(property),
    property,
  );

// ---- 実際の OR（凹んだ左辺）へ 4 本を等倍で吸着してつなぐ ----
const orSample = byName("OR 起動要求");
const gateId = "0199fd00-0000-7000-8000-0000000001b0";
const lineIds = [1, 2, 3, 4].map(
  (n) => `0199fd00-0000-7000-8000-0000000001b${n}`,
);
const ats = [0.125, 0.375, 0.625, 0.875];
// 左辺の線 v = at と外周の交点のうち最も左（connection-geometry.ts の polygonAnchorRatio と同じ式）。
function polygonAnchorRatio(
  points: { x: number; y: number }[],
  _anchor: "left",
  at: number,
) {
  const hits: number[] = [];
  points.forEach((a, i) => {
    const b = points[(i + 1) % points.length];
    if (!(Math.min(a.y, b.y) <= at && at <= Math.max(a.y, b.y))) return;
    if (a.y === b.y) hits.push(a.x, b.x);
    else hits.push(a.x + ((at - a.y) / (b.y - a.y)) * (b.x - a.x));
  });
  return { x: Math.min(...hits), y: at };
}
// 左辺の外周の割合（枠の左ではなく、凹んだ辺の上）。
const ratios = ats.map((at) =>
  polygonAnchorRatio(orSample.shape.points, "left", at),
);
const data = (() => {
  const project = structuredClone(base) as any;
  const objs = project.screens[0].objects;
  // サンプルの OR と同じ頂点のまま、初期形と同じ 100 × 100 に置く。
  const gate = {
    id: gateId,
    order: 3,
    name: "OR",
    x: 600,
    y: 100,
    width: 100,
    height: 100,
    rotation: 0,
    shape: {
      type: "polygon",
      points: structuredClone(orSample.shape.points),
      paint: structuredClone(orSample.shape.paint),
    },
  };
  const lines = lineIds.map((id, index) => {
    const line = structuredClone(objs[2]);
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
  project.screens[0].objects = [...objs, gate, ...lines];
  return project;
})();

async function start(p: Page, project: object) {
  await p.setViewportSize({ width: 1920, height: 1080 });
  await p.goto("/");
  await button(p, "編集").click();
  await openProject(p, {
    name: "or-gate.json",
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
// 端点の期待: x は枠の左（600）ではなく凹んだ左辺の上（600 + 割合 × 幅）。
const expectedEnd = (index: number, top: number, height: number) => ({
  x: Math.round((600 + ratios[index].x * 100) * 1e3) / 1e3,
  y: Math.round((top + ratios[index].y * height) * 1e3) / 1e3,
});

test("the concave left edge of the real OR puts each end outside the frame left", () => {
  for (const r of ratios) expect(r.x).toBeGreaterThan(0.05);
  expect(ratios[0].x).toBeCloseTo(ratios[3].x, 9);
});

for (const theme of ["light", "dark"] as const)
  test(`four lines snap onto the concave left edge of an OR at 1x, follow its height and survive save and reload in ${theme}`, async ({
    page: p,
  }) => {
    await start(p, data);
    await chooseTheme(p, theme);
    // 等倍（100%）を明示し、SVG の実際の倍率も 1 であることを確かめる。
    await p.getByLabel("表示倍率", { exact: true }).selectOption("1");
    await expect
      .poll(() =>
        mainCanvas(p).evaluate((svg) => {
          const m = (svg as SVGSVGElement).getScreenCTM()!;
          return Math.round(Math.hypot(m.a, m.b) * 1000) / 1000;
        }),
      )
      .toBe(1);
    const ring = mainCanvas(p).locator(".connection-snap");
    for (const [index, id] of lineIds.entries()) {
      const at = ats[index];
      const goal = expectedEnd(index, 100, 100);
      await select(p, id);
      await mainCanvas(p)
        .locator(`[data-vertex-object-id="${id}"][data-vertex-index="1"]`)
        .waitFor();
      const from = await point(p, 520, 100 + at * 100);
      const to = await point(p, goal.x - 3, goal.y + 4);
      await p.mouse.move(from.x, from.y);
      await p.mouse.down();
      await p.mouse.move(to.x, to.y, { steps: 5 });
      await expect(ring).toHaveAttribute("data-snap-target-id", gateId);
      await expect(ring).toHaveAttribute("data-snap-anchor", "left");
      await expect(ring).toHaveAttribute("data-snap-at", String(at));
      await p.mouse.up();
      await expect(ring).toHaveCount(0);
      await expect.poll(() => endOf(p, id)).toEqual(goal);
      expect(goal.x).toBeGreaterThan(605);
    }
    expect(connectionsOf(await saved(p))).toEqual(expected);
    // 高さを変えても、同じ割合の外周に付いたまま追従する。
    await select(p, gateId);
    await p.getByLabel("Y", { exact: true }).fill("300");
    await p.getByLabel("Y", { exact: true }).press("Enter");
    await p.getByLabel("高さ", { exact: true }).fill("200");
    await p.getByLabel("高さ", { exact: true }).press("Enter");
    for (const [index, id] of lineIds.entries())
      await expect
        .poll(() => endOf(p, id))
        .toEqual(expectedEnd(index, 300, 200));
    const first = await saved(p);
    expect(connectionsOf(first)).toEqual(expected);
    await start(p, first);
    for (const [index, id] of lineIds.entries())
      await expect
        .poll(() => endOf(p, id))
        .toEqual(expectedEnd(index, 300, 200));
    expect(connectionsOf(await saved(p))).toEqual(expected);
  });

// ---- サンプルを開き、条件のタグを Good true / Good false / Bad に切り替える ----
const GREEN = "rgb(22, 163, 74)";
const PALE_BLUE = "rgb(219, 234, 254)";
const SLATE = "rgb(71, 85, 105)";
const AMBER = "rgb(217, 119, 6)";
const manual = byName("条件 手動起動");
const orGate = byName("OR 起動要求");
const manualLine = objects.find(
  (o) => o.shape.type === "polyline" && o.name.startsWith("線 条件 手動起動"),
)!;

type Reading = { quality: "good"; boolValue: boolean } | { quality: "bad" };
/** 手動起動のタグだけ `reading`、ほかのタグはすべて Good false を届ける。 */
async function send(page: Page, sequence: number, reading: Reading) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
  update.text.projectId = sample.manifest.projectId;
  update.slots.projectId = sample.manifest.projectId;
  update.slots.slots = [];
  const provenance = update.text.provenance["Demo.Number"];
  update.text.readings = {};
  update.text.provenance = {};
  for (const tag of new Set(objects.map(tagOf).filter(Boolean) as string[])) {
    update.text.readings[tag] = {
      state: "resolved",
      numericValue: null,
      ...(tag === tagOf(manual)
        ? reading
        : { quality: "good", boolValue: false }),
    };
    update.text.provenance[tag] = provenance;
  }
  expect(
    await page.evaluate(
      (update) => (window as any).__readHarness.delivery.receive(update),
      update,
    ),
  ).toBe(true);
}

for (const theme of ["light", "dark"] as const)
  test(`the interlock sample opens from the file menu and its condition tag switches color and the unknown mark in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await button(page, "編集").click();
    await fileCommand(page, "インターロック図のサンプルを開く");
    const canvas = mainCanvas(page);
    await expect(canvas.locator("[data-object-id]")).toHaveCount(
      objects.length,
    );
    const box = canvas.locator(`[data-object-id="${manual.id}"] rect`).first();
    const gate = canvas
      .locator(`[data-object-id="${orGate.id}"] polygon`)
      .first();
    const stroke = canvas
      .locator(
        `[data-object-id="${manualLine.id}"] polyline:not([stroke="transparent"])`,
      )
      .first();

    // 読取が届く前は、条件も記号も線も取得不能の橙と印。
    await expect.poll(() => style(box, "fill")).toBe(AMBER);
    await expect.poll(() => style(gate, "fill")).toBe(AMBER);
    await expect.poll(() => style(stroke, "stroke")).toBe(AMBER);
    await expect(canvas.locator("[data-bool-color-unknown]")).toHaveCount(
      tagged.length,
    );

    // Good true: 条件の箱と、同じタグを持つ線が緑。条件が偽の記号は元の色。
    await send(page, 1, { quality: "good", boolValue: true });
    await expect.poll(() => style(box, "fill")).toBe(GREEN);
    await expect.poll(() => style(stroke, "stroke")).toBe(GREEN);
    await expect.poll(() => style(gate, "fill")).toBe("rgb(241, 245, 249)");
    await expect(canvas.locator("[data-bool-color-unknown]")).toHaveCount(0);
    await page.screenshot({
      path: test.info().outputPath(`logic-interlock-${theme}.png`),
    });

    // Good false: 成立しない色（取得不能の橙ではない）。
    await send(page, 2, { quality: "good", boolValue: false });
    await expect.poll(() => style(box, "fill")).toBe(PALE_BLUE);
    await expect.poll(() => style(stroke, "stroke")).toBe(SLATE);
    await expect(canvas.locator("[data-bool-color-unknown]")).toHaveCount(0);

    // Bad: 取得不能の橙と印。偽の色と見間違えない。
    await send(page, 3, { quality: "bad" });
    await expect.poll(() => style(box, "fill")).toBe(AMBER);
    await expect.poll(() => style(stroke, "stroke")).toBe(AMBER);
    await expect(canvas.locator("[data-bool-color-unknown]")).toHaveCount(2);
  });
