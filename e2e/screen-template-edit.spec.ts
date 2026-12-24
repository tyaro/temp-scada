import { readFileSync } from "node:fs";
import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/screen-template.project.json" with { type: "json" };
import equipment from "../examples/read-presentation.project.json" with { type: "json" };
import { chooseTheme } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 画面のひな形の編集（#536 T1c）: ひな形にする → 引数と行を足す → 運転表示のページになる。
const template = sample.screens[1];
const button = sample.screens[0].objects.find(
  (object) => object.shape.type === "navButton",
)!;

async function openEditor(page: Page, project?: object) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  if (project)
    await openProject(page, {
      name: "screen-template.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project)),
    });
  await page.getByRole("button", { name: "編集", exact: true }).click();
}
const table = (page: Page) =>
  page.getByRole("table", { name: "インスタンスの表" });
const rows = (page: Page) => table(page).locator("[data-template-row]");
const screenRow = (page: Page, id: string) =>
  page.locator(`.project-sidebar [data-screen-id="${id}"]`);
async function screenAction(page: Page, id: string, name: string) {
  await screenRow(page, id).click({ button: "right" });
  await page.getByRole("menuitem", { name, exact: true }).click();
}

for (const theme of ["light", "dark"] as const)
  test(`a plain screen becomes a template with rows (${theme})`, async ({
    page,
  }, testInfo) => {
    await openEditor(page);
    await chooseTheme(page, theme);
    await page
      .getByRole("button", { name: "画面を追加（画面一覧）", exact: true })
      .click();
    const id = (await page
      .locator(".project-sidebar .screen-row.active")
      .getAttribute("data-screen-id"))!;
    await expect(table(page)).toHaveCount(0);
    await screenAction(page, id, "ひな形にする");
    await expect(rows(page)).toHaveCount(1);
    await expect(screenRow(page, id)).toContainText("ひな形・1 ページ");

    // 引数を足すと、行には引数の名前が仮の値で入る。
    await page.getByLabel("追加する引数の名前").fill("name");
    await page.getByRole("button", { name: "引数を追加", exact: true }).click();
    const first = page.getByLabel("1 行目の name", { exact: true });
    await expect(first).toHaveValue("name");
    await first.fill("1号機");

    // 未適用の値は、行を足すときに一緒に確定する。
    await page.getByRole("button", { name: "行を追加", exact: true }).click();
    await expect(rows(page)).toHaveCount(2);
    await expect(first).toHaveValue("1号機");
    await page.getByLabel("2 行目の name", { exact: true }).fill("2号機");
    await page.getByRole("button", { name: "表の値を適用" }).click();

    const screenName = page.locator(
      'form[data-editor-form="screen"] input[name="name"]',
    );
    await screenName.fill("装置 {name}");
    await screenName.press("Enter");
    await expect(screenRow(page, id)).toContainText("装置 {name}");
    await page.screenshot({ path: testInfo.outputPath("template-table.png") });

    // 引数の名前を変えると、書いた {name} も変わる。
    await page
      .getByRole("button", { name: "引数「name」の名前を変更" })
      .click();
    await page.getByLabel("引数「name」の新しい名前").fill("unit");
    await page.getByRole("button", { name: "変更", exact: true }).click();
    await expect(screenRow(page, id)).toContainText("装置 {unit}");
    await expect(page.getByLabel("2 行目の unit", { exact: true })).toHaveValue(
      "2号機",
    );
    // 取り消し・やり直しの対象。
    await page.locator(".project-sidebar").press("Control+z");
    await expect(screenRow(page, id)).toContainText("装置 {name}");
    await expect(page.getByLabel("2 行目の name", { exact: true })).toHaveValue(
      "2号機",
    );
  });

