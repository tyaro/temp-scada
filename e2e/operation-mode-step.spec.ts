import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";

// 計器の小窓 F1b-2（docs/design/runtime/instrument-faceplate.md「モードの強調」
// 「増減」）: Editor の表示プレビューの模擬の書込みで、今の値のボタンが選択中に
// なり、▲▼ が入力欄を刻みだけ変える（書くのは「設定」から）。
const linkedId = "0199f600-0000-7000-8000-000000000020";

/** The sample with mode buttons on `running` and a stepped input on `current`. */
function operationProject() {
  const project = structuredClone(sample) as any;
  for (const type of project.equipmentTypes)
    for (const slot of type.slots)
      if (slot.name === "running")
        slot.write = {
          label: "運転指令",
          buttons: [
            { label: "運転", value: true },
            { label: "停止", value: false },
          ],
        };
      else if (slot.name === "current") {
        slot.scale = { min: 0, max: 100, decimals: 1 };
        slot.write = {
          label: "電流 設定",
          input: { min: 0, max: 100, step: 0.5 },
        };
      }
  return project;
}

async function start(page: Page, theme: string) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await chooseTheme(page, theme);
  await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "operation.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(operationProject())),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await mainCanvas(page).locator(`g[data-object-id="${linkedId}"]`).click();
  return page.getByRole("region", { name: "機器の操作" });
}

for (const theme of ["light", "dark"])
  test(`mode buttons show the Good value and ▲▼ step the input in ${theme}`, async ({
    page,
  }) => {
    const rows = await start(page, theme);
    const running = rows.locator("[data-operation-slot='running']");
    const run = running.getByRole("button", { name: "運転", exact: true });
    const stop = running.getByRole("button", { name: "停止", exact: true });
    const dialog = page.getByRole("dialog", { name: "操作の確認" });

    // 模擬の書込みで今の値が Good の true になると「運転」が選択中。
    await run.click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(running.locator(".value")).toContainText("SIM · true");
    await expect(run).toHaveAttribute("aria-pressed", "true");
    await expect(stop).toHaveAttribute("aria-pressed", "false");
    // 選択中の塗りは地の色と違う（両テーマで見える）。
    const fill = (locator: typeof run) =>
      locator.evaluate((element) => getComputedStyle(element).backgroundColor);
    expect(await fill(run)).not.toBe(await fill(stop));
    // 選択中のボタンも押せる（同じ値の書き直し）。
    await expect(run).toBeEnabled();
    await stop.click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(running.locator(".value")).toContainText("SIM · false");
    await expect(stop).toHaveAttribute("aria-pressed", "true");
    await expect(run).toHaveAttribute("aria-pressed", "false");

    // ▲▼ は入力欄を刻み（0.5、小数 1 桁）だけ変え、端で止める。盤面の数値の行
    // （#311 F4b）を押すと、その行の下に入力と ▲▼ が開く。
    const currentRow = rows.locator('[data-faceplate-number="current"]');
    await currentRow.getByRole("button", { expanded: false }).click();
    const current = currentRow.locator("[data-operation-slot='current']");
    const box = current.getByRole("textbox");
    const up = current.getByRole("button", { name: "電流 設定を増やす" });
    const down = current.getByRole("button", { name: "電流 設定を減らす" });
    await box.fill("12.3");
    await up.click();
    await expect(box).toHaveValue("12.8");
    await down.click();
    await down.click();
    await expect(box).toHaveValue("11.8");
    await box.fill("99.8");
    await up.click();
    await expect(box).toHaveValue("100.0");
    await up.click();
    await expect(box).toHaveValue("100.0");
    await box.fill("0.3");
    await down.click();
    await expect(box).toHaveValue("0.0");

    // 誤りの入力は増減せず、今の入力の誤りの文を出す。
    await box.fill("12.34");
    await up.click();
    await expect(box).toHaveValue("12.34");
    await expect(box).toHaveAttribute("aria-invalid", "true");
    await expect(current.getByRole("alert")).toBeVisible();
    await box.fill("200");
    await down.click();
    await expect(box).toHaveValue("200");
    await expect(current.getByRole("alert")).toBeVisible();

    // 書くのは今までどおり「設定」→ 確認 →「実行」。
    await box.fill("12.3");
    await up.click();
    await expect(current.getByRole("alert")).toHaveCount(0);
    await current.getByRole("button", { name: "設定", exact: true }).click();
    await expect(
      dialog.locator("[data-operation-confirm-value]"),
    ).toContainText("12.8");
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(currentRow.locator(".value")).toContainText("12.8");

    // 入力欄が空なら今の Good の値（12.8）から。
    await box.fill("");
    await down.click();
    await expect(box).toHaveValue("12.3");
  });
