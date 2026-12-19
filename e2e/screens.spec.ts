import {
  addScreen,
  currentScreenAction,
  currentScreenMenuItem,
  fileCommand,
  selectPanel,
} from "./helpers/designer";
import type { Page } from "@playwright/test";
import { test, expect } from "@playwright/test";
import { readFile } from "node:fs/promises";

/** The active screen's context menu shows each item's limit. */
async function expectScreenItemsDisabled(page: Page, ...names: string[]) {
  for (const name of names) {
    await expect(await currentScreenMenuItem(page, name)).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    await page.keyboard.press("Escape");
  }
}
test("screen CRUD, history fallback and multiple-screen file round-trip", async ({
  page,
}) => {
  await page.goto("/");
  await expect(
    page.getByRole("button", { name: "画面を追加", exact: true }),
  ).toHaveCount(0);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const button = (name: string) =>
    page.getByRole("button", { name, exact: true });
  const screens = page.getByRole("navigation", { name: "画面一覧" });
  await expectScreenItemsDisabled(page, "画面を削除");
  await selectPanel(page, "プロジェクト");
  await addScreen(page);
  await expect(
    page
      .getByRole("img", { name: "画面 2", exact: true })
      .locator("[data-object-id]"),
  ).toHaveCount(0);
  await button("元に戻す").click();
  await expect(
    page.getByRole("img", { name: "プロセス画面", exact: true }),
  ).toBeVisible();
  await button("やり直す").click();
  await screens.getByRole("button", { name: "画面 2", exact: true }).click();
  await page.getByLabel("画面名", { exact: true }).fill("洗浄工程");
  await page.getByLabel("画面名の翻訳（英語）").fill("Wash station");
  await page.getByLabel("画面の幅", { exact: true }).fill("1200");
  await page.getByLabel("画面の高さ", { exact: true }).fill("700");
  await button("画面設定を適用").click();
  await expect(
    page.getByRole("img", { name: "洗浄工程", exact: true }),
  ).toHaveAttribute("viewBox", "0 0 1200 700");
  await selectPanel(page, "部品");
  await button("ポンプを追加").click();
  await button("配管を追加").click();
  await selectPanel(page, "プロジェクト");
  await currentScreenAction(page, "画面を複製");
  await expect(
    page
      .getByRole("img", { name: "洗浄工程 コピー", exact: true })
      .locator("[data-object-id]"),
  ).toHaveCount(2);
  const confirm = page.getByRole("dialog", { name: "画面を削除しますか" });
  await currentScreenAction(page, "画面を削除");
  // 確認を開いている間は、後ろの図面への編集ショートカットを通さない。
  await confirm
    .getByRole("button", { name: "キャンセル", exact: true })
    .focus();
  for (const key of ["Control+z", "Control+y", "Control+d"])
    await page.keyboard.press(key);
  await expect(confirm).toBeVisible();
  await confirm
    .getByRole("button", { name: "キャンセル", exact: true })
    .click();
  await expect(screens.locator("button[aria-pressed]")).toHaveCount(3);
  await expect(
    page
      .getByRole("img", { name: "洗浄工程 コピー", exact: true })
      .locator("[data-object-id]"),
  ).toHaveCount(2);
  await currentScreenAction(page, "画面を削除");
  await confirm.getByRole("button", { name: "削除", exact: true }).click();
  await expect(screens.locator("button[aria-pressed]")).toHaveCount(2);
  await expect(
    page.getByRole("img", { name: "プロセス画面", exact: true }),
  ).toBeVisible();
  await page.keyboard.press("Control+z");
  await expect(screens.locator("button[aria-pressed]")).toHaveCount(3);
  const downloading = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  const json = await readFile((await (await downloading).path())!, "utf8");
  const saved = JSON.parse(json);
  expect(saved.screens).toHaveLength(3);
  expect(saved.symbols).toHaveLength(1);
  expect(saved.screens[1].nameTranslations).toEqual({ en: "Wash station" });
  expect(saved.screens[2].nameTranslations).toEqual({ en: "Wash station" });
  expect(saved.screens[1].objects[0].id).not.toBe(
    saved.screens[2].objects[0].id,
  );
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "screens.json",
    mimeType: "application/json",
    buffer: Buffer.from(json),
  });
  await expect(button("元に戻す")).toBeDisabled();
  await button("表示プレビュー").click();
  for (const name of ["洗浄工程", "洗浄工程 コピー"]) {
    await selectPanel(page, "プロジェクト");
    await screens.getByRole("button", { name, exact: true }).click();
    await expect(
      page.getByRole("img", { name, exact: true }).locator("[data-object-id]"),
    ).toHaveCount(2);
  }
  await expect(
    page.getByRole("button", { name: /^操作：画面タブ：/ }),
  ).toHaveCount(0);
});