test("a row added in the table is a page a button can open", async ({
  page,
}) => {
  await openEditor(page, sample);
  await screenRow(page, template.id).click();
  await expect(rows(page)).toHaveCount(3);
  await page.getByRole("button", { name: "3 行目を複製" }).click();
  await expect(rows(page)).toHaveCount(4);
  await page.getByLabel("4 行目の name", { exact: true }).fill("4号機");
  await page.getByRole("button", { name: "表の値を適用" }).click();
  await expect(screenRow(page, template.id)).toContainText("ひな形・4 ページ");

  // メニューの 1 つ目のボタンの行き先を、増えたページに替える。
  await screenRow(page, sample.screens[0].id).click();
  await expect(table(page)).toHaveCount(0);
  await page
    .locator(".canvas-workspace")
    .locator(`[data-object-id="${button.id}"]`)
    .first()
    .click();
  const target = page.getByLabel("画面切替ボタンの行き先");
  await expect(target.locator("option", { hasText: "{name}" })).toHaveCount(0);
  await target.selectOption({ label: "分析装置 4号機" });
  await page.getByRole("button", { name: "変更を適用", exact: true }).click();
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const main = page
    .getByRole("region", { name: "運転表示" })
    .locator('[data-operator-region="main"]');
  await main
    .getByRole("button", { name: "1号機：分析装置 4号機へ移る" })
    .click();
  await expect(
    main.locator("text", { hasText: "4号機 運転" }).first(),
  ).toBeVisible();
});

test("the table takes no input while another project waits for an answer", async ({
  page,
}) => {
  const project = structuredClone(sample) as any;
  await openEditor(page, project);
  await screenRow(page, template.id).click();
  const value = page.getByLabel("1 行目の name", { exact: true });
  const translation = page.getByLabel("1 行目の name（英語）");
  await value.fill("予備機");
  await page.getByRole("button", { name: "表の値を適用" }).click();
  await page.getByRole("button", { name: "引数「name」の名前を変更" }).click();
  const rename = page.getByLabel("引数「name」の新しい名前");
  for (const input of [value, translation, rename])
    await expect(input).toBeEditable();

  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "other.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  const dialog = page.getByRole("dialog", {
    name: "Project を置き換えますか",
  });
  await expect(dialog).toBeVisible();
  for (const input of [value, translation, rename])
    await expect(input).not.toBeEditable();
  await dialog.getByRole("button", { name: "キャンセル" }).click();
  for (const input of [value, translation, rename])
    await expect(input).toBeEditable();
  await expect(value).toHaveValue("予備機");
});

test("a used row is not removed and the reason is shown", async ({ page }) => {
  await openEditor(page, sample);
  await screenRow(page, template.id).click();
  await page.getByRole("button", { name: "2 行目を削除" }).click();
  await expect(
    page.getByText("2 行目のページは画面切替ボタンの行き先です").first(),
  ).toBeVisible();
  await expect(rows(page)).toHaveCount(3);
  // 表は編集のときだけ出す（表示プレビューでは入力できない）。
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await expect(table(page)).toHaveCount(0);
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await expect(rows(page)).toHaveCount(3);
});

