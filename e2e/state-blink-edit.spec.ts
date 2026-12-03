import { test, expect, type Page } from "@playwright/test";
import slots from "../examples/symbol-slots.project.json" with { type: "json" };
import presentation from "../examples/read-presentation.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  openEquipmentLedger,
  selectPanel,
} from "./helpers/designer";
import { readFile } from "node:fs/promises";

// 状態の点滅の編集欄（#310 第2段）。仕様: docs/design/graphics/bool-text-colors.md の「点滅」。

async function open(page: Page, theme: string, project: unknown) {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await chooseTheme(page, theme);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "state-blink-edit.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
}
async function saved(page: Page) {
  const pending = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await pending).path())!, "utf8"));
}

for (const theme of ["light", "dark"] as const) {
  test(`an equipment-type state row and the otherwise row blink in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme, slots);
    await openEquipmentLedger(page);
    const library = page.getByRole("region", { name: "機器台帳", exact: true });
    await library
      .getByRole("button", { name: "機器種別", exact: true })
      .click();
    const editor = page.getByRole("region", {
      name: "機器種別の編集",
      exact: true,
    });
    await editor.getByLabel("種別名", { exact: true }).fill("点滅モータ");
    await editor
      .getByRole("button", { name: "読取slotを追加", exact: true })
      .click();
    const slot = editor.locator("[data-equipment-type-slot]").first();
    await slot.getByLabel("slot名", { exact: true }).fill("mode");
    await slot.getByLabel("slot型", { exact: true }).selectOption("state");
    await slot.getByRole("button", { name: "例を入れる", exact: true }).click();
    // 行3（故障）は 2 色、該当なしは薄く点滅させる。
    await slot.getByLabel("行3の点滅", { exact: true }).selectOption("color");
    const second = slot.getByLabel("行3の点滅の2つめの色", { exact: true });
    await expect(second).toHaveValue("#fde047");
    await second.fill("#ffffff");
    await slot
      .getByLabel("該当なしの点滅", { exact: true })
      .selectOption("fade");
    await expect(
      slot.getByLabel("該当なしの点滅の2つめの色", { exact: true }),
    ).toHaveCount(0);
    await page.screenshot({
      path: test.info().outputPath(`state-blink-edit-type-${theme}.png`),
    });
    await editor
      .getByRole("button", { name: "機器種別を作成", exact: true })
      .click();
    await expect(
      editor.getByRole("button", { name: "機器種別を適用", exact: true }),
    ).toBeVisible();
    const data = await saved(page);
    const type = data.equipmentTypes.find(
      (item: any) => item.name === "点滅モータ",
    );
    expect(type.slots[0].stateDisplay).toEqual({
      source: "value",
      rows: [
        { match: 0, text: "停止", color: "#64748b" },
        { match: 1, text: "運転", color: "#16a34a" },
        {
          match: 2,
          text: "故障",
          color: "#dc2626",
          blink: true,
          blinkColor: "#ffffff",
        },
      ],
      otherwise: { text: "不明", color: "#f59e0b", blink: true },
    });
  });

  test(`a screen Text's bool display rows blink and stop blinking in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme, presentation);
    const bound = presentation.screens[0].objects[6];
    await selectPanel(page, "レイヤー");
    await page.locator(`button[data-layer-id="${bound.id}"]`).click();
    const form = page.getByRole("form", { name: "bool の表示", exact: true });
    await form
      .getByLabel("bool の表示を使う", { exact: true })
      .selectOption("enabled");
    await form.getByLabel("true の文字", { exact: true }).fill("故障");
    await form.getByLabel("true の色", { exact: true }).fill("#dc2626");
    const trueSecond = form.getByLabel("true の点滅の2つめの色", {
      exact: true,
    });
    const falseSecond = form.getByLabel("false の点滅の2つめの色", {
      exact: true,
    });
    // 2つめの色は「色 ⇄ 2つめの色」を選んだ行だけ操作できる。
    await expect(trueSecond).toBeHidden();
    await expect(falseSecond).toBeHidden();
    await form.getByLabel("true の点滅", { exact: true }).selectOption("color");
    await expect(trueSecond).toBeVisible();
    await expect(trueSecond).toHaveValue("#fde047");
    await trueSecond.fill("#ffffff");
    // 薄くへ切り替えると隠れ、2 色へ戻すと選んだ色が戻る。
    await form.getByLabel("true の点滅", { exact: true }).selectOption("fade");
    await expect(trueSecond).toBeHidden();
    await form.getByLabel("true の点滅", { exact: true }).selectOption("color");
    await expect(trueSecond).toHaveValue("#ffffff");
    await form.getByLabel("false の点滅", { exact: true }).selectOption("fade");
    await expect(falseSecond).toBeHidden();
    await page.screenshot({
      path: test.info().outputPath(`state-blink-edit-text-${theme}.png`),
    });
    const apply = form.getByRole("button", {
      name: "bool の表示を適用",
      exact: true,
    });
    await apply.click();
    let data = await saved(page);
    expect(data.screens[0].objects[6].shape.boolDisplay).toEqual({
      true: {
        text: "故障",
        color: "#dc2626",
        blink: true,
        blinkColor: "#ffffff",
      },
      false: { text: "停止", color: "#64748b", blink: true },
      unknownColor: "#d97706",
    });
    // 選び直すと保存した点滅が欄に戻り、「点滅しない」で外せる。
    await page
      .locator(
        `button[data-layer-id="${presentation.screens[0].objects[1].id}"]`,
      )
      .click();
    await page.locator(`button[data-layer-id="${bound.id}"]`).click();
    await expect(form.getByLabel("true の点滅", { exact: true })).toHaveValue(
      "color",
    );
    await expect(trueSecond).toBeVisible();
    await expect(trueSecond).toHaveValue("#ffffff");
    await form.getByLabel("true の点滅", { exact: true }).selectOption("none");
    await expect(trueSecond).toBeHidden();
    await apply.click();
    data = await saved(page);
    expect(data.screens[0].objects[6].shape.boolDisplay.true).toEqual({
      text: "故障",
      color: "#dc2626",
    });
  });
}
