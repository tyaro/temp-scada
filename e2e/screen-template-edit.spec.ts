import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/screen-template.project.json" with { type: "json" };
import { chooseTheme } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 画面のひな形の編集（#536 T1c）: ひな形にする → 引数と行を足す → 運転表示のページになる。
const template = sample.screens[1];
const button = sample.screens[0].objects.find(
  (object) => object.shape.type === "navButton",
)!;

async function openEditor(page: Page, project?: object) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  if (project)
    await openProject(page, {
      name: "screen-template.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project)),
    });
  await page.getByRole("button", { name: "編集", exact: true }).click();
}
const table = (page: Page) =>
  page.getByRole("table", { name: "インスタンスの表" });
const rows = (page: Page) => table(page).locator("[data-template-row]");
const screenRow = (page: Page, id: string) =>
  page.locator(`.project-sidebar [data-screen-id="${id}"]`);
async function screenAction(page: Page, id: string, name: string) {
  await screenRow(page, id).click({ button: "right" });
  await page.getByRole("menuitem", { name, exact: true }).click();
}

for (const theme of ["light", "dark"] as const)
  test(`a plain screen becomes a template with rows (${theme})`, async ({
    page,
  }, testInfo) => {
    await openEditor(page);
    await chooseTheme(page, theme);
    await page
      .getByRole("button", { name: "画面を追加（画面一覧）", exact: true })
      .click();
    const id = (await page
      .locator(".project-sidebar .screen-row.active")
      .getAttribute("data-screen-id"))!;
    await expect(table(page)).toHaveCount(0);
    await screenAction(page, id, "ひな形にする");
    await expect(rows(page)).toHaveCount(1);
    await expect(screenRow(page, id)).toContainText("ひな形・1 ページ");

    // 引数を足すと、行には引数の名前が仮の値で入る。
    await page.getByLabel("追加する引数の名前").fill("name");
    await page.getByRole("button", { name: "引数を追加", exact: true }).click();
    const first = page.getByLabel("1 行目の name", { exact: true });
    await expect(first).toHaveValue("name");
    await first.fill("1号機");

    // 未適用の値は、行を足すときに一緒に確定する。
    await page.getByRole("button", { name: "行を追加", exact: true }).click();
    await expect(rows(page)).toHaveCount(2);
    await expect(first).toHaveValue("1号機");
    await page.getByLabel("2 行目の name", { exact: true }).fill("2号機");
    await page.getByRole("button", { name: "表の値を適用" }).click();

    const screenName = page.locator(
      'form[data-editor-form="screen"] input[name="name"]',
    );
    await screenName.fill("装置 {name}");
    await screenName.press("Enter");
    await expect(screenRow(page, id)).toContainText("装置 {name}");
    await page.screenshot({ path: testInfo.outputPath("template-table.png") });

    // 引数の名前を変えると、書いた {name} も変わる。
    await page
      .getByRole("button", { name: "引数「name」の名前を変更" })
      .click();
    await page.getByLabel("引数「name」の新しい名前").fill("unit");
    await page.getByRole("button", { name: "変更", exact: true }).click();
    await expect(screenRow(page, id)).toContainText("装置 {unit}");
    await expect(page.getByLabel("2 行目の unit", { exact: true })).toHaveValue(
      "2号機",
    );
    // 取り消し・やり直しの対象。
    await page.locator(".project-sidebar").press("Control+z");
    await expect(screenRow(page, id)).toContainText("装置 {name}");
    await expect(page.getByLabel("2 行目の name", { exact: true })).toHaveValue(
      "2号機",
    );
  });

test("a row added in the table is a page a button can open", async ({
  page,
}) => {
  await openEditor(page, sample);
  await screenRow(page, template.id).click();
  await expect(rows(page)).toHaveCount(3);
  await page.getByRole("button", { name: "3 行目を複製" }).click();
  await expect(rows(page)).toHaveCount(4);
  await page.getByLabel("4 行目の name", { exact: true }).fill("4号機");
  await page.getByRole("button", { name: "表の値を適用" }).click();
  await expect(screenRow(page, template.id)).toContainText("ひな形・4 ページ");

  // メニューの 1 つ目のボタンの行き先を、増えたページに替える。
  await screenRow(page, sample.screens[0].id).click();
  await expect(table(page)).toHaveCount(0);
  await page
    .locator(".canvas-workspace")
    .locator(`[data-object-id="${button.id}"]`)
    .first()
    .click();
  const target = page.getByLabel("画面切替ボタンの行き先");
  await expect(target.locator("option", { hasText: "{name}" })).toHaveCount(0);
  await target.selectOption({ label: "分析装置 4号機" });
  await page.getByRole("button", { name: "変更を適用", exact: true }).click();
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const main = page
    .getByRole("region", { name: "運転表示" })
    .locator('[data-operator-region="main"]');
  await main
    .getByRole("button", { name: "1号機：分析装置 4号機へ移る" })
    .click();
  await expect(
    main.locator("text", { hasText: "4号機 運転" }).first(),
  ).toBeVisible();
});

test("the table takes no input while another project waits for an answer", async ({
  page,
}) => {
  const project = structuredClone(sample) as any;
  await openEditor(page, project);
  await screenRow(page, template.id).click();
  const value = page.getByLabel("1 行目の name", { exact: true });
  const translation = page.getByLabel("1 行目の name（英語）");
  await value.fill("予備機");
  await page.getByRole("button", { name: "表の値を適用" }).click();
  await page.getByRole("button", { name: "引数「name」の名前を変更" }).click();
  const rename = page.getByLabel("引数「name」の新しい名前");
  for (const input of [value, translation, rename])
    await expect(input).toBeEditable();

  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "other.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  const dialog = page.getByRole("dialog", {
    name: "Project を置き換えますか",
  });
  await expect(dialog).toBeVisible();
  for (const input of [value, translation, rename])
    await expect(input).not.toBeEditable();
  await dialog.getByRole("button", { name: "キャンセル" }).click();
  for (const input of [value, translation, rename])
    await expect(input).toBeEditable();
  await expect(value).toHaveValue("予備機");
});

test("a used row is not removed and the reason is shown", async ({ page }) => {
  await openEditor(page, sample);
  await screenRow(page, template.id).click();
  await page.getByRole("button", { name: "2 行目を削除" }).click();
  await expect(
    page.getByText("2 行目のページは画面切替ボタンの行き先です").first(),
  ).toBeVisible();
  await expect(rows(page)).toHaveCount(3);
  // 表は編集のときだけ出す（表示プレビューでは入力できない）。
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await expect(table(page)).toHaveCount(0);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await expect(rows(page)).toHaveCount(3);
});