test("the canvas shows the chosen row while the template is edited", async ({
  page,
}, testInfo) => {
  await openEditor(page, sample);
  await screenRow(page, template.id).click();
  const canvas = page.locator(".canvas-workspace");
  const text = (value: string) =>
    canvas.locator("text", { hasText: value }).first();
  const select = page.getByLabel("表示する行");
  await expect(select).toHaveValue("");
  await expect(text("{name} 運転")).toBeVisible();

  // 一覧のページを選ぶと、ひな形がその行の値で開く。
  const pages = page.locator(".project-sidebar [data-template-page]");
  await expect(pages).toHaveText([
    "分析装置 1号機",
    "分析装置 2号機",
    "分析装置 3号機",
  ]);
  await pages.nth(1).click();
  await expect(select).toHaveValue(template.template!.instances[1].id);
  await expect(pages.nth(1)).toHaveAttribute("aria-pressed", "true");
  await expect(text("2号機 運転")).toBeVisible();

  // 画面名の欄はひな形のまま。欄の下に、この行での結果が出る（未適用の文字も）。
  const form = page.locator('form[data-editor-form="screen"]');
  const name = form.locator('input[name="name"]');
  await expect(name).toHaveValue("分析装置 {name}");
  const result = form.locator("[data-template-result]").first();
  await expect(result).toHaveText("この行では: 分析装置 2号機");
  await name.fill("装置 {nam}");
  await expect(result).toHaveText("引数「nam」は宣言にありません");
  await name.fill("装置 {name}");
  await expect(result).toHaveText("この行では: 装置 2号機");
  await name.press("Enter");
  await expect(pages.nth(2)).toHaveText("装置 3号機");

  // 行を表示したまま動かしても、変わるのはひな形で、{名前} は残る。
  const object = template.objects.find((o) => o.shape.type === "text")!;
  await canvas.locator(`[data-object-id="${object.id}"]`).first().click();
  const x = page.locator('#designer-inspector-panel input[name="x"]');
  await x.fill("77");
  await x.press("Enter");
  await page.screenshot({ path: testInfo.outputPath("template-row.png") });
  await select.selectOption({ label: "引数のまま" });
  await expect(text("{name} 運転")).toBeVisible();
  await expect(x).toHaveValue("77");

  // 表示プレビューでも行を選べる。
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await select.selectOption({ label: "3: 装置 3号機" });
  await expect(text("3号機 運転")).toBeVisible();
  // プレビューのボタンで別のページへ移ると、その行で開く。
  await screenRow(page, sample.screens[0].id).click();
  await expect(select).toHaveCount(0);
  await canvas
    .locator(`[data-object-id="${button.id}"] [data-nav-button]`)
    .click();
  await expect(select).toHaveValue(template.template!.instances[0].id);
  await expect(text("1号機 運転")).toBeVisible();
});

for (const start of [undefined, sample.screens[0].id])
  test(`the operator view opens ${start ? "the start screen" : "the shown row"}`, async ({
    page,
  }) => {
    const third = template.template!.instances[2].id;
    await openEditor(page, {
      ...sample,
      ...(start ? { operatorFrame: { startScreenId: start } } : {}),
    });
    await page.locator(`[data-template-page="${third}"]`).click();
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await page.getByRole("button", { name: "運転表示", exact: true }).click();
    // 開始画面の指定があればそれ、無ければ表示中の行のページから始まる。
    await expect(
      page.getByRole("region", { name: "運転表示" }),
    ).toHaveAttribute("data-operator-screen", start ?? third);
  });

