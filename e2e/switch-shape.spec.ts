import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  mainCanvas,
  selectPanel,
} from "./helpers/designer";

// #312 W2a: 切替スイッチ（docs/design/runtime/screen-write-entry.md §4.2）。
// Symbol 定義の中に置いて保存でき、機器の配置では種別の slot の write.buttons
// の見出しを並べ、今の値（表示プレビューの模擬の書込み）のボタンを点ける。
const linkedId = "0199f600-0000-7000-8000-000000000020";

/**
 * サンプルの種別の `running` に操作のボタンを持たせる。`placed` なら定義に
 * `running` の切替スイッチを置いておく（W2b の押下の試験）。
 */
function switchProject(placed = false) {
  const project = structuredClone(sample) as any;
  if (placed)
    project.symbols[0].objects.push({
      id: "0199f6ab-0000-7000-8000-0000000000b1",
      order: 20,
      x: 10,
      y: 60,
      width: 140,
      height: 32,
      rotation: 0,
      fill: "#e5e7eb",
      shape: {
        type: "switch",
        slotBinding: { slotName: "running" },
        direction: "row",
        style: { fontSize: 12, fontWeight: "normal" },
      },
    });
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

async function open(page: Page, theme: string, placed = false) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await chooseTheme(page, theme);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "switch.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(switchProject(placed))),
  });
}

async function savedProject(page: Page) {
  const waiting = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await waiting).path())!, "utf8"));
}

