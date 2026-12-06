import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import { chooseTheme, fileCommand, mainCanvas } from "./helpers/designer";

// #312 W4d（docs/design/runtime/screen-write-entry.md §6）: 計器のサンプルの
// モードの表で、表示プレビューの行のチェックで選び、一括のボタンを押すと確認の
// 小窓（見出しに操作名の全文）が開き、「実行」で模擬の一括（行の間 500 ms）を
// 送る。進み具合と行ごとの結果が出て、表のモードが替わる。

const table = (sample.screens[0].objects as any[]).find(
  (object) => object.shape.type === "table" && object.shape.select,
)!;

async function open(page: Page, theme: string) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await chooseTheme(page, theme);
  await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await fileCommand(page, "計器のサンプルを開く");
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
}
const tableOn = (page: Page) =>
  mainCanvas(page).locator(`g[data-object-id="${table.id}"]`);
const check = (page: Page, row: number) =>
  tableOn(page).locator(`[data-table-select="${row}"]`);
const action = (page: Page, index: number) =>
  tableOn(page).locator(`[data-table-batch-action="${index}"]`);
const modeText = (page: Page, row: number) =>
  tableOn(page).locator(`[data-table-cell="${row}:2"]`);
const dialog = (page: Page) => page.locator("[data-table-batch-dialog]");

for (const theme of ["light", "dark"] as const)
  test(`selected rows of a screen table are written in one batch in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme);
    await expect(tableOn(page).locator("[data-table-select]")).toHaveCount(2);
    await expect(check(page, 1)).toHaveAttribute("role", "checkbox");
    await expect(check(page, 1)).toHaveAttribute("aria-label", "TIC-01 を選ぶ");
    await expect(check(page, 1)).toHaveAttribute("aria-checked", "false");
    await expect(action(page, 0)).toHaveAttribute("aria-label", "MAN にする");

    // 選ばずに押すと、行を選ぶよう促して「実行」は押せない。
    await action(page, 0).click();
    await expect(dialog(page)).toBeVisible();
    await expect(page.getByRole("dialog")).toHaveAccessibleName(
      "一括: MAN にする",
    );
    await expect(dialog(page).locator("[data-table-batch-message]")).toHaveText(
      "表のチェックで行を選んでください",
    );
    await expect(
      dialog(page).locator("[data-table-batch-execute]"),
    ).toBeDisabled();
    // 全選択は表のチェックにも反映する。
    await dialog(page).locator("[data-table-batch-select-all]").click();
    await expect(dialog(page).locator("[data-table-batch-row]")).toHaveCount(2);
    await expect(check(page, 2)).toHaveAttribute("aria-checked", "true");
    await dialog(page).locator("[data-table-batch-select-none]").click();
    await expect(check(page, 2)).toHaveAttribute("aria-checked", "false");
    await dialog(page).locator("[data-table-batch-close]").click();
    await expect(dialog(page)).toHaveCount(0);

    // 表のチェックで 2 行を選ぶ（キーボードでも切り替わる）。
    await check(page, 1).click();
    await check(page, 2).focus();
    await page.keyboard.press("Space");
    await expect(check(page, 1)).toHaveAttribute("aria-checked", "true");
    await expect(check(page, 2)).toHaveAttribute("aria-checked", "true");
    await expect(
      tableOn(page).locator("[data-table-select-checked]"),
    ).toHaveCount(2);

    await action(page, 0).click();
    const rows = dialog(page).locator("[data-table-batch-row]");
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0)).toContainText("TIC-01");
    await expect(rows.nth(0)).toContainText("MAN（1）");
    await expect(rows.nth(0)).toContainText("送る");
    await expect(
      dialog(page).locator("[data-operation-simulated]"),
    ).toContainText("模擬");
    await page.screenshot({
      path: test.info().outputPath(`table-batch-confirm-${theme}.png`),
    });
    // Enter の押しっぱなしでは送らない。
    const execute = dialog(page).locator("[data-table-batch-execute]");
    await execute.focus();
    await page.keyboard.down("Enter");
    await expect(dialog(page)).toHaveAttribute(
      "data-table-batch-phase",
      "running",
    );
    await page.keyboard.up("Enter");
    // 実行中は閉じられない（Esc で閉じない）。
    await page.keyboard.press("Escape");
    await expect(dialog(page)).toBeVisible();
    await expect(
      dialog(page).locator("[data-table-batch-progress]"),
    ).toBeVisible();
    await expect(dialog(page)).toHaveAttribute(
      "data-table-batch-phase",
      "done",
    );
    await expect(rows.nth(0)).toHaveAttribute("data-table-batch-outcome", "ok");
    await expect(rows.nth(1)).toHaveAttribute("data-table-batch-outcome", "ok");
    await expect(rows.nth(1)).toContainText("書込みました");
    await expect(
      dialog(page).locator("[data-table-batch-summary]"),
    ).toHaveCount(0);
    await page.screenshot({
      path: test.info().outputPath(`table-batch-done-${theme}.png`),
    });
    await dialog(page).locator("[data-table-batch-close]").click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(modeText(page, 1)).toContainText("MAN");
    await expect(modeText(page, 2)).toContainText("MAN");
    // 選択は表示の間は残る。
    await expect(check(page, 1)).toHaveAttribute("aria-checked", "true");
  });

test("cancelling a batch leaves the rest unsent", async ({ page }) => {
  await open(page, "light");
  await check(page, 1).click();
  await check(page, 2).click();
  await action(page, 1).click();
  await expect(page.getByRole("dialog")).toHaveAccessibleName(
    "一括: AUTO にする",
  );
  await dialog(page).locator("[data-table-batch-execute]").click();
  const rows = dialog(page).locator("[data-table-batch-row]");
  // 1 行目を書いた後の待ち（500 ms）の間に取り消す。
  await expect(rows.nth(0)).toHaveAttribute("data-table-batch-outcome", "ok");
  await dialog(page).locator("[data-table-batch-cancel]").click();
  await expect(dialog(page)).toHaveAttribute("data-table-batch-phase", "done");
  await expect(rows.nth(1)).toHaveAttribute(
    "data-table-batch-outcome",
    "refused",
  );
  await expect(rows.nth(1)).toContainText("一括を取り消したので送っていません");
  await expect(dialog(page).locator("[data-table-batch-summary]")).toHaveText(
    "取り消しました。送った行は取り消していません",
  );
  await dialog(page).locator("[data-table-batch-close]").click();
  await expect(modeText(page, 1)).toContainText("AUTO");
});
