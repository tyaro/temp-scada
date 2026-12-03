import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { chooseTheme, fileCommand, selectPanel } from "./helpers/designer";
import sample from "../examples/tag-binding.project.json" with { type: "json" };

// #343 B3: 図形と線を同じ bit のタグへ結び、参照の一覧で両方を確かめ、一括で置換し、
// 保存・再読込まで保つ（設計 docs/design/graphics/shape-bit-color.md の受入）。
const RECT = "0199f700-0000-7000-8000-000000000d01";
const LINE = "0199f700-0000-7000-8000-000000000d02";
const FROM = "Demo.Water.Pump01.Running";
const TO = "PLC01.Step.Heat";

function project() {
  const value = structuredClone(sample) as any;
  value.screens[0].objects.push(
    {
      id: RECT,
      order: 60,
      x: 450,
      y: 100,
      width: 120,
      height: 40,
      rotation: 0,
      shape: {
        type: "rectangle",
        paint: {
          fill: {
            enabled: true,
            paint: { type: "solid", color: "#334155", alpha: 1 },
          },
          stroke: null,
        },
        label: {
          text: "加熱",
          style: { fontSize: 16, fontWeight: "normal", align: "center" },
          color: "#ffffff",
        },
      },
    },
    {
      id: LINE,
      order: 61,
      x: 0,
      y: 0,
      rotation: 0,
      fill: "#83bfcd",
      shape: {
        type: "polyline",
        points: [
          { x: 450, y: 200 },
          { x: 700, y: 200 },
        ],
        strokeWidth: 4,
        arrow: "end",
      },
    },
  );
  return value;
}

const tagColorForm = (page: Page) =>
  page.getByRole("form", { name: "タグの色", exact: true });

for (const theme of ["light", "dark"] as const)
  test(`a rectangle and a line bound to one bit tag are listed, replaced together and survive save/reload in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.goto("/");
    await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
      name: "shape-bool-color.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project())),
    });
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await chooseTheme(page, theme);
    await selectPanel(page, "レイヤー");

    // 矩形: 「タグを選択」の窓から bit のタグを選び、真を点滅にして適用する。
    await page.locator(`button[data-layer-id="${RECT}"]`).click();
    let form = tagColorForm(page);
    await form
      .getByRole("button", { name: "タグの色のタグを選択", exact: true })
      .click();
    const dialog = page.getByRole("dialog", {
      name: "タグを選択",
      exact: true,
    });
    await dialog.getByRole("treeitem", { name: /原水ポンプ 運転状態/ }).click();
    await dialog
      .getByRole("button", { name: "選択して入力", exact: true })
      .click();
    await expect(dialog).toBeHidden();
    await expect(
      form.getByLabel("タグの色のタグ（外部名）", { exact: true }),
    ).toHaveValue(FROM);
    await form
      .getByLabel("タグの色を使う", { exact: true })
      .selectOption("enabled");
    await form.getByLabel("true の点滅", { exact: true }).selectOption("fade");
    // 文字の見本は真・真の点滅の薄い側・偽・取得不能の 4 つ。
    await expect(form.locator("[data-swatch]")).toHaveCount(4);
    if (process.env.SCADA_SCREENSHOT_DIR)
      await form.screenshot({
        path: `${process.env.SCADA_SCREENSHOT_DIR}/shape-bool-color-${theme}.png`,
      });
    await form
      .getByRole("button", { name: "タグの色を適用", exact: true })
      .click();
    await expect(page.getByTestId("save-state")).not.toContainText(
      "読込後の変更なし",
    );

    // 線: 同じタグを手で入れて適用する。
    await page.locator(`button[data-layer-id="${LINE}"]`).click();
    form = tagColorForm(page);
    await form
      .getByLabel("タグの色のタグ（外部名）", { exact: true })
      .fill(FROM);
    await form
      .getByLabel("タグの色を使う", { exact: true })
      .selectOption("enabled");
    await form
      .getByRole("button", { name: "タグの色を適用", exact: true })
      .click();

    // 参照の一覧に両方が出て、一括で置換できる。
    await page.locator(".references-toggle").click();
    const panel = page.getByRole("region", {
      name: "Project のタグ参照",
      exact: true,
    });
    await expect(
      panel.locator(`[data-tag-reference="${FROM}"] .usages button`),
    ).toHaveCount(2);
    // 外部名に含まれない図形の文字で探せ、2 つの配置を種類と順序で見分けられる。
    await panel.getByLabel("タグ参照を検索").fill("加熱");
    await expect(panel.locator("tbody tr")).toHaveCount(1);
    await expect(
      panel.getByRole("button", { name: / の 矩形 60「加熱」 を編集$/ }),
    ).toBeVisible();
    await expect(
      panel.getByRole("button", { name: / の 線 61 を編集$/ }),
    ).toBeVisible();
    await page
      .getByRole("button", { name: `${FROM} を一括置換`, exact: true })
      .click();
    const replace = page.getByRole("form", {
      name: "タグ参照名の一括置換",
    });
    await replace.getByLabel("置換先", { exact: true }).fill(TO);
    await replace
      .getByRole("button", { name: "差分を確認", exact: true })
      .click();
    await replace
      .getByRole("button", { name: "全2配置を置換", exact: true })
      .click();
    await expect(replace).toHaveCount(0);
    await expect(
      panel.locator(`[data-tag-reference="${TO}"] .usages button`),
    ).toHaveCount(2);

    // 保存した Project でタグと色が保たれ、開き直しても参照は 2 配置のまま。
    const downloading = page.waitForEvent("download");
    await fileCommand(page, "Project を保存");
    const saved = JSON.parse(
      await readFile((await (await downloading).path())!, "utf8"),
    );
    const objects = saved.screens[0].objects;
    const rect = objects.find((o: any) => o.id === RECT).shape;
    const line = objects.find((o: any) => o.id === LINE).shape;
    expect(rect.binding).toEqual({ externalName: TO });
    expect(rect.boolColor).toEqual({
      true: { color: "#16a34a", blink: true },
      false: { color: "#334155" },
      unknownColor: "#d97706",
    });
    expect(line.binding).toEqual({ externalName: TO });
    expect(line.boolColor.false.color).toBe("#83bfcd");
    await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
      name: "roundtrip.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(saved)),
    });
    await expect(
      page.locator(`[data-tag-reference="${TO}"] .usages button`),
    ).toHaveCount(2);
  });

test("the text samples follow the fields after Undo and Redo", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "shape-bool-color-preview.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project())),
  });
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${RECT}"]`).click();
  const form = tagColorForm(page);
  const sample = form.locator('[data-swatch="true"] .fill');
  const trueColor = form.getByLabel("true の色", { exact: true });
  await form.getByLabel("タグの色のタグ（外部名）", { exact: true }).fill(FROM);
  await form
    .getByLabel("タグの色を使う", { exact: true })
    .selectOption("enabled");
  await trueColor.fill("#2563eb");
  await expect(sample).toHaveCSS("background-color", "rgb(37, 99, 235)");
  await form
    .getByRole("button", { name: "タグの色を適用", exact: true })
    .click();
  await page.getByRole("button", { name: "元に戻す", exact: true }).click();
  await expect(trueColor).toHaveValue("#16a34a");
  await expect(sample).toHaveCSS("background-color", "rgb(22, 163, 74)");
  await page.getByRole("button", { name: "やり直す", exact: true }).click();
  await expect(sample).toHaveCSS("background-color", "rgb(37, 99, 235)");
});