test("each page operates its own equipment (#536 T2)", async ({ page }) => {
  const project = structuredClone(equipment) as any;
  const [pump] = project.equipment;
  const other = {
    ...structuredClone(pump),
    id: "0199f600-0000-7000-8000-000000000e01",
    code: "T2-OTHER",
    name: "2 台目",
    bindings: pump.bindings.map((binding: any) => ({
      ...binding,
      externalName: binding.externalName && `OTHER.${binding.externalName}`,
    })),
  };
  project.equipment.push(other);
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
  const linked = project.screens[0].objects.find(
    (object: any) => object.shape.equipmentId === pump.id,
  );
  delete linked.folderId;
  const rowIds = [
    "0199f600-0000-7000-8000-000000000e11",
    "0199f600-0000-7000-8000-000000000e12",
  ];
  const id = "0199f600-0000-7000-8000-000000000e10";
  project.screens.push({
    ...project.screens[0],
    id,
    name: "ポンプ {no}",
    folders: [],
    groups: [],
    objects: [{ ...linked, id: "0199f600-0000-7000-8000-000000000e20" }],
    template: {
      parameters: [{ name: "no" }],
      instances: [pump.id, other.id].map((target, index) => ({
        id: rowIds[index],
        values: { no: `${index + 1}` },
        equipment: { [pump.id]: target },
      })),
    },
  });
  await openEditor(page, project);
  await page.locator(`[data-template-page="${rowIds[1]}"]`).click();
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const panel = page.getByRole("region", { name: "機器の操作" });
  // 運転表示を開いた後は、手前（後ろに描いたほう）の小窓を使う。
  const running = panel.locator("[data-operation-slot='running']").last();
  const press = async (name: string) => {
    await running.getByRole("button", { name, exact: true }).click();
    await page
      .getByRole("dialog", { name: "操作の確認" })
      .getByRole("button", { name: "実行" })
      .click();
    await expect(running.locator("[data-operation-result]")).toContainText(
      "書込みました",
    );
    await expect(
      running.getByRole("button", { name, exact: true }),
    ).toHaveAttribute("aria-pressed", "true");
  };

  // 表示プレビュー: 2 行目を表示して押すと、小窓も書込みも 2 台目のもの。
  await page
    .locator(".canvas-workspace")
    .locator(`[data-equipment-link="${other.id}"]`)
    .first()
    .click();
  await expect(
    page.getByRole("dialog").filter({ has: panel }).first(),
  ).toContainText("T2-OTHER");
  await press("運転");

  // 運転表示: 2 行目のページにあるのは 2 台目だけ。
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const view = page.getByRole("region", { name: "運転表示" });
  await expect(view).toHaveAttribute("data-operator-screen", rowIds[1]);
  await expect(view.locator(`[data-equipment-link="${pump.id}"]`)).toHaveCount(
    0,
  );
  await view.locator(`[data-equipment-link="${other.id}"]`).first().click();
  await expect(
    running.getByRole("button", { name: "運転", exact: true }),
  ).toHaveAttribute("aria-pressed", "true");
  await press("停止");
});

for (const theme of ["light", "dark"] as const)
  test(`rows choose their own equipment in the table (${theme})`, async ({
    page,
  }, testInfo) => {
    const project = structuredClone(equipment) as any;
    const [pump, second] = project.equipment;
    const extra = (index: number, code: string) => ({
      ...structuredClone(pump),
      id: `0199f600-0000-7000-8000-000000000e0${index}`,
      code,
      name: code,
    });
    const third = extra(3, "P-103");
    project.equipment.push(third);
    const id = "0199f600-0000-7000-8000-000000000e10";
    const linked = project.screens[0].objects.find(
      (object: any) => object.shape.equipmentId === pump.id,
    );
    delete linked.folderId;
    project.screens.push({
      ...project.screens[0],
      id,
      name: "ポンプ",
      folders: [],
      groups: [],
      objects: [{ ...linked, id: "0199f600-0000-7000-8000-000000000e20" }],
    });
    await openEditor(page, project);
    await chooseTheme(page, theme);
    await screenAction(page, id, "ひな形にする");
    const choice = (row: number) =>
      page.getByLabel(`${row} 行目の機器（${pump.code}）`);
    await expect(choice(1)).toHaveValue(pump.id);

    // 行を足すと、空いている機器を候補に、行の機器を選んで確定する。
    await page.getByRole("button", { name: "行を追加", exact: true }).click();
    const picker = page.getByRole("group", { name: "足す行の機器" });
    await expect(rows(page)).toHaveCount(1);
    await expect(picker.getByRole("combobox")).toHaveValue(second.id);
    await page.screenshot({ path: testInfo.outputPath("picker.png") });
    await picker.getByRole("button", { name: "この機器で行を追加" }).click();
    await expect(rows(page)).toHaveCount(2);
    await expect(picker).toHaveCount(0);
    await expect(choice(2)).toHaveValue(second.id);
    await page.screenshot({ path: testInfo.outputPath("equipment.png") });

    // 同じ機器を 2 つの行に選ぶと断る。入れ替えは一度に適用できる。
    const apply = page.getByRole("button", { name: "表の値を適用" });
    await choice(2).selectOption(pump.id);
    await apply.click();
    await expect(
      page.getByText(`機器「${pump.code}」は 1 行目でも使っています`).first(),
    ).toBeVisible();
    await choice(1).selectOption(third.id);
    await apply.click();
    const pages = page.locator("[data-template-page]");
    const shown = (equipmentId: string) =>
      page.locator(`.canvas-workspace [data-equipment-link="${equipmentId}"]`);
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await pages.nth(0).click();
    await expect(shown(third.id).first()).toBeVisible();
    await pages.nth(1).click();
    await expect(shown(pump.id).first()).toBeVisible();
    await page.getByRole("button", { name: "編集", exact: true }).click();

    // 全ページで共通にすると列が消え、行ごとに戻すときは選び直す。
    await page
      .getByRole("button", {
        name: `機器「${pump.code}」を全ページで共通にする`,
      })
      .click();
    await expect(choice(1)).toHaveCount(0);
    await page
      .getByRole("button", { name: `機器「${pump.code}」を行ごとに選ぶ` })
      .click();
    await page.getByRole("button", { name: "この機器にする" }).click();
    await expect(choice(1)).toHaveValue(pump.id);
    await expect(choice(2)).toHaveValue(second.id);

    // 部品を置く前に、別の機器の列を足せる。
    await page.getByLabel("ひな形で使う機器").selectOption(third.id);
    await page
      .getByRole("group", { name: "ひな形の機器" })
      .getByRole("button", { name: "全ページで共通にする", exact: true })
      .click();
    await expect(
      page.locator(`[data-template-equipment="${third.id}"]`),
    ).toContainText("全ページで共通");
  });

