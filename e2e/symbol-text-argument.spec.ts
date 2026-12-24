import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/symbol-text-argument.project.json" with { type: "json" };
import equipmentSample from "../examples/equipment-property.project.json" with { type: "json" };
import { chooseTheme, mainCanvas, selectPanel } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// Symbol の配置ごとの文言（#345 A1）。仕様: docs/design/graphics/symbol-text-argument.md
const [plate, number] = sample.symbols[0].objects;
const id = (index: number) => sample.screens[0].objects[index].id;
const child = (root: Locator, index: number, part: { id: string }) =>
  root.locator(
    `[data-object-id="${id(index)}"] [data-symbol-child-id="${part.id}"]`,
  );
/** 札と番号に描いた文字（折り返した行はつなぐ）。 */
const words = async (root: Locator, index: number) =>
  Promise.all(
    [plate, number].map(async (part) =>
      (
        await child(root, index, part)
          .locator("[data-text-content]")
          .allTextContents()
      ).join(""),
    ),
  );

for (const theme of ["light", "dark"] as const)
  test(`1 つの定義の札を、配置ごとの文言で描く（${theme}）`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "symbol-text-argument.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(sample)),
    });
    const canvas = mainCanvas(page);
    const expected = [
      ["行き先", "No. -"],
      ["第2工程へ", "No. 2"],
      ["予備", "No. -"],
      ["第3工程へ", ""],
      ["第4工程へ", "No. 4"],
      ["第5工程へ", "No. 5"],
    ];
    for (const [index, value] of expected.entries())
      await expect.poll(() => words(canvas, index)).toEqual(value);
    await expect
      .poll(() => words(page.locator(".minimap"), 1))
      .toEqual(["第2工程へ", "No. 2"]);
    // 空の値でも、図形は描く。
    await expect(child(canvas, 3, plate).locator("rect").first()).toBeVisible();
    // 反転した配置でも読める向き（文字までの変換の行列式が正）。
    const determinant = await child(canvas, 4, plate)
      .locator("[data-text-content]")
      .first()
      .evaluate((node) => {
        const matrix = (node as SVGGraphicsElement).getScreenCTM()!;
        return matrix.a * matrix.d - matrix.b * matrix.c;
      });
    expect(determinant).toBeGreaterThan(0);
    // 省略した文言は <title> に全文。省略していない配置には出さない。
    const title = (index: number) =>
      canvas.locator(`[data-object-id="${id(index)}"] > title`);
    await expect(title(6)).toHaveText(
      "省略表示 · 第1工場 東棟 2階 北側 第6工程の受入れ口へ",
    );
    await expect(title(1)).toHaveCount(0);
    await page.screenshot({
      path: test.info().outputPath(`symbol-text-argument-${theme}.png`),
    });

    // 運転表示の英語: 値の訳 → 値の原文。値が無ければ定義の訳。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await page.getByRole("button", { name: "運転表示", exact: true }).click();
    await page.getByLabel("表示言語").selectOption("en");
    const main = page.locator("[data-operator-region=main]");
    await expect.poll(() => words(main, 0)).toEqual(["Destination", "No. -"]);
    await expect.poll(() => words(main, 1)).toEqual(["To process 2", "No. 2"]);
    await expect.poll(() => words(main, 2)).toEqual(["予備", "No. -"]);
    await expect(
      child(main, 1, plate).locator("svg[aria-label]").first(),
    ).toHaveAttribute("lang", "en");
  });

test("ひな形のページごとに、札の文言が変わる", async ({ page }) => {
  const project = structuredClone(sample) as any;
  // 3 行目のページ（番号が空）を最初に開く。
  project.operatorFrame = {
    startScreenId: sample.screens[1].template!.instances[2].id,
  };
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await openProject(page, {
    name: "symbol-text-template.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const texts = page.locator(
    "[data-operator-region=main] [data-symbol-child-id] [data-text-content]",
  );
  const shown = async () =>
    (await texts.allTextContents()).filter((text) => text !== "");
  await expect.poll(shown).toEqual(["3号機 へ"]);
  await page.getByLabel("表示言語").selectOption("en");
  await expect.poll(shown).toEqual(["To Unit 3"]);
});

const dest = sample.symbols[0].textArguments[0].id;
const long = "第1工場 東棟 2階 北側 第6工程の受入れ口へ";
/** 同じ ID のまま中身だけを替えた Project を開き直す。 */
const reopen = (page: Page, edit: (project: any) => void) => {
  const project = structuredClone(sample) as any;
  edit(project);
  return openProject(page, {
    name: "symbol-text-argument.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
};

test("省略の説明は、文字を描かなくなった配置に残らない", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  // 値は札だけ。札が消えると、説明を知らせ直す子が無い。
  await reopen(page, (project) => {
    project.screens[0].objects[2].shape.textValues = { [dest]: { text: long } };
  });
  const canvas = mainCanvas(page);
  const title = canvas.locator(`[data-object-id="${id(2)}"] > title`);
  await expect(title).toHaveText(`省略表示 · ${long}`);
  await selectPanel(page, "プロジェクト");
  await page.getByRole("button", { name: "定義を編集", exact: true }).click();
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${plate.id}"]`).click();
  await page.keyboard.press("Delete");
  await expect(page.locator(`button[data-layer-id="${plate.id}"]`)).toHaveCount(
    0,
  );
  await page.getByRole("button", { name: "画面へ戻る", exact: true }).click();
  await expect.poll(() => words(canvas, 2)).toEqual(["", "No. -"]);
  await expect(title).toHaveCount(0);
  // 札が戻れば、説明も戻る。
  await page.getByRole("button", { name: "元に戻す", exact: true }).click();
  await expect(title).toHaveText(`省略表示 · ${long}`);
  await page.getByRole("button", { name: "やり直す", exact: true }).click();
  await expect.poll(() => words(canvas, 2)).toEqual(["", "No. -"]);
  await expect(title).toHaveCount(0);
});

test("機器を関連付けた配置の説明は 1 つの title にまとめる", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await reopen(page, (project) => {
    project.equipmentTypes = equipmentSample.equipmentTypes;
    project.equipment = equipmentSample.equipment;
    project.screens[0].objects[6].shape.equipmentId =
      equipmentSample.equipment[0].id;
    project.screens[0].objects[6].shape.textValues[dest] = {
      text: long,
      textTranslations: { en: "Inlet" },
    };
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const title = page.locator(
    `[data-operator-region=main] [data-object-id="${id(6)}"] > title`,
  );
  // 先頭の 1 つしか出ないので、機器の説明と省略の全文を行で並べる。
  await expect
    .poll(() => title.allTextContents())
    .toEqual([`P-101 循環ポンプ\n省略表示 · ${long}`]);
  await page.getByLabel("表示言語").selectOption("en");
  await expect
    .poll(() => title.allTextContents())
    .toEqual(["P-101 循環ポンプ"]);
});
