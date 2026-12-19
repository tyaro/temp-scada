import { savedProject as expectedSavedProject } from "./helpers/project-files";
// #331 D2・D3: 左右の幅は dock の divider が持ち、左右は px で保つ（sideWidthUnit="px"）。
// 配置は確定のたびに自動で保存し（scada.designer.dock-layout）、次に開いたときに使う。
// 旧キー panel-widths は読まない。ここでは divider の操作が入力・Project・履歴・表示の
// 中心を変えないこと、「パネルの幅を標準に戻す」、自動保存と復元、窓の幅の変化を確かめる。
import { chooseMenuItem, fileCommand, selectPanel } from "./helpers/designer";
import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
/** 根の横の分割の divider（0 = 左と中央の間、1 = 中央と右の間）。 */
const divider = (page: Page, side: "left" | "right") =>
  page
    .getByRole("separator", { name: "パネルのサイズ変更", exact: true })
    .nth(side === "left" ? 0 : 1);
const sidebar = (page: Page) =>
  page.locator("[data-designer-left-pane]:visible").first();
const inspector = (page: Page) => page.locator("#designer-inspector-panel");
const storageKey = "banto.ui.scada.designer.dock-layout";
/** 左の区画の既定の幅（`DESIGNER_PANE_WIDTHS.leftWidth`。#331 D5 で 4 つのタブが収まる幅にした）。 */
const LEFT = 360;
async function width(page: Page, side: "left" | "right") {
  return (
    (await (side === "left" ? sidebar(page) : inspector(page)).boundingBox())
      ?.width ?? 0
  );
}
async function start(page: Page) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await button(page, "編集").click();
}
async function drag(
  page: Page,
  side: "left" | "right",
  dx: number,
  cancel = false,
) {
  const bounds = (await divider(page, side).boundingBox())!;
  await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + 40);
  await page.mouse.down();
  await page.mouse.move(bounds.x + bounds.width / 2 + dx, bounds.y + 40, {
    steps: 12,
  });
  if (cancel) await page.keyboard.press("Escape");
  await page.mouse.up();
}
async function viewCenter(page: Page) {
  return page
    .getByRole("region", { name: "キャンバス操作領域" })
    .evaluate((el) => {
      const box = el.getBoundingClientRect();
      const point = new DOMPoint(
        box.left + el.clientLeft + el.clientWidth / 2,
        box.top + el.clientTop + el.clientHeight / 2,
      ).matrixTransform(el.querySelector("svg")!.getScreenCTM()!.inverse());
      return { x: point.x, y: point.y };
    });
}
function near(value: number, expected: number, slack = 16) {
  expect(value).toBeGreaterThan(expected - slack);
  expect(value).toBeLessThan(expected + slack);
}

test("dragging dock dividers preserves drafts, Project and history", async ({
  page,
}) => {
  await start(page);
  await selectPanel(page, "レイヤー");
  await page
    .getByRole("navigation", { name: "図形一覧" })
    .getByRole("button", { name: "rectangle · 3", exact: true })
    .click();
  await page.getByLabel(/^(?:色|塗りの色)$/, { exact: true }).fill("#aabbcc");
  const layerSearch = page.getByLabel("レイヤーを検索", { exact: true });
  await layerSearch.fill("rectangle");
  const saveState = await page.getByTestId("save-state").innerText();
  const left = await width(page, "left"),
    right = await width(page, "right");
  await drag(page, "left", 100);
  await drag(page, "right", -80);
  await expect.poll(() => width(page, "left")).toBeGreaterThan(left + 80);
  await expect.poll(() => width(page, "right")).toBeGreaterThan(right + 60);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(layerSearch).toHaveValue("rectangle");
  await expect(
    page.getByLabel(/^(?:色|塗りの色)$/, { exact: true }),
  ).toHaveValue("#aabbcc");
  expect(await page.getByTestId("save-state").innerText()).toBe(saveState);
  await expect(button(page, "元に戻す")).toBeDisabled();
  await page.getByLabel(/^(?:色|塗りの色)$/, { exact: true }).fill("#164e63");
  const pending = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  const saved = JSON.parse(
    await readFile((await (await pending).path())!, "utf8"),
  );
  const original = JSON.parse(
    await readFile("examples/minimal.project.json", "utf8"),
  );
  expect(saved).toEqual(expectedSavedProject(original));
});

