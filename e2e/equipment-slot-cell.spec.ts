import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  mainCanvas,
  selectPanel,
} from "./helpers/designer";

// #312 W3a（docs/design/runtime/screen-write-entry.md §4.3）: 画面直下の表の
// セルに Inspector で機器の slot を割り当てると、表示プレビューでその機器の
// slot の値（計器のサンプルの模擬値）が出る。押下は W3b。

const tic = sample.equipment.find((item) => item.code === "TIC-01")!;

async function savedProject(page: Page) {
  const waiting = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await waiting).path())!, "utf8"));
}

for (const theme of ["light", "dark"] as const)
  test(`a screen table cell shows the assigned equipment slot in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    // 計器のサンプルは採用したときだけ模擬の初期値（TIC-01 の pv は 72.4）を持つ。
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
      .selectOption({ label: "1:2 · （値なし）" });
    // 機器を選ぶまで slot と押下の欄は出さない。
    await expect(
      states.getByRole("combobox", { name: "セルの機器のslot", exact: true }),
    ).toHaveCount(0);
    await states
      .getByRole("combobox", { name: "セルの機器", exact: true })
      .selectOption(tic.id);
    const slot = states.getByRole("combobox", {
      name: "セルの機器のslot",
      exact: true,
    });
    await slot.selectOption("pv");
    await states
      .getByRole("checkbox", { name: "押すとその場で書く（セル）" })
      .check();
    await page
      .locator('form[data-editor-form="object"]')
      .getByRole("button", { name: "変更を適用" })
      .click();
    await expect(slot).toHaveValue("pv");

    const saved = (await savedProject(page)).screens[0].objects.at(-1);
    expect(saved.shape.cells[0][1]).toEqual({
      text: saved.shape.cells[0][1].text,
      equipmentSlot: { equipmentId: tic.id, slotName: "pv" },
      press: "write",
    });

    // slot を替えると押下の指定を外す（表示先を替えただけで書く先を移さない、#471 レビュー）。
    const press = states.getByRole("checkbox", {
      name: "押すとその場で書く（セル）",
    });
    await slot.selectOption("sv");
    await expect(press).not.toBeChecked();
    await slot.selectOption("pv");
    await page
      .locator('form[data-editor-form="object"]')
      .getByRole("button", { name: "変更を適用" })
      .click();
    await expect(press).not.toBeChecked();
    const resaved = (await savedProject(page)).screens[0].objects.at(-1);
    expect(resaved.shape.cells[0][1]).toEqual({
      text: resaved.shape.cells[0][1].text,
      equipmentSlot: { equipmentId: tic.id, slotName: "pv" },
    });

    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const cell = mainCanvas(page).locator(
      `[data-object-id="${saved.id}"] [data-table-cell="0:1"]`,
    );
    await expect(cell.locator("[data-table-text]")).toContainText("72.4");
    await expect(cell).toHaveAttribute("data-table-cell-state", "good");
    await expect(cell.locator("title")).toContainText("TIC-01 pv");
  });
