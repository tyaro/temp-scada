import { test, expect, type Locator, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/symbol-text-argument.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  mainCanvas,
  selectPanel,
} from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// Symbol の配置ごとの文言の編集（#345 A3）。仕様: docs/design/graphics/symbol-text-argument.md
const [plate, number] = sample.symbols[0].objects;
const [destination, numbering] = sample.symbols[0].textArguments;
const placement = (index: number) => sample.screens[0].objects[index].id;
const button = (page: Page | Locator, name: string) =>
  page.getByRole("button", { name, exact: true });
const words = async (page: Page, index: number) =>
  Promise.all(
    [plate, number].map(async (part) =>
      (
        await mainCanvas(page)
          .locator(
            `[data-object-id="${placement(index)}"] [data-symbol-child-id="${part.id}"] [data-text-content]`,
          )
          .allTextContents()
      ).join(""),
    ),
  );
const pick = (page: Page, index: number) =>
  mainCanvas(page)
    .locator(`[data-object-id="${placement(index)}"]`)
    .first()
    .click();
const values = (page: Page) =>
  page.getByRole("form", { name: "配置ごとの文言", exact: true });
const declarations = (page: Page) =>
  page.getByRole("region", { name: "配置ごとの文言", exact: true });
async function open(page: Page, project: unknown = sample) {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await button(page, "編集").click();
  await openProject(page, {
    name: "symbol-text-argument.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
}
async function editDefinition(page: Page) {
  await selectPanel(page, "プロジェクト");
  await button(page, "定義を編集").click();
}
async function save(page: Page) {
  const waiting = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(await readFile((await (await waiting).path())!, "utf8"));
}
/** 番号の文字が宣言を使わなくなった Project（値だけが残る）。 */
function unusedNumber() {
  const project = structuredClone(sample) as any;
  delete project.symbols[0].objects[1].shape.textArgument;
  return project;
}

for (const theme of ["light", "dark"] as const)
  test(`配置の文言を入れ、空にし、既定へ戻す（${theme}）`, async ({ page }) => {
    await open(page);
    await chooseTheme(page, theme);
    await pick(page, 0);
    const form = values(page);
    const text = form.getByLabel("行き先 の文言", { exact: true });
    const translation = form.getByLabel("行き先の訳（英語）", { exact: true });
    await expect(text).toHaveValue("");
    await expect(text).toHaveAttribute("placeholder", "行き先");
    await expect(form).toContainText("定義の既定の文言を出します。");
    await text.fill("第9工程へ");
    await translation.fill("To process 9");
    await expect(form.getByRole("group", { name: "行き先" })).toContainText(
      "この配置だけの文言です。",
    );
    await button(form, "文言を適用").click();
    await expect.poll(() => words(page, 0)).toEqual(["第9工程へ", "No. -"]);
    // ほかの配置は変わらない。
    expect(await words(page, 1)).toEqual(["第2工程へ", "No. 2"]);
    await button(form, "行き先 の文字を出さない").click();
    await expect(translation).toHaveValue("");
    await expect(form.getByRole("group", { name: "行き先" })).toContainText(
      "この配置では文字を出しません。",
    );
    await button(form, "文言を適用").click();
    await expect.poll(() => words(page, 0)).toEqual(["", "No. -"]);
    let project = await save(page);
    expect(project.screens[0].objects[0].shape.textValues).toEqual({
      [destination.id]: { text: "" },
    });
    await button(form, "行き先 を既定に戻す").click();
    await button(form, "文言を適用").click();
    await expect.poll(() => words(page, 0)).toEqual(["行き先", "No. -"]);
    project = await save(page);
    expect(project.screens[0].objects[0].shape).not.toHaveProperty(
      "textValues",
    );
    // 元に戻すと、空の値、訳のある値、値なしの順に戻り、欄も揃う。
    await button(page, "元に戻す").click();
    await expect.poll(() => words(page, 0)).toEqual(["", "No. -"]);
    await expect(form).toContainText("この配置では文字を出しません。");
    await button(page, "元に戻す").click();
    await expect(text).toHaveValue("第9工程へ");
    await expect(translation).toHaveValue("To process 9");
    await button(page, "元に戻す").click();
    await expect(text).toHaveValue("");
    await expect(form.getByRole("group", { name: "行き先" })).toContainText(
      "定義の既定の文言を出します。",
    );
    await expect.poll(() => words(page, 0)).toEqual(["行き先", "No. -"]);
  });

test("値の無い欄の打ち消しと、ほかの配置へ移ったときの確定", async ({
  page,
}) => {
  await open(page);
  await pick(page, 0);
  const text = values(page).getByLabel("番号 の文言", { exact: true });
  await text.fill("No. 1");
  await text.fill("");
  await expect(values(page).getByRole("group", { name: "番号" })).toContainText(
    "定義の既定の文言を出します。",
  );
  await expect(button(page, "元に戻す")).toBeDisabled();
  // 入力したまま別の配置を選ぶと、ほかの欄と同じく確定する。
  await text.fill("No. 1");
  await pick(page, 1);
  await expect.poll(() => words(page, 0)).toEqual(["行き先", "No. 1"]);
  await expect(text).toHaveValue("No. 2");
  await button(page, "元に戻す").click();
  await expect.poll(() => words(page, 0)).toEqual(["行き先", "No. -"]);
  // 値のある欄は、消すと「文字を出さない」になる。
  await text.fill("");
  await expect(values(page).getByRole("group", { name: "番号" })).toContainText(
    "この配置では文字を出しません。",
  );
});

test("長い文言を既定へ戻すと、省略の説明も消える", async ({ page }) => {
  await open(page);
  const object = mainCanvas(page).locator(`[data-object-id="${placement(6)}"]`);
  await expect(object.locator("title").first()).toContainText("省略表示");
  await object.first().click();
  const form = values(page);
  await button(form, "行き先 を既定に戻す").click();
  await button(form, "文言を適用").click();
  await expect.poll(async () => (await words(page, 6))[0]).toBe("行き先");
  await expect(object.locator("title", { hasText: "省略表示" })).toHaveCount(0);
  await button(page, "元に戻す").click();
  await expect(object.locator("title").first()).toContainText("省略表示");
});

test("定義で宣言を足し、文字に付け、名前を変え、並べ替える", async ({
  page,
}) => {
  await open(page, unusedNumber());
  await editDefinition(page);
  const panel = declarations(page);
  const create = panel.getByRole("form", { name: "配置ごとの文言を追加" });
  await create.getByLabel("名前", { exact: true }).fill("番号");
  await button(create, "追加").click();
  await expect(
    page.getByText(/同じ名前の「配置ごとの文言」/).first(),
  ).toBeVisible();
  await expect(create.getByLabel("名前", { exact: true })).toHaveValue("番号");
  await create.getByLabel("名前", { exact: true }).fill("備考");
  await button(create, "追加").click();
  await expect(create.getByLabel("名前", { exact: true })).toHaveValue("");
  await button(panel, "備考 を上へ").click();
  const rename = panel.getByRole("form", {
    name: "配置ごとの文言 行き先 の名前",
  });
  await rename.getByLabel("名前", { exact: true }).fill("搬送先");
  await button(rename, "名前を適用").click();
  await expect(button(panel, "搬送先 を削除")).toBeDisabled();

  // Text: 今の文言から名前を作り、付けると見出しが変わる。
  await mainCanvas(page).locator(`[data-object-id="${number.id}"]`).click();
  const source = page.getByLabel("表示元", { exact: true });
  const name = page.getByLabel("新しい「配置ごとの文言」の名前", {
    exact: true,
  });
  await expect(source).toHaveValue("");
  await expect(name.first()).toBeHidden();
  await source.selectOption({ label: "新しく作る…" });
  await expect(name.first()).toHaveValue("No. -");
  // 選び直すと、未適用の印も名前の欄も残らない。
  await source.selectOption("");
  await expect(name.first()).toBeHidden();
  await expect(page.getByText("未適用の変更があります")).toHaveCount(0);
  await source.selectOption({ label: "新しく作る…" });
  await name.first().fill("追番");
  // 変換中の Enter は変換の確定だけで、フォームを適用しない。
  await name.first().dispatchEvent("compositionstart");
  await name.first().press("Enter");
  await expect(source.locator("option:checked")).toHaveText("新しく作る…");
  await expect(page.getByText("未適用の変更があります")).toBeVisible();
  await name.first().dispatchEvent("compositionend");
  await button(page, "変更を適用").click();
  await expect(name.first()).toBeHidden();
  await expect(source.locator("option:checked")).toHaveText("追番");
  await expect(page.getByText("既定の文言", { exact: true })).toBeVisible();
  await expect(button(page, "変更を適用")).toBeVisible();
  await expect(page.getByText("未適用の変更があります")).toHaveCount(0);

  // 図形の文字: 外して、別の宣言を付ける。
  await mainCanvas(page).locator(`[data-object-id="${plate.id}"]`).click();
  const label = page.getByRole("form", { name: "図形の文字", exact: true });
  const usage = label.getByLabel("図形の文言の使い方", { exact: true });
  await expect(usage.locator("option:checked")).toHaveText("搬送先");
  await usage.selectOption({ label: "すべての配置で同じ文言" });
  await button(label, "文字を適用").click();
  await expect(label.getByText("既定の文言", { exact: true })).toHaveCount(0);
  await usage.selectOption({ label: "備考" });
  await button(label, "文字を適用").click();
  await expect(label.getByText("既定の文言", { exact: true })).toBeVisible();

  const saved = await save(page);
  const [definition] = saved.symbols;
  expect(definition.textArguments.map((item: any) => item.name)).toEqual([
    "搬送先",
    "備考",
    "番号",
    "追番",
  ]);
  const byName = (value: string) =>
    definition.textArguments.find((item: any) => item.name === value).id;
  expect(byName("搬送先")).toBe(destination.id);
  expect(definition.objects[0].shape.label.textArgument).toEqual({
    argumentId: byName("備考"),
  });
  expect(definition.objects[1].shape.textArgument).toEqual({
    argumentId: byName("追番"),
  });
  // 配置の値は残っている。
  expect(saved.screens[0].objects[1].shape.textValues).toEqual(
    sample.screens[0].objects[1].shape.textValues,
  );
});

test("使っていない宣言は、消える文言を確かめてから値ごと消す", async ({
  page,
}) => {
  await open(page, unusedNumber());
  await editDefinition(page);
  const panel = declarations(page);
  const holders = [...sample.screens.flatMap(({ objects }) => objects)].filter(
    ({ shape }) => numbering.id in ((shape as any).textValues ?? {}),
  ).length;
  const confirm = panel.getByRole("group", {
    name: "配置ごとの文言 番号 の削除の確認",
  });
  await button(panel, "番号 を削除").click();
  await expect(confirm).toContainText(`${holders} 配置に入れた文言も消えます`);
  await expect(confirm.getByRole("listitem")).toHaveCount(holders);
  await expect(confirm).toContainText("No. 2");
  await button(confirm, "やめる").click();
  await expect(confirm).toHaveCount(0);
  await button(panel, "番号 を削除").click();
  // 確かめている間に名前が変わったら、実行せずに確かめ直す。
  const rename = panel.getByRole("form", {
    name: "配置ごとの文言 番号 の名前",
  });
  await rename.getByLabel("名前", { exact: true }).fill("追番");
  await button(confirm, "文言ごと削除").click();
  const again = panel.getByRole("group", {
    name: "配置ごとの文言 追番 の削除の確認",
  });
  await expect(again).toContainText("確かめた後に内容が変わりました");
  await button(again, "文言ごと削除").click();
  await expect(button(panel, "追番 を削除")).toHaveCount(0);
  let saved = await save(page);
  expect(saved.symbols[0].textArguments).toHaveLength(1);
  expect(JSON.stringify(saved.screens)).not.toContain(numbering.id);
  await button(page, "元に戻す").click();
  await expect(button(panel, "追番 を削除")).toBeVisible();
  saved = await save(page);
  expect(saved.screens).toEqual(sample.screens);
});

test("差し替えは、移る文言と消える文言を示して確かめる", async ({ page }) => {
  const project = structuredClone(sample) as any;
  const other = structuredClone(project.symbols[0]);
  other.id = "0199ff45-0000-7000-8000-0000000000b0";
  other.name = "別の札";
  other.textArguments = [{ id: destination.id, name: "行き先" }];
  other.objects = [
    { ...other.objects[0], id: "0199ff45-0000-7000-8000-0000000000b1" },
  ];
  project.symbols.push(other);
  await open(page, project);
  await pick(page, 1);
  const select = page.getByLabel("参照する Symbol 定義", { exact: true });
  const preview = page.getByRole("region", {
    name: "差し替えたときの配置ごとの文言",
  });
  await expect(preview).toBeHidden();
  await select.selectOption(other.id);
  await expect(preview.locator('[data-symbol-swap="moved"]')).toContainText(
    "To process 2",
  );
  await expect(preview.locator('[data-symbol-swap="lost"]')).toContainText(
    "No. 2",
  );
  // 確かめないと差し替わらず、選んだ内容は残る。
  await button(page, "変更を適用").click();
  await expect(
    page.getByText(/「番号」に入れた文言が消えます/).first(),
  ).toBeVisible();
  await expect(select).toHaveValue(other.id);
  // 文言の入力と一緒には確定しない。どちらの入力も残る。
  const text = values(page).getByLabel("行き先 の文言", { exact: true });
  await text.fill("第8工程へ");
  await preview.getByRole("checkbox").check();
  await button(page, "変更を適用").click();
  await expect(page.getByText(/同時に適用できません/).first()).toBeVisible();
  await expect(text).toHaveValue("第8工程へ");
  await expect(select).toHaveValue(other.id);
  await text.fill("第2工程へ");
  await button(page, "変更を適用").click();
  await expect(preview).toBeHidden();
  let saved = await save(page);
  expect(saved.screens[0].objects[1].shape).toMatchObject({
    symbolId: other.id,
    textValues: {
      [destination.id]: {
        text: "第2工程へ",
        textTranslations: { en: "To process 2" },
      },
    },
  });
  expect(saved.screens[0].objects[1].shape.textValues).not.toHaveProperty(
    numbering.id,
  );
  await button(page, "元に戻す").click();
  await expect(select).toHaveValue(sample.symbols[0].id);
  saved = await save(page);
  expect(saved.screens).toEqual(sample.screens);
});

test("ロック中の配置では文言を変えられない", async ({ page }) => {
  const project = structuredClone(sample) as any;
  project.screens[0].objects[1].locked = true;
  await open(page, project);
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${placement(1)}"]`).click();
  await expect(
    values(page).getByLabel("行き先 の文言", { exact: true }),
  ).toBeDisabled();
  await expect(button(values(page), "文言を適用")).toBeDisabled();
});

for (const theme of ["light", "dark"] as const)
  test(`名前の無い配置を、入れた文言で探す（${theme}）`, async ({ page }) => {
    const project = structuredClone(sample) as any;
    for (const object of project.screens[0].objects) delete object.name;
    await open(page, project);
    await chooseTheme(page, theme);
    await selectPanel(page, "レイヤー");
    const query = page.getByLabel("レイヤーを検索", { exact: true });
    const rows = page.locator("button[data-layer-id]");
    await query.fill("第4工程");
    await expect(rows).toHaveCount(1);
    await expect(rows).toHaveAttribute("data-layer-id", placement(4));
    // 文言を変えると、絞込みも変わる。表示の名前は変わらない。
    const label = await rows.innerText();
    await rows.click();
    const text = values(page).getByLabel("行き先 の文言", { exact: true });
    await text.fill("第8工程へ");
    await button(values(page), "文言を適用").click();
    await expect(rows).toHaveCount(0);
    await query.fill("第8工程");
    await expect(rows).toHaveCount(1);
    expect(await rows.innerText()).toBe(label);
    await query.fill("");

    await selectPanel(page, "プロジェクト");
    await button(page, "共有定義：行き先の札").click({ button: "right" });
    await page
      .getByRole("menuitem", { name: "使用先を確認", exact: true })
      .click();
    const usages = page.getByRole("region", {
      name: "共有定義の使用先",
      exact: true,
    });
    const found = usages.getByRole("button", { name: /を表示$/ });
    const total = sample.screens.flatMap(({ objects }) => objects).length;
    await expect(found).toHaveCount(total);
    await expect(found.nth(0)).not.toContainText("行き先:");
    await expect(found.nth(3)).toContainText(
      "行き先: 第3工程へ · 番号: （文字を出さない）",
    );
    await expect(found.nth(3)).toHaveAccessibleDescription(/第3工程へ/);
    if (process.env.SHOT)
      await usages.screenshot({
        path: process.env.SHOT.replace("shot.png", `usages-${theme}.png`),
      });
    await page
      .getByLabel("共有定義の使用先を検索", { exact: true })
      .fill("第8工程");
    await expect(found).toHaveCount(1);
    await found.click();
    await expect(text).toHaveValue("第8工程へ");
  });

test("使用先の一覧で、3 行に収まらない文言の全文を見る", async ({ page }) => {
  const project = structuredClone(sample) as any;
  const { shape } = project.screens[0].objects[1];
  const long = `${"第1工場 東棟 2階 北側 ".repeat(12)}受入れ口`;
  shape.textValues[destination.id].text = long;
  await open(page, project);
  await selectPanel(page, "プロジェクト");
  await button(page, "共有定義：行き先の札").click({ button: "right" });
  await page
    .getByRole("menuitem", { name: "使用先を確認", exact: true })
    .click();
  const usages = page.getByRole("region", {
    name: "共有定義の使用先",
    exact: true,
  });
  await page
    .getByLabel("共有定義の使用先を検索", { exact: true })
    .fill("受入れ口 番号");
  await expect(usages.getByRole("status")).toContainText("一致する使用先が");
  await page
    .getByLabel("共有定義の使用先を検索", { exact: true })
    .fill("訳のある文言");
  const row = usages.getByRole("button", { name: /を表示$/ });
  const hidden = () =>
    row
      .locator("small")
      .last()
      .evaluate((node) => node.scrollHeight - node.clientHeight);
  await expect(row).toHaveCount(1);
  await expect.poll(hidden).toBeGreaterThan(5);
  await expect(row).toHaveAttribute(
    "title",
    new RegExp(`行き先: ${long}\\n番号: No\\. 2\\n`),
  );
  // キーボードで選ぶと、行が伸びて全文が出る。
  await page.keyboard.press("Tab");
  await expect(row).toBeFocused();
  await expect.poll(hidden).toBeLessThanOrEqual(1);
});