test("equipment is assigned before its part is placed (#669 review)", async ({
  page,
}) => {
  const project = structuredClone(equipment) as any;
  const [pump, second] = project.equipment;
  const third = {
    ...structuredClone(pump),
    id: "0199f600-0000-7000-8000-000000000e03",
    code: "P-103",
    name: "3 台目",
  };
  project.equipment.push(third);
  const id = "0199f600-0000-7000-8000-000000000e10";
  const objectId = "0199f600-0000-7000-8000-000000000e20";
  const linked = structuredClone(
    project.screens[0].objects.find(
      (object: any) => object.shape.equipmentId === pump.id,
    ),
  );
  delete linked.folderId;
  delete linked.shape.equipmentId;
  project.screens.push({
    ...project.screens[0],
    id,
    name: "ポンプ {no}",
    folders: [],
    groups: [],
    objects: [{ ...linked, id: objectId }],
    template: {
      parameters: [{ name: "no" }],
      instances: [1, 2].map((no) => ({
        id: `0199f600-0000-7000-8000-000000000e1${no}`,
        values: { no: `${no}` },
      })),
    },
  });
  await openEditor(page, project);
  await screenRow(page, id).click();
  const tools = page.getByRole("group", { name: "ひな形の機器" });
  await page.getByLabel("ひな形で使う機器").selectOption(pump.id);
  await tools
    .getByRole("button", { name: "行ごとに選ぶ", exact: true })
    .click();
  const column = page.getByRole("group", {
    name: `機器「${pump.code}」を行ごとに選ぶ`,
  });
  // 同じ機器を 2 つの行に選ぶと、その場で断る。
  const confirm = column.getByRole("button", { name: "この機器にする" });
  await column.getByLabel("2 行目").selectOption(pump.id);
  await expect(column.getByRole("alert")).toHaveText(
    `機器「${pump.code}」を 2 か所で選んでいます`,
  );
  await expect(confirm).toBeDisabled();
  await column.getByLabel("2 行目").selectOption(second.id);
  await expect(column.getByRole("alert")).toHaveCount(0);

  // 未適用の値があっても、片付けた後に列が足され、選ぶ欄は閉じる。
  const value = page.getByLabel("1 行目の no", { exact: true });
  await value.fill("一");
  await confirm.click();
  await expect(column).toHaveCount(0);
  await expect(value).toHaveValue("一");
  await expect(page.getByLabel(`2 行目の機器（${pump.code}）`)).toHaveValue(
    second.id,
  );

  // 行の追加も同じ。足した行の機器と重なる欄が残らない。
  await value.fill("1号機");
  await page.getByRole("button", { name: "行を追加", exact: true }).click();
  const added = page.getByRole("group", { name: "足す行の機器" });
  await added.getByRole("button", { name: "この機器で行を追加" }).click();
  await expect(added).toHaveCount(0);
  await expect(rows(page)).toHaveCount(3);
  await expect(value).toHaveValue("1号機");

  // 割り付けた機器は、部品に使える。
  await page
    .locator(`.canvas-workspace [data-object-id="${objectId}"]`)
    .first()
    .click();
  const form = page.locator('form[data-editor-form="object"]');
  await form
    .getByRole("combobox", { name: "関連付ける機器", exact: true })
    .selectOption(pump.id);
  await form.getByRole("button", { name: "変更を適用", exact: true }).click();
  await page.locator("[data-template-page]").nth(2).click();
  await expect(
    page.locator(`.canvas-workspace [data-equipment-link="${third.id}"]`),
  ).toHaveCount(0);
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await expect(
    page
      .locator(`.canvas-workspace [data-equipment-link="${third.id}"]`)
      .first(),
  ).toBeVisible();
});

