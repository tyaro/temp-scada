import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/symbol-text-argument.project.json" with { type: "json" };
import patterns from "../examples/pattern-paint.project.json" with { type: "json" };
import { selectPanel } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

const COUNT = 60;
const definition = sample.symbols[0];
/** 1 画面に、文字入りの同じ Symbol を並べた Project。 */
function crowded() {
  const project = structuredClone(sample);
  const placed = project.screens[0].objects;
  project.screens[0].objects = Array.from({ length: COUNT }, (_, index) => ({
    ...structuredClone(placed[index % placed.length]),
    id: `0199ff45-0000-7000-9000-${String(index).padStart(12, "0")}`,
    order: index,
    name: `札 ${index}`,
  }));
  return project;
}
async function open(
  page: Page,
  panel: "レイヤー" | "部品",
  project: ReturnType<typeof crowded> = crowded(),
) {
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await selectPanel(page, panel);
  await openProject(page, {
    name: "crowded.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
}
const rows = (page: Page) =>
  page.locator("#designer-layers-panel [data-layer-id]");
const icons = (page: Page) =>
  rows(page).locator(`[data-symbol-thumbnail="${definition.id}"] use`);
const source = (page: Page) =>
  page.locator("#designer-layers-panel [data-symbol-thumbnail-sources]");

/** レイアウトをやり直させる読み取りの回数。時間は環境で変わるので、回数で固定する。 */
async function countMeasurements(page: Page) {
  await page.addInitScript(() => {
    const counter = { value: 0 };
    Object.assign(window, { __measurements: counter });
    const count = (prototype: any, name: string) => {
      const original = prototype[name];
      prototype[name] = function (...args: unknown[]) {
        counter.value += 1;
        return original.apply(this, args);
      };
    };
    count(SVGGraphicsElement.prototype, "getBBox");
    count(Element.prototype, "getClientRects");
    const ready = Object.getOwnPropertyDescriptor(
      FontFaceSet.prototype,
      "ready",
    )!;
    Object.defineProperty(FontFaceSet.prototype, "ready", {
      ...ready,
      get() {
        counter.value += 1;
        return ready.get!.call(this);
      },
    });
  });
}

test("文字入りの Symbol の行を出し直しても、文字を測り直さない", async ({
  page,
}) => {
  await countMeasurements(page);
  await open(page, "レイヤー");
  await expect(rows(page)).toHaveCount(COUNT);
  await expect(
    page.locator('#designer-layers-panel [data-text-layout="pending"]'),
  ).toHaveCount(0);

  const search = page.getByLabel("レイヤーを検索", { exact: true });
  await search.fill("一致しない名前");
  await expect(rows(page)).toHaveCount(0);
  const measured = await page.evaluate(async () => {
    const counter = (window as any).__measurements as { value: number };
    const input = document.querySelector<HTMLInputElement>(
      '[aria-label="レイヤーを検索"]',
    )!;
    const frame = () =>
      new Promise((resolve) => requestAnimationFrame(resolve));
    await frame();
    counter.value = 0;
    input.value = "";
    input.dispatchEvent(new InputEvent("input", { bubbles: true }));
    for (let index = 0; index < 5; index += 1) await frame();
    return counter.value;
  });
  await expect(rows(page)).toHaveCount(COUNT);
  expect(measured).toBe(0);
});

test("レイヤーの行のアイコンは、定義ごとに 1 つの縮小図を写す", async ({
  page,
}) => {
  // 隠れている間は文字を測れないので、レイヤーを後から開いても出ることを確かめる。
  await open(page, "部品");
  await selectPanel(page, "レイヤー");
  await expect(icons(page)).toHaveCount(COUNT);
  const texts = source(page).locator("[data-text-content]");
  await expect(texts).toHaveText(["行き先", "No. -"]);
  await expect(source(page).locator('[data-text-layout="full"]')).toHaveCount(
    2,
  );

  // 参照先が無い・描けないと、写しの大きさは 0 になる。
  const sizes = await icons(page).evaluateAll((elements) =>
    elements.map((element) => {
      const { width, height } = (element as SVGUseElement).getBBox();
      return [width, height];
    }),
  );
  for (const [width, height] of sizes) {
    expect(width).toBeCloseTo(definition.width, 0);
    expect(height).toBeCloseTo(definition.height, 0);
  }
});

test("模様の塗りは、写したアイコンでも隠れない", async ({ page }) => {
  const paint = patterns.screens
    .flatMap((screen) => screen.objects as any[])
    .map((object) => object.shape.paint)
    .find((value) => value?.fill?.paint?.type === "pattern");
  expect(paint).toBeTruthy();
  const project = crowded();
  (project.symbols[0].objects[0].shape as any).paint = paint;
  await open(page, "レイヤー", project);
  await expect(icons(page)).toHaveCount(COUNT);
  // 模様の中身は参照した側ではなく元の縮小図から継ぐので、元を visibility で隠すと消える。
  const shapes = source(page).locator("pattern > *");
  await expect(shapes).not.toHaveCount(0);
  const visibility = await shapes.evaluateAll((elements) =>
    elements.map((element) => getComputedStyle(element).visibility),
  );
  expect(new Set(visibility)).toEqual(new Set(["visible"]));
});
