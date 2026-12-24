import { test, expect } from "@playwright/test";
import minimal from "../examples/minimal.project.json" with { type: "json" };
import { chooseTheme, mainCanvas, selectPanel } from "./helpers/designer";
import {
  downloadBytes,
  downloadProject,
  openProject,
} from "./helpers/project-files";

// 矩形の形（#344）: Inspector での変更・取り消し・保存と、部品パレットからの挿入。
const rect = minimal.screens[0].objects[0];
for (const theme of ["light", "dark"])
  test(`矩形の形を Inspector で変え、端子と箱をパレットから置く（${theme}）`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.goto("/");
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "form.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(minimal)),
    });
    await chooseTheme(page, theme);
    await selectPanel(page, "レイヤー");
    await page.locator(`button[data-layer-id="${rect.id}"]`).click();
    const form = page.getByRole("form", { name: "矩形の形", exact: true });
    const kind = form.getByRole("combobox", { name: "矩形の形", exact: true });
    const ratio = form.getByLabel("角の丸み（%）", { exact: true });
    const inset = form.getByLabel("縦線の位置", { exact: true });
    const apply = form.getByRole("button", { name: "形を適用" });
    const drawn = mainCanvas(page).locator(`[data-object-id="${rect.id}"]`);
    await expect(kind).toHaveValue("none");
    await expect(ratio).toBeHidden();
    await expect(inset).toBeHidden();

    await kind.selectOption("rounded");
    await expect(ratio).toHaveValue("50");
    await ratio.fill("25");
    await apply.click();
    const radius = Math.min(rect.width!, rect.height!) * 0.25;
    await expect(drawn.locator(`rect[rx="${radius}"]`)).toHaveCount(1);

    await kind.selectOption("sideLines");
    await expect(ratio).toBeHidden();
    await expect(form.getByText("枠線を「あり」にすると出ます")).toBeVisible();
    await inset.fill("10");
    await apply.click();
    await expect(drawn.locator(`rect[rx="${radius}"]`)).toHaveCount(0);
    const saved: any = JSON.parse(
      (await downloadBytes(await downloadProject(page))).toString(),
    );
    expect(
      saved.screens[0].objects.find((o: any) => o.id === rect.id).shape.form,
    ).toEqual({ type: "sideLines", inset: 10 });

    // 取り消すと、欄も前の形に戻る。
    await page.keyboard.press("Control+z");
    await expect(drawn.locator(`rect[rx="${radius}"]`)).toHaveCount(1);
    await expect(kind).toHaveValue("rounded");
    await expect(ratio).toHaveValue("25");

    await selectPanel(page, "部品");
    const canvas = mainCanvas(page);
    await page.getByRole("button", { name: "端子を追加", exact: true }).click();
    await expect(canvas.locator('rect[rx="28"]')).toHaveCount(1);
    await page
      .getByRole("button", { name: "両脇に縦線の箱を追加", exact: true })
      .click();
    await expect(canvas.locator("[data-side-lines]")).toHaveAttribute(
      "d",
      "M12 0V56M148 0V56",
    );
  });