for (const theme of ["light", "dark"] as const)
  test(`the table goes out and comes back as CSV (${theme})`, async ({
    page,
  }, testInfo) => {
    const project = structuredClone(equipment) as any;
    const id = "0199f600-0000-7000-8000-000000000e10";
    const row = (no: number) => `0199f600-0000-7000-8000-000000000e1${no}`;
    project.screens.push({
      ...project.screens[0],
      id,
      name: "ポンプ {no}",
      folders: [],
      groups: [],
      objects: [],
      template: {
        parameters: [{ name: "no" }],
        instances: [1, 2].map((no) => ({
          id: row(no),
          values: { no: `${no}` },
        })),
      },
    });
    await openEditor(page, project);
    await chooseTheme(page, theme);
    await screenRow(page, id).click();
    const value = (no: number) =>
      page.getByLabel(`${no} 行目の no`, { exact: true });
    const load = (text: string) =>
      page.getByLabel("ひな形の表の CSV", { exact: true }).setInputFiles({
        name: "rows.csv",
        mimeType: "text/csv",
        buffer: Buffer.from(text),
      });
    const saved = page.waitForEvent("download");
    await page.getByRole("button", { name: "CSV に書き出す" }).click();
    const file = await saved;
    expect(file.suggestedFilename()).toBe("template-ポンプ {no}.csv");
    const csv = readFileSync((await file.path())!, "utf8");
    expect(csv).toBe(`\uFEFFid,no\r\n${row(1)},1\r\n${row(2)},2\r\n`);

    // 問題があるときは理由を示し、取り込めない。
    const check = page.getByRole("group", { name: "CSV の取り込みの確認" });
    const confirm = check.getByRole("button", { name: "取り込む" });
    await load(`id,no\n${row(9)},9\n`);
    await expect(check.getByRole("alert")).toContainText(
      "2 行目: id が表にありません",
    );
    await expect(confirm).toBeDisabled();
    await page.screenshot({ path: testInfo.outputPath("problem.png") });

    // 件数を見てから取り込む。CSV に無い行は残る。
    await load(`id,no\n${row(2)},二\n,3\n`);
    await expect(check.locator("[data-template-csv-summary]")).toHaveText(
      /足す行 1 件・変わる行 1 件・同じ行 0\s*件。CSV に無い 1 行はそのまま残ります。/,
    );
    await page.screenshot({ path: testInfo.outputPath("confirm.png") });
    await expect(rows(page)).toHaveCount(2);

    // 未適用の入力で件数が変わるときは、示し直してから取り込む。
    await value(2).fill("二");
    await confirm.click();
    await expect(check.getByRole("status")).toContainText("表が変わりました");
    await expect(check.locator("[data-template-csv-summary]")).toContainText(
      "変わる行 0 件",
    );
    await expect(rows(page)).toHaveCount(2);
    await confirm.click();
    await expect(check).toHaveCount(0);
    await expect(rows(page)).toHaveCount(3);
    await expect(value(1)).toHaveValue("1");
    await expect(value(2)).toHaveValue("二");
    await expect(value(3)).toHaveValue("3");
    await page.getByRole("button", { name: "元に戻す", exact: true }).click();
    await expect(rows(page)).toHaveCount(2);
  });

