import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/screen-template.project.json" with { type: "json" };
import { chooseTheme, selectPanel } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 画面の一覧（pageList、#536 T4）: 並べたひな形が、表の行のページのボタンになる。
const menu = sample.screens[0].id;
const template = sample.screens[1];
const rows = template.template!.instances;
const listOf = (id: string, y: number) => ({
  id,
  order: 90,
  x: 40,
  y,
  width: 620,
  height: 90,
  rotation: 0,
  shape: {
    type: "pageList",
    screenIds: [menu, template.id],
    columns: 2,
    gap: 10,
    fontSize: 16,
    fill: "#334155",
    textColor: "#f8fafc",
    currentFill: "#0ea5e9",
    currentTextColor: "#0f172a",
  },
});

async function open(page: Page) {
  const project = structuredClone(sample) as {
    screens: { objects: unknown[] }[];
  };
  project.screens[0].objects.push(
    listOf("019c0536-0000-7000-8000-000000000f10", 300),
  );
  project.screens[1].objects.push(
    listOf("019c0536-0000-7000-8000-000000000f11", 380),
  );
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await openProject(page, {
    name: "page-list.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
}
const names = ["メニュー", ...rows.map((row) => `分析装置 ${row.values.name}`)];

for (const theme of ["light", "dark"] as const)
  test(`the page list opens every page of the template (${theme})`, async ({
    page,
  }, testInfo) => {
    await open(page);
    await chooseTheme(page, theme);
    // 編集のキャンバスには、行のページの名前で並ぶ。押しても移らない。
    await page.getByRole("button", { name: "編集", exact: true }).click();
    const canvas = page.locator(".canvas-workspace");
    const links = canvas.locator("[data-page-link]");
    await expect(links).toHaveCount(4);
    await expect(links.locator("[data-nav-label]")).toHaveText(names);
    await expect(
      canvas.getByRole("button", { name: /分析装置 2号機へ移る$/u }),
    ).toHaveCount(0);

    // 表示プレビュー: 行を選んで開く。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await canvas
      .getByRole("button", { name: "分析装置 2号機へ移る", exact: true })
      .click();
    await expect(page.getByLabel("表示する行")).toHaveValue(rows[1].id);
    await expect(
      canvas.locator(`[data-page-link="${rows[1].id}"] [data-nav-current]`),
    ).toHaveCount(1);
    await expect(canvas.locator("[data-nav-current]")).toHaveCount(1);

    // 運転表示: クリックと Enter で移り、表示中のページを強調する。
    await page.getByRole("button", { name: "運転表示", exact: true }).click();
    const view = page.getByRole("region", { name: "運転表示" });
    const link = (name: string) =>
      view.getByRole("button", { name: `${name}へ移る`, exact: true });
    await link(names[3]).click();
    await expect(view).toHaveAttribute("data-operator-screen", rows[2].id);
    await expect(
      view.locator(`[data-page-link="${rows[2].id}"] [data-nav-current]`),
    ).toHaveCount(1);
    await page.screenshot({ path: testInfo.outputPath("page-list.png") });
    await link(names[1]).focus();
    await page.keyboard.press("Enter");
    await expect(view).toHaveAttribute("data-operator-screen", rows[0].id);
    await link(names[0]).click();
    await expect(view).toHaveAttribute("data-operator-screen", menu);
  });

test("a page list is added and its screens are chosen in the Designer", async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await openProject(page, {
    name: "page-list.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await selectPanel(page, "部品");
  const palette = page.getByRole("region", {
    name: "部品パレット",
    exact: true,
  });
  await palette.getByRole("searchbox", { name: "部品を検索" }).fill("ひな形");
  await palette
    .getByRole("button", { name: "画面の一覧を追加", exact: true })
    .click();
  const canvas = page.locator(".canvas-workspace");
  await expect(canvas.locator("[data-page-list-empty]")).toHaveCount(1);

  // ひな形を足すと、行のページが並ぶ。メニューを足して先頭へ動かす。
  const add = page.getByLabel("一覧に足す画面");
  await add.selectOption(template.id);
  const links = canvas.locator("[data-page-link] [data-nav-label]");
  await expect(links).toHaveText(names.slice(1));
  await add.selectOption(menu);
  await page.getByRole("button", { name: "「メニュー」を上へ" }).click();
  await expect(links).toHaveText(names);
  await expect(add).toBeDisabled();

  await page.getByLabel("画面の一覧の列の数").fill("2");
  await page.getByRole("button", { name: "変更を適用", exact: true }).click();
  await expect(links).toHaveText(names);
  const box = (index: number) => links.nth(index).boundingBox();
  expect((await box(2))!.y).toBeGreaterThan((await box(1))!.y);
  await page.screenshot({ path: testInfo.outputPath("page-list-edit.png") });

  await page
    .getByRole("button", { name: "「メニュー」を一覧から外す" })
    .click();
  await expect(links).toHaveText(names.slice(1));
});
