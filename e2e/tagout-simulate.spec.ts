import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";

// 札掛け（docs/design/runtime/equipment-tagout.md §7・§8、#315 T3b）: Editor の
// 表示プレビューでは札の掛け外しは模擬（webview のメモリ）で、模擬の書込みも
// 模擬の札で止まる。server には触れない。
const linkedId = "0199f600-0000-7000-8000-000000000020";

/** The sample with `write` on the motor type's slots (as operation-simulate). */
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
  test(`a simulated tag stops the faceplate's rows in ${theme}`, async ({
    page,
  }) => {
    const rows = await start(page, theme);
    const run = rows.getByRole("button", { name: "運転", exact: true });
    await expect(run).toBeEnabled();

    await rows.getByRole("button", { name: "札を掛ける" }).click();
    const place = page.getByRole("dialog", { name: "札を掛ける" });
    await expect(place.locator("[data-tagout-simulated]")).toContainText(
      "模擬",
    );
    await expect(place.locator("[data-tagout-note]")).toContainText(
      "この画面の模擬の書込みだけを止めます",
    );
    await expect(place.locator("[data-tagout-note]")).not.toContainText(
      "すべての端末",
    );
    await place.getByRole("textbox").fill("モーターの点検");
    await place.getByRole("button", { name: "掛ける" }).click();
    await expect(place).toBeHidden();

    const mark = rows.locator("[data-tagout-tag]");
    await expect(mark).toHaveAccessibleName("札: 未ログイン・モーターの点検");
    // 札の印は色だけに頼らず、札の形と文字で示す（§7）。
    await expect(mark.locator("svg.tag-shape")).toBeVisible();
    await expect(mark).toContainText("モーターの点検");
    await expect(rows.locator("[data-operation-disabled]")).toContainText(
      "操作禁止の札が掛かっています",
    );
    await expect(run).toBeDisabled();

    await mark.click();
    const remove = page.getByRole("dialog", { name: "札を外す" });
    await expect(remove).toContainText("この端末（模擬）");
    await expect(remove).toContainText("モーターの点検");
    await remove.getByRole("button", { name: "外す" }).click();
    await expect(remove).toBeHidden();
    await expect(run).toBeEnabled();
    await expect(rows.locator("[data-operation-disabled]")).toHaveCount(0);
  });

test("switching to edit and back clears the simulated tags", async ({
  page,
}) => {
  const rows = await start(page, "light");
  await rows.getByRole("button", { name: "札を掛ける" }).click();
  const place = page.getByRole("dialog", { name: "札を掛ける" });
  await place.getByRole("textbox").fill("点検");
  await place.getByRole("button", { name: "掛ける" }).click();
  await expect(rows.locator("[data-tagout-tag]")).toBeVisible();

  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await mainCanvas(page).locator(`g[data-object-id="${linkedId}"]`).click();
  const again = page.getByRole("region", { name: "機器の操作" });
  await expect(again.getByRole("button", { name: "札を掛ける" })).toBeVisible();
  await expect(
    again.getByRole("button", { name: "運転", exact: true }),
  ).toBeEnabled();
});