for (const theme of ["light", "dark"] as const)
  test(`a part is hidden on one page only (${theme}) (#536 T4)`, async ({
    page,
  }, testInfo) => {
    const text = template.objects.find((o) => o.shape.type === "text")!;
    const [first, second] = template.template!.instances;
    await openEditor(page, sample);
    await chooseTheme(page, theme);
    const canvas = page.locator(".canvas-workspace");
    const part = canvas.locator(`[data-object-id="${text.id}"]`).first();
    const group = page.getByRole("group", { name: "このページで隠す部品" });
    const hide = group.getByRole("button", {
      name: "選んだ部品をこのページで隠す",
    });

    // 引数のまま表示しているときは、どのページか決まらないので出さない。
    await screenRow(page, template.id).click();
    await expect(group).toHaveCount(0);
    await page.locator(`[data-template-page="${second.id}"]`).click();
    await expect(hide).toBeDisabled();
    await part.click();
    await hide.click();
    await expect(part).toBeHidden();
    await expect(hide).toBeDisabled();
    await expect(rows(page).nth(1).locator("th")).toHaveText("2（1 個を隠す）");
    await group.getByText("隠した部品 1 個").click();
    await page.screenshot({ path: testInfo.outputPath("hidden-part.png") });
    await page.locator(`[data-template-page="${first.id}"]`).click();
    await expect(part).toBeVisible();

    // 運転表示でも、2 号機のページだけに無い。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await expect(group).toHaveCount(0);
    await page.locator(`[data-template-page="${second.id}"]`).click();
    await expect(
      canvas.locator("text", { hasText: "2号機 運転" }).first(),
    ).toBeVisible();
    await expect(part).toHaveCount(0);
    const view = page.getByRole("region", { name: "運転表示" });
    for (const [row, unit, count] of [
      [first, "1号機", 1],
      [second, "2号機", 0],
    ] as const) {
      await page.locator(`[data-template-page="${row.id}"]`).click();
      await page.getByRole("button", { name: "運転表示", exact: true }).click();
      await expect(view).toHaveAttribute("data-operator-screen", row.id);
      await expect(
        view.locator("text", { hasText: `${unit} 運転` }).first(),
      ).toBeVisible();
      await expect(
        view.locator("text", { hasText: `分析装置 ${unit}` }),
      ).toHaveCount(count);
      await page.keyboard.press("Escape");
      await expect(view).toHaveCount(0);
    }

    // 出すと元に戻る。取り消すと、また隠れる。
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await group.getByText("隠した部品 1 個").click();
    await group.getByRole("button", { name: /をこのページに出す$/u }).click();
    await expect(part).toBeVisible();
    await page.keyboard.press("Control+z");
    await expect(part).toBeHidden();
  });

