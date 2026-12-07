import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import instrumentSample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import { chooseTheme, fileCommand, mainCanvas } from "./helpers/designer";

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

// 工程図の上の札の印と、画面の上の入力（#312）の押せない見た目（§7、#315 T4b）。
// 計器のサンプルで TIC-01 に模擬の札を掛け、Symbol の右上の印・設定値の表の
// TIC-01 のセル・選んで一括の行が押せない見た目になり、押すと理由が出ること。
const instrument = (code: string) =>
  instrumentSample.equipment.find((item) => item.code === code)!;
const instrumentObjects = instrumentSample.screens[0].objects as any[];
const placementOf = (equipmentId: string) =>
  instrumentObjects.find(
    (object) =>
      object.shape.type === "symbol" &&
      object.shape.equipmentId === equipmentId,
  )!;
const tableOf = (select: boolean) =>
  instrumentObjects.find(
    (object) =>
      object.shape.type === "table" && !!object.shape.select === select,
  )!;

for (const theme of ["light", "dark"])
  test(`a simulated tag marks the diagram and blocks the screen's inputs in ${theme}`, async ({
    page,
  }) => {
    const tic = instrument("TIC-01");
    const ao = instrument("AO-01");
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await fileCommand(page, "計器のサンプルを開く");
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const canvas = mainCanvas(page);
    const settings = canvas.locator(`g[data-object-id="${tableOf(false).id}"]`);
    const ticCell = settings.locator('[data-press-write-cell="1:2"]');
    const aoCell = settings.locator('[data-press-write-cell="5:2"]');
    await expect(ticCell).toHaveAttribute("aria-label", "TIC-01 SV を書く");
    await expect(canvas.locator("[data-diagram-tag]")).toHaveCount(0);
    await expect(ticCell).not.toHaveAttribute("aria-disabled", "true");

    await canvas
      .locator(`g[data-object-id="${placementOf(tic.id).id}"]`)
      .click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await rows.getByRole("button", { name: "札を掛ける" }).click();
    const place = page.getByRole("dialog", { name: "札を掛ける" });
    await place.getByRole("textbox").fill("調節計の点検");
    await place.getByRole("button", { name: "掛ける" }).click();
    await expect(place).toBeHidden();

    // 印は札の機器の Symbol だけに、札の形と「札」の文字で出る。
    const mark = canvas.locator("[data-diagram-tag]");
    await expect(mark).toHaveCount(1);
    await expect(mark).toHaveAttribute(
      "data-diagram-tag",
      placementOf(tic.id).id,
    );
    await expect(mark).toHaveAccessibleName("札: 未ログイン・調節計の点検");
    await expect(mark.locator("path.tag-body")).toBeVisible();
    await expect(mark.locator("text")).toHaveText("札");

    // 札の機器のセルは押せない見た目、ほかの機器のセルはそのまま。
    await expect(ticCell).toHaveAttribute("aria-disabled", "true");
    await expect(ticCell).toHaveAttribute("data-press-write-tagout", "");
    await expect(aoCell).not.toHaveAttribute("aria-disabled", "true");
    // 選んで一括の表でも、札の機器の行の箱が押せない見た目になる。
    const batch = canvas.locator(`g[data-object-id="${tableOf(true).id}"]`);
    await expect(batch.locator("[data-table-select-tagout]")).not.toHaveCount(
      0,
    );
    await page.screenshot({
      path: test.info().outputPath(`tagout-diagram-${theme}.png`),
    });

    // 押すと入力の小窓が開き、理由を出して書けない。
    // aria-disabled でも押せる（押すと理由を出す、§5.4）。
    await ticCell.click({ force: true });
    const popup = page.locator(
      `[data-preview-popup="${tic.id}"][data-popup-kind="write"]`,
    );
    await expect(popup.locator("[data-press-write-blocked]")).toContainText(
      "操作禁止の札が掛かっています",
    );
    await expect(popup.getByRole("textbox")).toBeDisabled();
    // 札の無い機器のセルは書ける。
    await aoCell.dispatchEvent("click");
    const aoPopup = page.locator(
      `[data-preview-popup="${ao.id}"][data-popup-kind="write"]`,
    );
    await expect(aoPopup.getByRole("textbox")).toBeEnabled();
    await expect(aoPopup.locator("[data-press-write-blocked]")).toHaveCount(0);
  });
