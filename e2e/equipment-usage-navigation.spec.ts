import { savedProject as expectedSavedProject } from "./helpers/project-files";
import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/symbol-slots.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  openEquipmentLedger,
} from "./helpers/designer";

// 図面の使用先は機器台帳から開く（機器の小窓は 2026-12-05 に盤面だけになった）。
async function openUsages(
  page: Page,
  equipment: { code: string; name: string },
) {
  await openEquipmentLedger(page);
  const library = page.getByRole("region", { name: "機器台帳", exact: true });
  await library
    .getByRole("button", {
      name: `${equipment.code} · ${equipment.name}`,
      exact: true,
    })
    .click();
  return library.getByRole("region", { name: "機器の使用先", exact: true });
}
for (const theme of ["light", "dark"] as const)
  test(`the ledger navigates to a hidden locked usage without changing it in ${theme}`, async ({
    page,
  }) => {
    const project: any = structuredClone(sample);
    const hidden = structuredClone(project.screens[0].objects[0]);
    hidden.id = "0199ff60-0000-7000-8000-000000000001";
    hidden.name = "隠れたポンプ";
    hidden.visible = false;
    hidden.locked = true;
    project.screens.push({
      id: "0199ff60-0000-7000-8000-000000000002",
      name: "別の設備画面",
      width: 960,
      height: 540,
      background: "#ffffff",
      folders: [],
      groups: [],
      objects: [hidden],
    });
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
      name: "usage.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project)),
    });
    const usage = await openUsages(page, project.equipment[0]);
    await expect(usage.getByRole("button")).toHaveCount(2);
    const hiddenUsage = usage.getByTitle(`配置ID: ${hidden.id}`);
    await expect(hiddenUsage).toContainText("非表示");
    await hiddenUsage.click();
    await expect(
      page.locator(`button[data-layer-id="${hidden.id}"]`),
    ).toHaveAttribute("aria-pressed", "true");
    await expect(
      page.getByRole("button", { name: "配置を再表示", exact: true }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "ロックを解除", exact: true }),
    ).toBeVisible();
    await expect(
      page.locator(`.sheet > svg [data-object-id="${hidden.id}"]`),
    ).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "元に戻す", exact: true }),
    ).toBeDisabled();
    const pending = page.waitForEvent("download");
    await fileCommand(page, "Project を保存");
    expect(
      JSON.parse(await readFile((await (await pending).path())!, "utf8")),
    ).toEqual(expectedSavedProject(project));
  });
test("opening a grouped usage selects the whole geometric group without editing it", async ({
  page,
}) => {
  const project: any = structuredClone(sample);
  const screen = project.screens[0];
  screen.groups = [
    {
      id: "0199ff62-0000-7000-8000-000000000001",
      name: "ポンプ組",
      memberIds: [screen.objects[0].id, screen.objects[2].id],
    },
  ];
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "group-usage.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  const usage = await openUsages(page, project.equipment[0]);
  await usage.getByTitle(`配置ID: ${screen.objects[0].id}`).click();
  await expect(page.getByLabel("グループ名", { exact: true })).toHaveValue(
    "ポンプ組",
  );
  await expect(
    page.getByRole("button", { name: "グループ解除", exact: true }),
  ).toBeEnabled();
  await expect(
    page.getByRole("button", { name: "元に戻す", exact: true }),
  ).toBeDisabled();
  const pending = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  expect(
    JSON.parse(await readFile((await (await pending).path())!, "utf8")),
  ).toEqual(expectedSavedProject(project));
});