test("a hidden part's equipment is free for other rows (#536 T4)", async ({
  page,
}) => {
  const project = structuredClone(equipment) as unknown as typeof sample & {
    equipment: { id: string; typeId: string; code: string; name: string }[];
  };
  const screen = project.screens[0] as (typeof project.screens)[0] & {
    template?: object;
  };
  const placed = screen.objects.filter(
    (object) => "equipmentId" in object.shape,
  );
  expect(placed.length).toBeGreaterThan(0);
  const used = [
    ...new Set(
      placed.map(
        ({ shape }) =>
          (shape as unknown as { equipmentId: string }).equipmentId,
      ),
    ),
  ];
  const own = Object.fromEntries(used.map((id) => [id, id]));
  const ids = [1, 2].map((n) => `019c0536-0000-7000-8000-000000000f0${n}`);
  screen.template = {
    parameters: [],
    instances: [
      { id: ids[0], values: {}, equipment: own },
      {
        id: ids[1],
        values: {},
        equipment: own,
        hiddenObjectIds: placed.map(({ id }) => id),
      },
    ],
  };
  await openEditor(page, project);
  await screenRow(page, screen.id).click();
  await expect(rows(page)).toHaveCount(2);
  // 部品を隠した行を写すときは、使わない機器を聞かない。
  await page.getByRole("button", { name: "2 行目を複製" }).click();
  await expect(rows(page)).toHaveCount(3);
  // 重なる機器の部品は、理由を示して出さない。
  await page.locator(`[data-template-page="${ids[1]}"]`).click();
  const group = page.getByRole("group", { name: "このページで隠す部品" });
  await group.getByText(/^隠した部品/u).click();
  await group.getByRole("button", { name: "すべて出す" }).click();
  await expect(
    page.getByText(/は 1 行目でも使っています/u).first(),
  ).toBeVisible();
  await expect(group.getByText(/^隠した部品/u)).toBeVisible();
});

test("a button steps through the pages of the table (#536 T4)", async ({
  page,
}, testInfo) => {
  const project = structuredClone(sample);
  const source = project.screens[1].objects.find(
    (object) => object.shape.type === "navButton",
  )!;
  const id = "019c0536-0000-7000-8000-000000000e10";
  project.screens[1].objects.push({
    ...structuredClone(source),
    id,
    order: 90,
    x: source.x + 300,
  });
  const [first, second, third] = template.template!.instances;
  await openEditor(page, project);
  // 普通の画面のボタンには、次・前のページを出さない。
  const target = page.getByLabel("画面切替ボタンの行き先");
  const canvas = page.locator(".canvas-workspace");
  await canvas.locator(`[data-object-id="${button.id}"]`).first().click();
  await expect(target.locator('option[value="back"]')).toHaveCount(1);
  await expect(target.locator('option[value="nextPage"]')).toHaveCount(0);

  await page.locator(`[data-template-page="${second.id}"]`).click();
  await canvas.locator(`[data-object-id="${id}"]`).first().click();
  await target.selectOption("nextPage");
  await page.getByLabel("ボタンの文字", { exact: true }).fill("次の台");
  await page.getByRole("button", { name: "変更を適用", exact: true }).click();
  await expect(target).toHaveValue("nextPage");
  await page.screenshot({ path: testInfo.outputPath("next-page.png") });

  // 表示プレビュー: 2 号機 → 3 号機。最後の行では押せない。
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const row = page.getByLabel("表示する行");
  await canvas
    .getByRole("button", { name: "次の台：分析装置 3号機へ移る" })
    .click();
  await expect(row).toHaveValue(third.id);
  await expect(canvas.getByRole("button", { name: /^次の台/u })).toHaveCount(0);
  await expect(
    canvas.locator(`[data-object-id="${id}"] [data-nav-disabled]`),
  ).toHaveCount(1);

  // 運転表示でも同じ。
  await row.selectOption(first.id);
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  const view = page.getByRole("region", { name: "運転表示" });
  await expect(view).toHaveAttribute("data-operator-screen", first.id);
  for (const [name, next] of [
    ["2号機", second.id],
    ["3号機", third.id],
  ]) {
    await view
      .getByRole("button", { name: `次の台：分析装置 ${name}へ移る` })
      .click();
    await expect(view).toHaveAttribute("data-operator-screen", next);
  }
  await expect(view.getByRole("button", { name: /^次の台/u })).toHaveCount(0);
});