for (const theme of ["light", "dark"] as const)
  test(`a switch placed in a Symbol definition lights the current button in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme);
    const palette = page.getByRole("region", {
      name: "部品パレット",
      exact: true,
    });
    // 画面の編集中は部品パレットに出さない。
    await selectPanel(page, "部品");
    await palette
      .getByRole("searchbox", { name: "部品を検索" })
      .fill("切替スイッチ");
    await expect(
      palette.getByRole("button", { name: "切替スイッチを追加", exact: true }),
    ).toHaveCount(0);

    await selectPanel(page, "プロジェクト");
    await page
      .getByRole("button", { name: "定義を編集", exact: true })
      .first()
      .click();
    await selectPanel(page, "部品");
    await palette
      .getByRole("searchbox", { name: "部品を検索" })
      .fill("切替スイッチ");
    await palette
      .getByRole("button", { name: "切替スイッチを追加", exact: true })
      .click();
    // 定義の編集中は機器が無いので、見出し（slot 名）だけの仮の表示。
    const placeholder = mainCanvas(page).locator(
      'g[data-switch][data-switch-state="placeholder"]',
    );
    await expect(placeholder).toHaveCount(1);
    await expect(placeholder.locator("[data-switch-heading]")).toHaveText(
      "running",
    );
    const form = page.locator('form[data-editor-form="object"]');
    await expect(
      form.getByLabel("切替スイッチのslot", { exact: true }),
    ).toHaveValue("running");
    await form
      .getByLabel("切替スイッチの並び", { exact: true })
      .selectOption("column");
    await form.getByRole("button", { name: "変更を適用" }).click();
    const saved = (await savedProject(page)).symbols[0].objects.at(-1);
    expect(saved.shape).toEqual({
      type: "switch",
      slotBinding: { slotName: "running" },
      direction: "column",
      style: { fontSize: 12, fontWeight: "normal" },
    });

    await page.getByRole("button", { name: "画面へ戻る", exact: true }).click();
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const placement = mainCanvas(page).locator(
      `g[data-object-id="${linkedId}"]`,
    );
    const shape = placement.locator("g[data-switch]");
    const buttons = shape.locator("g[data-switch-button]");
    await expect(buttons).toHaveCount(2);
    await expect(buttons.nth(0)).toContainText("運転");
    await expect(buttons.nth(1)).toContainText("停止");
    // 値が来る前（Good でない）はどれも点けず、破線と「!」。
    await expect(shape).toHaveAttribute("data-switch-state", "unavailable");
    await expect(shape.locator("[data-switch-unavailable]")).toHaveCount(1);
    await expect(
      shape.locator('g[data-switch-button][data-switch-lit="true"]'),
    ).toHaveCount(0);
    await expect(buttons.nth(0)).toHaveAttribute("data-switch-lit", "false");
    await expect(buttons.nth(1)).toHaveAttribute("data-switch-lit", "false");

    // 模擬の書込みで running が Good の true になると「運転」が点く。
    await placement.click();
    const running = page
      .getByRole("region", { name: "機器の操作" })
      .locator("[data-operation-slot='running']");
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await running.getByRole("button", { name: "運転", exact: true }).click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(shape).toHaveAttribute("data-switch-state", "good");
    await expect(buttons.nth(0)).toHaveAttribute("data-switch-lit", "true");
    await expect(buttons.nth(1)).toHaveAttribute("data-switch-lit", "false");
    await expect(shape.locator("[data-switch-unavailable]")).toHaveCount(0);
    // 点いたボタンの塗りは消えたボタンと違う（両テーマで見える）。
    const fill = (index: number) =>
      buttons
        .nth(index)
        .locator("rect")
        .evaluate((element) => getComputedStyle(element).fill);
    expect(await fill(0)).not.toBe(await fill(1));

    await running.getByRole("button", { name: "停止", exact: true }).click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(buttons.nth(1)).toHaveAttribute("data-switch-lit", "true");
    await expect(buttons.nth(0)).toHaveAttribute("data-switch-lit", "false");
  });

// #312 W2b: 切替スイッチのボタンを押すと、選択を挟まずにそのボタンの確認の
// 小窓（§5.2）。表示プレビューは段階3 の模擬で書く。
for (const theme of ["light", "dark"] as const)
  test(`pressing a switch button asks with 取消 focused and writes it in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme, true);
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const placement = mainCanvas(page).locator(
      `g[data-object-id="${linkedId}"]`,
    );
    const shape = placement.locator("g[data-switch]");
    const lit = (index: number) =>
      shape.locator("g[data-switch-button]").nth(index);
    const stop = placement.locator(
      '[data-press-write="running"][data-press-write-button="1"]',
    );
    // 書ける要素の枠はボタンごと。
    await expect(placement.locator('[data-press-write="running"]')).toHaveCount(
      2,
    );
    await expect(stop).toHaveAttribute("aria-label", /運転指令 停止 を書く$/);
    const popup = page.locator('[data-popup-kind="write"]');
    const cancel = popup.getByRole("button", { name: "取消" });
    const confirm = popup.locator("[data-press-write-confirm]");

    // Esc では送らずに閉じる。
    await stop.click();
    await expect(confirm).toContainText("→ 停止（false）");
    await expect(confirm.locator("[data-operation-simulated]")).toContainText(
      "模擬",
    );
    await expect(popup.getByRole("group")).toHaveCount(0);
    await expect(cancel).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(popup).toHaveCount(0);
    await expect(shape).toHaveAttribute("data-switch-state", "unavailable");

    // 「取消」も送らずに閉じる。
    await stop.click();
    await expect(cancel).toBeFocused();
    await cancel.click();
    await expect(popup).toHaveCount(0);
    await expect(shape).toHaveAttribute("data-switch-state", "unavailable");

    // 「実行」で模擬の書込み。「停止」が点く。
    await stop.click();
    await expect(cancel).toBeFocused();
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    await expect(shape).toHaveAttribute("data-switch-state", "good");
    await expect(lit(1)).toHaveAttribute("data-switch-lit", "true");
    await expect(lit(0)).toHaveAttribute("data-switch-lit", "false");
    await expect(popup).toHaveCount(0);

    // 別のボタンを押すと、そのボタンの確認から始める。
    await placement
      .locator('[data-press-write="running"][data-press-write-button="0"]')
      .click();
    await expect(confirm).toContainText("→ 運転（true）");
  });
