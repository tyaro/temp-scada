import { test, expect, type Page } from "@playwright/test";
import { chooseTheme, mainCanvas, selectPanel } from "./helpers/designer";

const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
const palette = (page: Page) =>
  page.getByRole("region", { name: "部品パレット", exact: true });

// 論理図の記号の初期形（#313 P2）。分類「論理・フロー」の 7 つ（端子と縦線つきの箱は #344）のうち、記号の 5 つを置く。NOT は NOT と読める。
for (const theme of ["light", "dark"] as const)
  test(`logic symbols are placed from the palette category in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await button(page, "編集").click();
    await selectPanel(page, "部品");

    const category = palette(page).getByRole("region", {
      name: "論理・フロー",
      exact: true,
    });
    await expect(category).toBeVisible();
    await expect(category.getByRole("button", { name: /を追加$/ })).toHaveCount(
      7,
    );

    const canvas = mainCanvas(page);
    const before = await canvas.locator("[data-object-id]").count();
    const selected = canvas.locator('[data-selected="true"]');
    const labelText = () =>
      selected.locator("[data-shape-label] [data-text-content]");
    const polygon = () =>
      selected.locator("[data-object-rotation] polygon").first();

    // AND・OR は多角形で文字なし。
    await category.getByRole("button", { name: "AND を追加" }).click();
    await expect(polygon()).toHaveAttribute("points", /^0,0 50,0 /);
    await expect(selected.locator("[data-shape-label]")).toHaveCount(0);
    await category.getByRole("button", { name: "OR を追加" }).click();
    await expect(polygon()).toHaveAttribute("points", /^0,0 /);
    await expect(selected.locator("[data-shape-label]")).toHaveCount(0);

    // NOT は三角形で、中央に NOT と読める。
    await category.getByRole("button", { name: "NOT を追加" }).click();
    await expect(polygon()).toHaveAttribute("points", "0,0 100,50 0,100");
    await expect(labelText()).toHaveText("NOT");

    // SET／RESET は S と R（間に空行 2 つ）、タイマは T。どちらも矩形。
    await category.getByRole("button", { name: "SET／RESET を追加" }).click();
    const frame = selected.locator("[data-object-rotation] rect").first();
    await expect(frame).toBeVisible();
    await expect
      .poll(async () =>
        (await labelText().allTextContents()).filter((t) => t.trim() !== ""),
      )
      .toEqual(["S", "R"]);
    // S と R の中心が、左辺の入力の接続点 25%・75% の高さに揃う（#313）。
    const box = (await frame.boundingBox())!;
    for (const [letter, ratio] of [
      ["S", 0.25],
      ["R", 0.75],
    ] as const) {
      const glyph = (await labelText()
        .filter({ hasText: new RegExp(`^${letter}$`) })
        .boundingBox())!;
      const center = (glyph.y + glyph.height / 2 - box.y) / box.height;
      expect(Math.abs(center - ratio), letter).toBeLessThan(0.06);
    }
    await category.getByRole("button", { name: "タイマを追加" }).click();
    await expect(labelText()).toHaveText("T");

    await expect(canvas.locator("[data-object-id]")).toHaveCount(before + 5);
  });
