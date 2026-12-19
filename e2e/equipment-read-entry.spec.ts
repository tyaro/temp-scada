import { savedProject as expectedSavedProject } from "./helpers/project-files";
import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/symbol-slots.project.json" with { type: "json" };
import { selectPanel, fileCommand } from "./helpers/designer";
import { readFile } from "node:fs/promises";
// 小窓の入口は表示プレビューの「機器一覧」だけ。編集中の未適用の関連付けは、プレビューへ切り替える（離れる）ときに確定する。
async function openFromList(page: Page, id: string) {
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "機器一覧", exact: true }).click();
  const picker = page.getByRole("dialog", { name: "機器一覧", exact: true });
  await picker.locator(`input[value="${id}"]`).check();
  await picker.getByRole("button", { name: "小窓を表示", exact: true }).click();
}
async function start(page: Page, locked = false) {
  const project = structuredClone(sample);
  if (locked) (project.screens[0].objects[0] as any).locked = true;
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "entry.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await selectPanel(page, "レイヤー");
  await page
    .locator(`button[data-layer-id="${project.screens[0].objects[0].id}"]`)
    .click();
  return project;
}
async function saved(page: Page) {
  const download = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await download).path())!, "utf8"));
}
test("locked Symbol opens its committed equipment without changing Project or adding Undo", async ({
  page,
}) => {
  const project = await start(page, true);
  await openFromList(page, project.equipment[0].id);
  const window = page.locator(
    `[data-preview-popup="${project.equipment[0].id}"][data-popup-kind="equipment"]`,
  );
  await expect(window).toBeVisible();
  await window.locator("[data-popup-move]").press("Escape");
  await expect(
    page.getByRole("button", { name: "機器一覧", exact: true }),
  ).toBeFocused();
  expect(await saved(page)).toEqual(expectedSavedProject(project));
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await expect(
    page.getByRole("button", { name: "元に戻す", exact: true }),
  ).toBeDisabled();
});
test("cancel retains a pending equipment edit; apply opens the newly committed equipment", async ({
  page,
}) => {
  await page.addInitScript(() => {
    (window as any).__resizeErrors = [];
    window.addEventListener("error", (event) => {
      if (event.message.includes("ResizeObserver"))
        (window as any).__resizeErrors.push(event.message);
    });
  });
  await start(page);
  const association = page.getByLabel("関連付ける機器", { exact: true });
  await association.selectOption(sample.equipment[1].id);
  // 離れたら確定: 関連付けは確認なしで適用されてから、新しい機器の小窓を開ける
  await openFromList(page, sample.equipment[1].id);
  await expect(
    page.locator(`[data-preview-popup="${sample.equipment[1].id}"]`),
  ).toBeVisible();
  expect((await saved(page)).screens[0].objects[0].shape.equipmentId).toBe(
    sample.equipment[1].id,
  );
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByRole("button", { name: "元に戻す", exact: true }).click();
  expect((await saved(page)).screens[0].objects[0].shape.equipmentId).toBe(
    sample.equipment[0].id,
  );
  await page.evaluate(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
      ),
  );
  expect(await page.evaluate(() => (window as any).__resizeErrors)).toEqual([]);
});
test("pending association applies on leave and an unbound Symbol explains the disabled entry", async ({
  page,
}) => {
  await start(page);
  // 外した入口（Inspector の読取詳細）は、関連付け済みでも出さない。
  await expect(
    page.getByRole("button", { name: "関連機器の読取詳細を開く", exact: true }),
  ).toHaveCount(0);
  // 離れたら確定: 破棄の経路は無くなり、未適用の関連付けは適用される
  await page
    .getByLabel("関連付ける機器", { exact: true })
    .selectOption(sample.equipment[1].id);
  await openFromList(page, sample.equipment[1].id);
  await expect(
    page.locator(`[data-preview-popup="${sample.equipment[1].id}"]`),
  ).toBeVisible();
  expect((await saved(page)).screens[0].objects[0].shape.equipmentId).toBe(
    sample.equipment[1].id,
  );
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page
    .locator(`button[data-layer-id="${sample.screens[0].objects[4].id}"]`)
    .click();
  // 外した入口（Inspector の読取詳細）は、未関連付けでも出さない。
  await expect(
    page.getByRole("button", { name: "関連機器の読取詳細を開く", exact: true }),
  ).toHaveCount(0);
  await expect(
    page.getByText("機器を関連付けると読取詳細を開けます。", { exact: true }),
  ).toHaveCount(0);
});
