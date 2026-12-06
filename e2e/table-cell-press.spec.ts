import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import { chooseTheme, fileCommand, mainCanvas } from "./helpers/designer";

// #312 W3b（docs/design/runtime/screen-write-entry.md §4.3・§5）: 計器の
// サンプルの設定値の表（画面直下の表の `equipmentSlot` + `press: "write"`）の
// 値のセルを表示プレビューで押すと、W1b と同じ入力の小窓が開き、Enter 2 回
// （別々の押し下げ）で模擬の書込み（O3c-2）になる。

const equipment = (code: string) =>
  sample.equipment.find((item) => item.code === code)!;
const table = (sample.screens[0].objects as any[]).find(
  (object) => object.shape.type === "table",
)!;
const ao = equipment("AO-01");
const tic = equipment("TIC-01");

async function open(page: Page, theme: string) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await chooseTheme(page, theme);
  await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  // 計器のサンプルは採用したときだけ模擬の初期値を持つ。
  await fileCommand(page, "計器のサンプルを開く");
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
}
const tableOn = (page: Page) =>
  mainCanvas(page).locator(`g[data-object-id="${table.id}"]`);
const cell = (page: Page, row: number, column: number) =>
  tableOn(page).locator(`[data-press-write-cell="${row}:${column}"]`);
const writePopup = (page: Page, id: string) =>
  page.locator(`[data-preview-popup="${id}"][data-popup-kind="write"]`);

for (const theme of ["light", "dark"] as const)
  test(`a writable screen table cell writes the simulated value with two Enters in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme);
    // 書けるセルは値の列の 5 つだけ（見出し・機器・項目の列は枠なし）。
    await expect(tableOn(page).locator("[data-press-write]")).toHaveCount(5);
    const target = cell(page, 5, 2);
    await expect(target).toHaveAttribute("role", "button");
    await expect(target).toHaveAttribute("aria-label", "AO-01 出力 を書く");
    await expect(cell(page, 1, 2)).toHaveAttribute(
      "aria-label",
      "TIC-01 SV を書く",
    );
    // 表は機器の小窓の入口ではない。
    await expect(tableOn(page)).not.toHaveAttribute("role", "button");

    await target.click();
    const popup = writePopup(page, ao.id);
    await expect(popup).toBeVisible();
    await expect(popup).toContainText(`${ao.code} · ${ao.name}`);
    await expect(popup.locator("[data-press-write-heading]")).toHaveText(
      "出力",
    );
    const input = popup.getByRole("textbox");
    await expect(input).toBeFocused();
    await page.screenshot({
      path: test.info().outputPath(`table-cell-press-${theme}.png`),
    });

    // scale.decimals（1 桁）を超える桁は確認へ進まない。
    await input.fill("33.25");
    await input.press("Enter");
    await expect(popup.getByRole("alert")).toBeVisible();
    await expect(popup.locator("[data-press-write-confirm]")).toHaveCount(0);

    // 1 回目の Enter で確認、押しっぱなし（repeat）では送らない。
    await input.fill("33.5");
    await page.keyboard.down("Enter");
    const confirm = popup.locator("[data-press-write-confirm]");
    await expect(confirm).toContainText("→ 33.5");
    await expect(confirm.locator("[data-operation-simulated]")).toContainText(
      "模擬",
    );
    await expect(popup.getByRole("button", { name: "実行" })).toBeFocused();
    await page.keyboard.down("Enter");
    await page.keyboard.up("Enter");
    await expect(popup.locator("[data-press-write-result]")).toHaveCount(0);
    await expect(tableOn(page)).not.toContainText("33.5");
    // 確認の表示の後に押し下げた Enter で送る。成功は 1 秒後に閉じる。
    await page.keyboard.press("Enter");
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    await expect(popup).toHaveCount(0);
    await expect(tableOn(page)).toContainText("33.5");
    await expect(target).toBeFocused();

    // Esc では送らずに閉じる。
    await target.click();
    await expect(input).toHaveValue("33.5");
    await input.fill("12");
    await input.press("Enter");
    await expect(confirm).toContainText("33.5 → 12");
    await page.keyboard.press("Escape");
    await expect(popup).toHaveCount(0);
    await expect(tableOn(page)).toContainText("33.5");
  });

for (const theme of ["light", "dark"] as const)
  test(`a state cell of the screen table writes a chosen button in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme);
    const target = cell(page, 3, 2);
    await expect(target).toHaveAttribute("aria-label", "TIC-01 モード を書く");
    await target.click();
    const popup = writePopup(page, tic.id);
    await expect(popup).toBeVisible();
    await popup.getByRole("button", { name: "CAS", exact: true }).click();
    await expect(popup.locator("[data-press-write-confirm]")).toContainText(
      "CAS",
    );
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    await expect(popup).toHaveCount(0);
    await expect(tableOn(page)).toContainText("CAS");
  });
