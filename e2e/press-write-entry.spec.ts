import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/symbol-slots.project.json" with { type: "json" };
import tableCases from "../examples/table-cases.json" with { type: "json" };
import { chooseTheme, selectPanel, fileCommand } from "./helpers/designer";
// #312 W1a: Symbol 定義の中の Text と表のセルの「押すとその場で書く」（press: "write"）。
async function open(page: Page, theme: string, project: unknown) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await chooseTheme(page, theme);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "press.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await page.getByRole("button", { name: "定義を編集", exact: true }).click();
  await selectPanel(page, "レイヤー");
}
async function savedProject(page: Page) {
  const waiting = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await waiting).path())!, "utf8"));
}
const apply = (page: Page) =>
  page
    .locator('form[data-editor-form="object"]')
    .getByRole("button", { name: "変更を適用" })
    .click();
for (const theme of ["light", "dark"] as const)
  test(`press write on a slot Text applies, undoes and clears with the source in ${theme}`, async ({
    page,
  }) => {
    await open(page, theme, sample);
    const object = sample.symbols[0].objects[5];
    await page.locator(`button[data-layer-id="${object.id}"]`).click();
    const form = page.locator('form[data-editor-form="object"]');
    const press = form.getByRole("combobox", {
      name: "押したとき",
      exact: true,
    });
    await expect(press).toHaveValue("");
    // 触っていない Text は選んだだけで未適用にならない（下書きの基準値に入っている）。
    const pending = page
      .getByRole("complementary", { name: "プロパティパネル", exact: true })
      .getByText("未適用の変更があります", { exact: true });
    await expect(pending).toHaveCount(0);
    await press.selectOption("write");
    await expect(pending).toBeVisible();
    // 保存済みの値へ戻すと未適用は消える。
    await press.selectOption("");
    await expect(pending).toHaveCount(0);
    await press.selectOption("write");
    await apply(page);
    await expect(press).toHaveValue("write");
    expect((await savedProject(page)).symbols[0].objects[5].shape.press).toBe(
      "write",
    );
    await page.getByRole("button", { name: "元に戻す", exact: true }).click();
    await expect(press).toHaveValue("");
    await page.getByRole("button", { name: "やり直す", exact: true }).click();
    await expect(press).toHaveValue("write");
    // 表示元を slot 以外へ変えて適用すると press も外れる。
    await form
      .getByRole("combobox", { name: "表示元", exact: true })
      .selectOption("@name");
    await apply(page);
    expect(
      (await savedProject(page)).symbols[0].objects[5].shape,
    ).not.toHaveProperty("press");
  });
for (const theme of ["light", "dark"] as const)
  test(`press write on a slot table cell applies and undoes in ${theme}`, async ({
    page,
  }) => {
    const project = structuredClone(sample);
    const table = structuredClone(
      tableCases.find(
        (item) =>
          item.name === "symbol table with slot cells, format and state colors",
      )!.object,
    );
    project.symbols[0].objects.push(table as never);
    await open(page, theme, project);
    await page.locator(`button[data-layer-id="${table.id}"]`).click();
    const form = page.locator('form[data-editor-form="object"]');
    const states = form.getByRole("region", { name: "セルの状態表示" });
    const press = states.getByLabel("押すとその場で書く（セル）", {
      exact: true,
    });
    await expect(press).not.toBeChecked();
    await press.check();
    await apply(page);
    await expect(press).toBeChecked();
    const cells = (await savedProject(page)).symbols[0].objects.at(-1).shape
      .cells;
    expect(cells[0][1].press).toBe("write");
    expect(cells[1][1]).not.toHaveProperty("press");
    await page.getByRole("button", { name: "元に戻す", exact: true }).click();
    await expect(press).not.toBeChecked();
  });
