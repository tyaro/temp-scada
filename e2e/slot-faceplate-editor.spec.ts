import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/symbol-slots.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  openEquipmentLedger,
} from "./helpers/designer";

// The first test also waits for the dev server's first build.
test.describe.configure({ timeout: 60_000 });

// #311 F3: a slot's display name, description and where the faceplate shows
// it are edited on the equipment type (instrument-faceplate §2).
async function load(page: Page) {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "faceplate.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  await openEquipmentLedger(page);
  const library = page.getByRole("region", { name: "機器台帳", exact: true });
  await library.getByRole("button", { name: "機器種別", exact: true }).click();
  return page.getByRole("region", { name: "機器種別の編集", exact: true });
}
async function saved(page: Page) {
  const pending = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await pending).path())!, "utf8"));
}

for (const theme of ["light", "dark"] as const)
  test(`faceplate fields are edited, checked and saved on the type in ${theme}`, async ({
    page,
  }) => {
    const editor = await load(page);
    await chooseTheme(page, theme);
    await editor.getByLabel("種別名", { exact: true }).fill("調節計");
    const add = editor.getByRole("button", {
      name: "読取slotを追加",
      exact: true,
    });
    for (let i = 0; i < 4; i++) await add.click();
    const [pv, sv, alarm, status] = [0, 1, 2, 3].map((index) =>
      editor.locator("[data-equipment-type-slot]").nth(index),
    );

    await pv.getByLabel("slot名", { exact: true }).fill("pv");
    await pv.getByLabel("表示名", { exact: true }).fill("PV");
    await pv.getByLabel("説明", { exact: true }).fill("測定値");
    await pv.getByLabel("表示の範囲を定義する", { exact: false }).check();

    await sv.getByLabel("slot名", { exact: true }).fill("sv");
    await sv.getByLabel("表示名", { exact: true }).fill("あ".repeat(17));
    await expect(sv.getByRole("alert")).toHaveText(
      "表示名は16文字以内にしてください",
    );
    await sv.getByLabel("表示名", { exact: true }).fill("SV");
    // A marker needs the slot's own range, and draws on another slot's bar.
    await sv.getByLabel("小窓での表示", { exact: true }).selectOption("marker");
    await expect(sv.getByRole("alert")).toHaveText(
      "棒の印と横の棒には表示の範囲が要ります",
    );
    await sv.getByLabel("表示の範囲を定義する", { exact: false }).check();
    await expect(sv.getByRole("alert")).toHaveCount(0);
    await expect(sv.getByLabel("印を描く棒", { exact: true })).toHaveValue(
      "pv",
    );
    // Two bars named alike while typing give one option, not a broken list.
    await alarm.getByLabel("slot名", { exact: true }).fill("pv");
    await alarm.getByLabel("表示の範囲を定義する", { exact: false }).check();
    await expect(
      sv.getByLabel("印を描く棒", { exact: true }).locator("option"),
    ).toHaveText(["（選ぶ）", "PV"]);
    await alarm.getByLabel("表示の範囲を定義する", { exact: false }).uncheck();

    await alarm.getByLabel("slot名", { exact: true }).fill("pvHigh");
    await alarm.getByLabel("slot型", { exact: true }).selectOption("bool");
    await expect(
      alarm.getByLabel("小窓での表示", { exact: true }).locator("option"),
    ).toHaveText(["（行だけ）", "警報の灯", "モードの灯"]);
    await alarm
      .getByLabel("小窓での表示", { exact: true })
      .selectOption("alarm");
    await alarm.getByLabel("灯の文字", { exact: true }).fill("PVHIGH1");
    await expect(alarm.getByRole("alert")).toHaveText(
      "灯の文字は6文字以内にしてください",
    );
    await alarm.getByLabel("灯の文字", { exact: true }).fill("PVA");

    await status.getByLabel("slot名", { exact: true }).fill("status");
    await status.getByLabel("slot型", { exact: true }).selectOption("state");
    await status
      .getByLabel("小窓での表示", { exact: true })
      .selectOption("badge");

    // A rule across slots is refused when the type is saved.
    await add.click();
    const second = editor.locator("[data-equipment-type-slot]").nth(4);
    await second.getByLabel("slot名", { exact: true }).fill("status2");
    await second.getByLabel("slot型", { exact: true }).selectOption("state");
    await second
      .getByLabel("小窓での表示", { exact: true })
      .selectOption("badge");
    await editor
      .getByRole("button", { name: "機器種別を作成", exact: true })
      .click();
    await expect(page.getByTestId("project-status")).toHaveText(
      "編集エラー: 状態の札は機器種別に 1 つまでです",
    );
    await second.getByRole("button", { name: "slotを削除" }).click();
    // Changing the type drops what the new type cannot show.
    await alarm.getByLabel("slot型", { exact: true }).selectOption("number");
    await expect(alarm.getByLabel("小窓での表示", { exact: true })).toHaveValue(
      "",
    );
    await alarm.getByLabel("slot型", { exact: true }).selectOption("bool");
    await alarm
      .getByLabel("小窓での表示", { exact: true })
      .selectOption("alarm");
    await alarm.getByLabel("灯の文字", { exact: true }).fill("PVA");
    await page.screenshot({
      path: `target/slot-faceplate/edit-${theme}.png`,
    });
    await editor
      .getByRole("button", { name: "機器種別を作成", exact: true })
      .click();
    await expect(
      editor.getByRole("button", { name: "機器種別を適用", exact: true }),
    ).toBeVisible();

    const type = (await saved(page)).equipmentTypes.find(
      (item: { name: string }) => item.name === "調節計",
    );
    const scale = { min: 0, max: 100 };
    expect(type.slots).toEqual([
      {
        name: "pv",
        type: "number",
        direction: "read",
        scale,
        label: "PV",
        description: "測定値",
      },
      {
        name: "sv",
        type: "number",
        direction: "read",
        scale,
        label: "SV",
        faceplate: { show: "marker", on: "pv" },
      },
      {
        name: "pvHigh",
        type: "bool",
        direction: "read",
        faceplate: { show: "alarm", text: "PVA" },
      },
      expect.objectContaining({
        name: "status",
        type: "state",
        faceplate: { show: "badge" },
      }),
    ]);
  });