for (const zoom of [0.25, 1, 4])
  test(`divider drags and cancellation keep the manual ${zoom * 100}% design center`, async ({
    page,
  }) => {
    await start(page);
    await page
      .getByLabel("表示倍率", { exact: true })
      .selectOption(String(zoom));
    const before = await viewCenter(page);
    await drag(page, "left", 120);
    await drag(page, "right", -120);
    await expect
      .poll(async () => Math.abs((await viewCenter(page)).x - before.x))
      .toBeLessThan(2 / zoom);
    await expect
      .poll(async () => Math.abs((await viewCenter(page)).y - before.y))
      .toBeLessThan(2 / zoom);
    const left = await width(page, "left");
    await drag(page, "left", -80, true);
    await expect.poll(() => width(page, "left")).toBeCloseTo(left, 0);
    await expect
      .poll(async () => Math.abs((await viewCenter(page)).x - before.x))
      .toBeLessThan(2 / zoom);
    await expect(page.getByLabel("表示倍率", { exact: true })).toHaveValue(
      String(zoom),
    );
  });

test("the display menu restores standard widths without changing inputs or the arrangement", async ({
  page,
}) => {
  await start(page);
  await page.getByLabel("画面名", { exact: true }).fill("入力を保持");
  await drag(page, "left", 120);
  await drag(page, "right", -100);
  await selectPanel(page, "部品");
  await chooseMenuItem(page, "表示", "パネルの幅を標準に戻す");
  await expect.poll(() => width(page, "left")).toBeLessThan(LEFT + 16);
  near(await width(page, "left"), LEFT);
  near(await width(page, "right"), 288);
  await expect(
    page.getByRole("tab", { name: "部品", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
  await expect(page.getByLabel("画面名", { exact: true })).toHaveValue(
    "入力を保持",
  );
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("standard widths chosen in the narrow display apply when going wide", async ({
  page,
}) => {
  await start(page);
  await drag(page, "left", 120);
  await drag(page, "right", -100);
  await expect.poll(() => width(page, "left")).toBeGreaterThan(LEFT + 80);
  await page.setViewportSize({ width: 900, height: 800 });
  await expect(page.locator('[data-dock-band-tab="left"]')).toBeVisible();
  await chooseMenuItem(page, "表示", "パネルの幅を標準に戻す");
  // 狭い表示の間は dock が広い配置を控えている。広い表示へ戻すと標準の幅で出る。
  await page.setViewportSize({ width: 1600, height: 1000 });
  await expect(sidebar(page)).toBeVisible();
  await expect.poll(() => width(page, "left")).toBeLessThan(LEFT + 16);
  near(await width(page, "left"), LEFT);
  near(await width(page, "right"), 288);
});

test("a width reset chosen in the narrow display waits for the wide editor and keeps the saved panes", async ({
  page,
}) => {
  await start(page);
  await drag(page, "left", 120);
  await page.setViewportSize({ width: 900, height: 800 });
  await expect(page.locator('[data-dock-band-tab="left"]')).toBeVisible();
  await chooseMenuItem(page, "表示", "パネルの幅を標準に戻す");
  const saved = () =>
    page.evaluate((key) => localStorage.getItem(key) ?? "", storageKey);
  const before = await saved();
  await button(page, "表示プレビュー").click();
  await page.setViewportSize({ width: 1600, height: 1000 });
  // プレビューの間は当てない（アプリが隠した pane の配置を保存しない）。
  await expect(sidebar(page)).toBeVisible();
  await page.waitForTimeout(300);
  expect(await saved()).toBe(before);
  await button(page, "編集").click();
  await expect(sidebar(page)).toBeVisible();
  await expect.poll(() => width(page, "left")).toBeLessThan(LEFT + 16);
  near(await width(page, "left"), LEFT);
  await expect.poll(saved).toContain('"parts"');
  expect(await saved()).toContain('"layers"');
});

test("divider changes and the front tab are saved and come back after a reload", async ({
  page,
}) => {
  await start(page);
  await drag(page, "left", 100);
  await drag(page, "right", -80);
  await selectPanel(page, "部品");
  const left = await width(page, "left"),
    right = await width(page, "right");
  await expect
    .poll(() => page.evaluate((key) => localStorage.getItem(key), storageKey))
    .toContain('"activeIndex":2');
  await page.reload();
  await button(page, "編集").click();
  near(await width(page, "left"), left, 4);
  near(await width(page, "right"), right, 4);
  await expect(
    page.getByRole("tab", { name: "部品", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
});

test("a saved docking arrangement survives the startup preview and later preview round trips", async ({
  page,
}) => {
  await start(page);
  await selectPanel(page, "部品");
  const saved = () =>
    page.evaluate((key) => localStorage.getItem(key) ?? "", storageKey);
  await expect.poll(saved).toContain('"activeIndex":2');
  // 部品をプロパティとのタブの組へ移した配置を保存値にする（画面の操作の代わり）。
  await page.evaluate((key) => {
    type Node = {
      type: string;
      id: string;
      children?: Node[];
      activeIndex?: number;
    };
    const value = JSON.parse(localStorage.getItem(key)!);
    const root = value.layout.docked as Node;
    const left = root.children![0];
    const parts = left.children!.find((child) => child.id === "parts")!;
    left.children = left.children!.filter((child) => child.id !== "parts");
    left.activeIndex = 0;
    const index = root.children!.findIndex((child) => child.id === "right");
    root.children![index] = {
      type: "tabs",
      id: "test:right-tabs",
      activeIndex: 0,
      children: [root.children![index], parts],
    };
    localStorage.setItem(key, JSON.stringify(value));
  }, storageKey);
  await page.reload();
  await button(page, "編集").click();
  const partsTabs = page
    .getByRole("tab", { name: "部品", exact: true })
    .locator("xpath=..");
  await expect(
    partsTabs.getByRole("tab", { name: "プロパティ", exact: true }),
  ).toBeVisible();
  await button(page, "表示プレビュー").click();
  await button(page, "編集").click();
  await expect(
    partsTabs.getByRole("tab", { name: "プロパティ", exact: true }),
  ).toBeVisible();
  await expect(
    page
      .getByRole("tab", { name: "レイヤー", exact: true })
      .locator("xpath=..")
      .getByRole("tab", { name: "プロジェクト", exact: true }),
  ).toBeVisible();
});

test("a broken saved layout and the old width key fall back to the standard arrangement", async ({
  page,
}) => {
  await page.addInitScript((key) => {
    localStorage.setItem(key, '{"schema":1,"layout":{"version":99}}');
    localStorage.setItem(
      "banto.ui.scada.designer.panel-widths",
      '{"left":480,"right":400}',
    );
  }, storageKey);
  await start(page);
  near(await width(page, "left"), LEFT);
  near(await width(page, "right"), 288);
  await expect(
    page.getByRole("tab", { name: "プロジェクト", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
});

test("the side panes keep their px when the window width changes", async ({
  page,
}) => {
  await start(page);
  await drag(page, "left", 80);
  const left = await width(page, "left"),
    right = await width(page, "right");
  await page.setViewportSize({ width: 1300, height: 1000 });
  await expect.poll(() => width(page, "left")).toBeCloseTo(left, 0);
  near(await width(page, "right"), right, 2);
  await page.setViewportSize({ width: 1800, height: 1000 });
  await expect.poll(() => width(page, "left")).toBeCloseTo(left, 0);
  near(await width(page, "right"), right, 2);
});

test("switching to the narrow display during a drag leaves no error and the wide widths come back", async ({
  page,
}) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await start(page);
  const before = await width(page, "left");
  const bounds = (await divider(page, "left").boundingBox())!;
  await page.mouse.move(bounds.x + 2, bounds.y + 40);
  await page.mouse.down();
  await page.mouse.move(bounds.x + 82, bounds.y + 40, { steps: 8 });
  await page.setViewportSize({ width: 900, height: 800 });
  await page.mouse.up();
  await expect(page.locator('[data-dock-band-tab="left"]')).toBeVisible();
  await page.setViewportSize({ width: 1600, height: 1000 });
  await expect(sidebar(page)).toBeVisible();
  expect(await width(page, "left")).toBeLessThan(before + 100);
  expect(errors).toEqual([]);
});
