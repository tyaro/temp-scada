import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// #312 W1b（docs/design/runtime/screen-write-entry.md §5.1）: 表示プレビューで
// `press: "write"` の要素を押すと、押した位置の近くに入力の小窓が開き、
// Enter 2 回（別々の押し下げ）で模擬の書込み（O3c-2）になる。

/** 計器のサンプルの「計器の値」の値の Text（pv）に press: "write" を足す。 */
function pressProject() {
  const project = structuredClone(sample) as any;
  const symbol = project.symbols.find((item: any) => item.name === "計器の値");
  symbol.objects.find(
    (item: any) => item.shape.slotBinding?.slotName === "pv",
  ).shape.press = "write";
  return project;
}
const equipment = (code: string) =>
  sample.equipment.find((item) => item.code === code)!;
const placementOf = (code: string) =>
  (sample.screens[0].objects as any[]).find(
    (object) =>
      object.shape.type === "symbol" &&
      object.shape.equipmentId === equipment(code).id,
  )!;
const ao = equipment("AO-01");

async function open(page: Page, theme: string) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await chooseTheme(page, theme);
  await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
  await openProject(page, {
    name: "press.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(pressProject())),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
}
const placement = (page: Page, code: string) =>
  mainCanvas(page).locator(`g[data-object-id="${placementOf(code).id}"]`);
const writePopup = (page: Page) =>
  page.locator(`[data-preview-popup="${ao.id}"][data-popup-kind="write"]`);

for (const theme of ["light", "dark"] as const)
  test(`press write opens the entry and two Enters write the simulated value in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme);
    const target = placement(page, "AO-01").locator('[data-press-write="pv"]');
    await expect(target).toHaveAttribute("role", "button");
    await expect(target).toHaveAttribute("aria-label", "AO-01 出力 を書く");
    // write の無い slot（TIC-01 の pv）には枠が無い。
    await expect(
      placement(page, "TIC-01").locator("[data-press-write]"),
    ).toHaveCount(0);

    await target.click();
    const popup = writePopup(page);
    await expect(popup).toBeVisible();
    await expect(popup).toContainText(`${ao.code} · ${ao.name}`);
    await expect(popup.locator("[data-press-write-heading]")).toHaveText(
      "出力",
    );
    await expect(popup.locator("[data-press-write-range]")).toHaveText(
      "0〜100 %",
    );
    // 押した要素の近く（下か上）に開く。
    const box = (await target.boundingBox())!;
    await expect
      .poll(async () => {
        const frame = (await popup.boundingBox())!;
        return Math.min(
          Math.abs(frame.y - (box.y + box.height)),
          Math.abs(frame.y + frame.height - box.y),
        );
      })
      .toBeLessThan(12);
    const input = popup.getByRole("textbox");
    await expect(input).toBeFocused();
    await page.screenshot({
      path: test.info().outputPath(`press-write-${theme}.png`),
    });

    // 範囲の外は確認へ進まない。
    await input.fill("120");
    await input.press("Enter");
    await expect(popup.getByRole("alert")).toHaveText("値が範囲の外です");
    await expect(popup.locator("[data-press-write-confirm]")).toHaveCount(0);

    // 1 回目の Enter で確認の表示、押しっぱなし（repeat）では送らない。
    await input.fill("42.5");
    await page.keyboard.down("Enter");
    const confirm = popup.locator("[data-press-write-confirm]");
    await expect(confirm).toContainText("→ 42.5");
    await expect(confirm.locator("[data-operation-simulated]")).toContainText(
      "模擬",
    );
    const execute = popup.getByRole("button", { name: "実行" });
    await expect(execute).toBeFocused();
    await page.keyboard.down("Enter");
    await page.keyboard.down("Enter");
    await page.keyboard.up("Enter");
    await expect(popup.locator("[data-press-write-result]")).toHaveCount(0);
    await expect(placement(page, "AO-01")).not.toContainText("42.5");
    // 確認の後に入力を変えると確認は消える。戻して確認し直す。
    await input.fill("42.50");
    await expect(confirm).toHaveCount(0);
    await input.fill("42.5");
    await input.press("Enter");
    await expect(execute).toBeFocused();
    // 確認の表示の後に押し下げた Enter で送る。成功は 1 秒後に閉じる。
    await page.keyboard.press("Enter");
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    await expect(popup).toHaveCount(0);
    await expect(placement(page, "AO-01")).toContainText("42.5");
    await expect(target).toBeFocused();

    // 押し直すと現在値で埋まる。Esc では送らずに閉じる。
    await target.click();
    await expect(input).toHaveValue("42.5");
    await expect(input).toBeFocused();
    await page.keyboard.type("10");
    await input.press("Enter");
    await expect(confirm).toContainText("42.5 → 10");
    await page.keyboard.press("Escape");
    await expect(popup).toHaveCount(0);
    await expect(placement(page, "AO-01")).toContainText("42.5");
    // 「取消」も送らずに閉じる。
    await target.press("Enter");
    await expect(input).toBeFocused();
    await input.fill("11");
    await input.press("Enter");
    await popup.getByRole("button", { name: "取消" }).click();
    await expect(popup).toHaveCount(0);
    await expect(placement(page, "AO-01")).toContainText("42.5");
  });

for (const theme of ["light", "dark"] as const)
  test(`a press element whose slot has no write opens the equipment popup in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme);
    const tic = equipment("TIC-01");
    const value = sample.symbols
      .find((item) => item.name === "計器の値")!
      .objects.find((item: any) => item.shape.slotBinding?.slotName === "pv")!;
    await placement(page, "TIC-01")
      .locator(`[data-symbol-child-id="${value.id}"]`)
      .click();
    await expect(
      page.locator(
        `[data-preview-popup="${tic.id}"][data-popup-kind="equipment"]`,
      ),
    ).toBeVisible();
    await expect(page.locator('[data-popup-kind="write"]')).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(page.locator("[data-preview-popup]")).toHaveCount(0);
    // 書ける要素の外（機器番号）を押すと、書ける配置でも機器の小窓。
    const code = sample.symbols
      .find((item) => item.name === "計器の値")!
      .objects.find((item: any) => item.shape.equipmentProperty)!;
    await placement(page, "AO-01")
      .locator(`[data-symbol-child-id="${code.id}"]`)
      .click();
    await expect(
      page.locator(
        `[data-preview-popup="${ao.id}"][data-popup-kind="equipment"]`,
      ),
    ).toBeVisible();
    await expect(writePopup(page)).toHaveCount(0);
  });
