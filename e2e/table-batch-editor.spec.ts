import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  mainCanvas,
  selectPanel,
} from "./helpers/designer";

// #312 W4b（docs/design/runtime/screen-write-entry.md §6）: 画面直下の表に
// Inspector で行を選ぶ列と一括のボタンを付けて適用すると保存の形に入り、表示
// プレビューで選べる行のチェックの箱と表の下端の一括のボタンが描かれる。
// 押下・確認の小窓は W4c。

const tic = sample.equipment.find((item) => item.code === "TIC-01")!;

async function savedProject(page: Page) {
  const waiting = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await waiting).path())!, "utf8"));
}

async function apply(page: Page) {
  await page
    .locator('form[data-editor-form="object"]')
    .getByRole("button", { name: "変更を適用" })
    .click();
}

for (const theme of ["light", "dark"] as const)
  test(`a screen table gets a select column and batch buttons in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await fileCommand(page, "計器のサンプルを開く");
    await selectPanel(page, "部品");
    const palette = page.getByRole("region", {
      name: "部品パレット",
      exact: true,
    });
    await palette.getByRole("searchbox", { name: "部品を検索" }).fill("工程表");
    await palette
      .getByRole("button", { name: "表を追加", exact: true })
      .click();

    // 2 行目に機器の slot のセルを置いて、選べる行にする。
    const states = page.getByRole("region", { name: "セルの状態表示" });
    await states
      .getByRole("combobox", { name: "状態表示のセル", exact: true })
      .selectOption({ label: "2:3 · （値なし）" });
    await states
      .getByRole("combobox", { name: "セルの機器", exact: true })
      .selectOption(tic.id);
    await states
      .getByRole("combobox", { name: "セルの機器のslot", exact: true })
      .selectOption("mode");
    await apply(page);

    const batch = page.getByRole("region", { name: "行を選んで一括" });
    const column = batch.getByRole("combobox", {
      name: "行を選ぶ列",
      exact: true,
    });
    // 機器の slot のセルのある列は選べない（W4a の検査で拒まれる）。
    await expect(column.locator('option[value="2"]')).toHaveAttribute(
      "disabled",
      "",
    );
    await column.selectOption("0");
    // 列を付けると、候補の最初の slot で一括のボタンを 1 つ足す。
    await expect(
      batch.getByRole("combobox", { name: "一括のボタン1のslot" }),
    ).toHaveValue("mode");
    await batch
      .getByRole("textbox", { name: "一括のボタン1の見出し" })
      .fill("手動にする");
    await batch.getByRole("button", { name: "一括のボタンを足す" }).click();
    await batch
      .getByRole("combobox", { name: "一括のボタン2の書くボタン" })
      .selectOption({ label: "2: AUTO" });
    await batch
      .getByRole("textbox", { name: "一括のボタン2の見出し" })
      .fill("自動にする");
    await apply(page);

    const saved = (await savedProject(page)).screens[0].objects.at(-1);
    expect(saved.shape.select).toEqual({ column: 0 });
    expect(saved.shape.actions).toEqual([
      { label: "手動にする", slotName: "mode", buttonIndex: 0 },
      { label: "自動にする", slotName: "mode", buttonIndex: 1 },
    ]);

    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const table = mainCanvas(page).locator(`[data-object-id="${saved.id}"]`);
    // チェックは選べる行（機器の slot のセルのある 2 行目）の選択の列にだけ描く。
    await expect(table.locator("[data-table-select-box]")).toHaveCount(1);
    await expect(
      table.locator('[data-table-cell="1:0"] [data-table-select-box]'),
    ).toBeVisible();
    const buttons = table.locator("[data-table-action]");
    await expect(buttons).toHaveCount(2);
    await expect(buttons.nth(0)).toContainText("手動にする");
    await expect(buttons.nth(1)).toContainText("自動にする");
    await expect(buttons.nth(0)).toHaveAttribute("aria-disabled", "true");
    // ボタンは表の格子の下（配置の矩形の中）に並ぶ。
    const cellBox = (await table
      .locator('[data-table-cell="2:0"]')
      .boundingBox())!;
    const buttonBox = (await buttons.nth(0).boundingBox())!;
    expect(buttonBox.y).toBeGreaterThanOrEqual(cellBox.y + cellBox.height - 1);
  });

// #474 レビュー: 幅の狭い表に長い見出しのボタンを並べると、Editor で警告する
// （保存は拒まない）。表を広げると消える。
for (const theme of ["light", "dark"] as const)
  test(`batch button labels wider than the table warn in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await fileCommand(page, "計器のサンプルを開く");
    await selectPanel(page, "部品");
    const palette = page.getByRole("region", {
      name: "部品パレット",
      exact: true,
    });
    await palette.getByRole("searchbox", { name: "部品を検索" }).fill("工程表");
    await palette
      .getByRole("button", { name: "表を追加", exact: true })
      .click();
    const states = page.getByRole("region", { name: "セルの状態表示" });
    await states
      .getByRole("combobox", { name: "状態表示のセル", exact: true })
      .selectOption({ label: "2:3 · （値なし）" });
    await states
      .getByRole("combobox", { name: "セルの機器", exact: true })
      .selectOption(tic.id);
    await states
      .getByRole("combobox", { name: "セルの機器のslot", exact: true })
      .selectOption("mode");
    await apply(page);

    const form = page.locator('form[data-editor-form="object"]');
    const batch = page.getByRole("region", { name: "行を選んで一括" });
    await batch
      .getByRole("combobox", { name: "行を選ぶ列", exact: true })
      .selectOption("0");
    await batch
      .getByRole("textbox", { name: "一括のボタン1の見出し" })
      .fill("運転時間をリセット");
    for (let n = 2; n <= 4; n++)
      await batch.getByRole("button", { name: "一括のボタンを足す" }).click();
    const warning = batch.locator("[data-table-action-overflow]");
    await form.getByRole("textbox", { name: "幅", exact: true }).fill("160");
    await expect(warning).toContainText("ボタンの見出しが切れます");
    await expect(warning).toContainText("運転時間をリセット");
    // 表を広げると消える。
    await form.getByRole("textbox", { name: "幅", exact: true }).fill("900");
    await expect(warning).toHaveCount(0);
    // 見出しを短くしても消える。
    await form.getByRole("textbox", { name: "幅", exact: true }).fill("160");
    await expect(warning).toHaveCount(1);
    for (let n = 1; n <= 4; n++)
      await batch
        .getByRole("textbox", { name: `一括のボタン${n}の見出し` })
        .fill("OK");
    await expect(warning).toHaveCount(0);
  });
