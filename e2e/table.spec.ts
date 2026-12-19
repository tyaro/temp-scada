import { test, expect, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import stateSample from "../examples/state-color.project.json" with { type: "json" };
import {
  chooseTheme,
  fileCommand,
  mainCanvas,
  selectPanel,
} from "./helpers/designer";
import { openProject } from "./helpers/project-files";

const tableId = "0199f6aa-0000-7000-8000-000000000901";
function tableProject() {
  const project = structuredClone(sample) as any;
  project.screens[0].objects.push({
    id: tableId,
    order: 900,
    x: 560,
    y: 40,
    width: 300,
    height: 90,
    rotation: 0,
    fill: "#e5e7eb",
    shape: {
      type: "table",
      columns: [2, 1, 1],
      rows: [1, 1, 1],
      cells: [
        [
          { text: "工程", fill: "#334155" },
          { text: "開始", fill: "#334155" },
          { text: "完了", fill: "#334155" },
        ],
        [{ text: "搾汁" }, { text: "08:00", color: "#22c55e" }, { text: "" }],
        [{ text: "糖化" }, { text: "" }, { text: "" }],
      ],
      style: { fontSize: 14, fontWeight: "normal", align: "center" },
      border: { color: "#94a3b8", width: 1 },
      background: "#0f172a",
    },
  });
  return project;
}

async function open(page: Page) {
  await openProject(page, {
    name: "table.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(tableProject())),
  });
}

async function save(page: Page) {
  const downloading = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  return JSON.parse(
    await readFile((await (await downloading).path())!, "utf8"),
  );
}

for (const theme of ["light", "dark"] as const)
  test(`a table draws its cells, fills and grid in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await open(page);
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const table = mainCanvas(page).locator(
      `[data-object-id="${tableId}"] [data-table]`,
    );
    await expect(table).toHaveAttribute("data-table-rows", "3");
    await expect(table).toHaveAttribute("data-table-columns", "3");
    // 列幅 2:1:1 で 300 を分ける。
    const second = table.locator('[data-table-cell="1:1"]');
    await expect(second).toHaveAttribute("x", "150");
    await expect(second).toHaveAttribute("y", "30");
    await expect(second).toHaveAttribute("width", "75");
    await expect(second.locator("[data-table-text]")).toHaveText("08:00");
    await expect(second.locator("[data-table-text]")).toHaveAttribute(
      "fill",
      "#22c55e",
    );
    await expect(
      table.locator('[data-table-cell="0:0"] [data-table-text]'),
    ).toHaveAttribute("fill", "#e5e7eb");
    await expect(table.locator('[data-table-cell="0:2"] rect')).toHaveAttribute(
      "fill",
      "#334155",
    );
    // 空のセルは文字を描かない。
    await expect(
      table.locator('[data-table-cell="1:2"] [data-table-text]'),
    ).toHaveCount(0);
    await expect(table.locator("[data-table-grid]")).toHaveAttribute(
      "d",
      "M150 0V90M225 0V90M0 30H300M0 60H300",
    );
    await expect(table.locator("[data-table-background]")).toHaveAttribute(
      "fill",
      "#0f172a",
    );
    await expect(page.locator(".error")).toHaveCount(0);
  });

test("the Inspector edits a table with tab-separated text and colors", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await open(page);
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${tableId}"]`).click();
  const form = page.locator('form[data-editor-form="object"]');
  const text = form.getByLabel("セルの文字", { exact: true });
  await expect(text).toHaveValue("工程\t開始\t完了\n搾汁\t08:00\t\n糖化\t\t");
  await expect(form.getByLabel("列幅の比", { exact: true })).toHaveValue(
    "2, 1, 1",
  );
  await expect(form.getByLabel("セルの塗り", { exact: true })).toHaveValue(
    "#334155\t#334155\t#334155",
  );

  // Tab はタブを入れる（フォーカスは移らない）。
  await text.fill("");
  await text.pressSequentially("A");
  await text.press("Tab");
  await text.pressSequentially("B");
  await expect(text).toBeFocused();
  await expect(text).toHaveValue("A\tB");
  await text.press("Enter");
  await text.pressSequentially("C");
  await form.getByLabel("列幅の比", { exact: true }).fill("");
  await form.getByLabel("セルの塗り", { exact: true }).fill("\t#ff0000");
  // 色の表は位置で対応するので、文字の表を組み替えたら文字色の表も空にする。
  await form.getByLabel("セルの文字色", { exact: true }).fill("");
  await form.getByLabel("表の罫線", { exact: true }).selectOption("none");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(form.getByLabel("表の罫線", { exact: true })).toHaveValue(
    "none",
  );
  const table = mainCanvas(page).locator(
    `[data-object-id="${tableId}"] [data-table]`,
  );
  await expect(table).toHaveAttribute("data-table-rows", "2");
  await expect(table).toHaveAttribute("data-table-columns", "2");
  await expect(table.locator("[data-table-grid]")).toHaveCount(0);

  // 表より大きい色の表は拒否し、保存済みの表は変わらない。
  await form
    .getByLabel("セルの塗り", { exact: true })
    .fill("#000000\t#000000\t#000000");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(
    page.getByText(/セルの塗りの列が表の列（2列）より多く/).first(),
  ).toBeVisible();
  await expect(table).toHaveAttribute("data-table-columns", "2");
  // 未適用の入力が残ると保存の前に確認が出るので、正しい値へ戻して適用する。
  await form.getByLabel("セルの塗り", { exact: true }).fill("\t#ff0000");
  await form.getByRole("button", { name: "変更を適用" }).click();

  const project = await save(page);
  const saved = project.screens[0].objects.find(
    (object: { id: string }) => object.id === tableId,
  );
  expect(saved.shape).toEqual({
    type: "table",
    columns: [1, 1],
    rows: [1, 1],
    cells: [
      [{ text: "A" }, { text: "B", fill: "#ff0000" }],
      [{ text: "C" }, { text: "" }],
    ],
    style: { fontSize: 14, fontWeight: "normal", align: "center" },
    background: "#0f172a",
  });
});

test("a table is added from the part palette and cannot be flipped", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await selectPanel(page, "部品");
  const palette = page.getByRole("region", {
    name: "部品パレット",
    exact: true,
  });
  await palette.getByRole("searchbox", { name: "部品を検索" }).fill("工程表");
  await palette.getByRole("button", { name: "表を追加", exact: true }).click();
  const project = await save(page);
  const placed = project.screens[0].objects.at(-1);
  expect(placed.shape.type).toBe("table");
  expect(
    placed.shape.cells.map((row: { text: string }[]) => row.length),
  ).toEqual([3, 3, 3]);
  // 追加した表は選択中のまま。文字を含むので反転できない。
  await page
    .getByRole("menubar")
    .getByRole("menuitem", { name: "編集", exact: true })
    .click();
  await expect(
    page.getByRole("menuitem", { name: "左右反転", exact: true }),
  ).toBeDisabled();
});

/** Same test-only read source as numeric-format.spec.ts. */
async function fixtureEntry(page: Page) {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /if \("__TAURI_INTERNALS__" in window\) \{[\s\S]*?\} else \{\s*mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);\s*\}/;
    expect(original).toMatch(mount);
    const injected = `
      import { createSubscriber } from "/node_modules/.vite/deps/svelte_reactivity.js";
      const trackSource = createSubscriber(() => () => {});
      const h = window.__readHarness = {};
      const source = {subscribe(project, begin) {
        h.delivery = begin();
        return () => {};
      }};
      mount(App, {target: document.getElementById("app"), props: {get readSource() {trackSource(); return source;}}});
    `;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

async function send(
  page: Page,
  sequence: number,
  name: "good" | "stale",
  numericValue?: number,
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === name)!.update,
  ) as any;
  update.sequence = sequence;
  // カタログにないタグは未解決として届く（Text plan に全タグが要る）。
  update.text.readings["Demo.Missing"] = { state: "unresolved" };
  if (numericValue !== undefined) {
    update.text.readings["Demo.Number"].numericValue = numericValue;
    for (const row of update.slots.slots)
      if (row.externalName === "Demo.Number")
        row.reading.value = { type: "number", value: numericValue };
  }
  return page.evaluate(
    (update) => (window as any).__readHarness.delivery.receive(update),
    update,
  );
}

test("bound table cells show the reading with their format and missing readings", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await fixtureEntry(page);
  await page.goto("/");
  const project = tableProject();
  const cells = project.screens[0].objects.at(-1).shape.cells;
  cells[1][1] = {
    text: "08:00",
    color: "#22c55e",
    binding: { externalName: "Demo.Number" },
    format: { decimals: 2, unit: "m3/h" },
  };
  cells[1][2] = { text: "", binding: { externalName: "Demo.Missing" } };
  await openProject(page, {
    name: "table-binding.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const table = mainCanvas(page).locator(
    `[data-object-id="${tableId}"] [data-table]`,
  );
  const value = table.locator('[data-table-cell="1:1"]');
  const missing = table.locator('[data-table-cell="1:2"]');
  await expect(value).toHaveAttribute("data-table-cell-tag", "Demo.Number");
  await expect(missing).toHaveAttribute("data-table-cell-tag", "Demo.Missing");
  // 固定の文字のセルにはタグの属性を付けない。
  await expect(
    table.locator('[data-table-cell="1:0"][data-table-cell-tag]'),
  ).toHaveCount(0);

  expect(await send(page, 1, "good", 12.346)).toBe(true);
  await expect(value.locator("[data-table-text]")).toHaveText("12.35 m3/h");
  await expect(value).toHaveAttribute("data-table-cell-state", "good");
  // 文字色の規則は第1段のまま（セルの文字色）。
  await expect(value.locator("[data-table-text]")).toHaveAttribute(
    "fill",
    "#22c55e",
  );
  await expect(value.locator("title")).toHaveText("Demo.Number · Good");
  // 値のないタグは保存した文字に戻らず、欠測として出す。
  await expect(missing.locator("[data-table-text]")).toHaveText("-- · 未解決");
  await expect(missing).toHaveAttribute("data-table-cell-state", "unresolved");
  await expect(missing.locator("title")).toHaveText("Demo.Missing · 未解決");

  expect(await send(page, 2, "stale")).toBe(true);
  // 更新停止は単位を出さない（Text の数値表示と同じ）。
  await expect(value.locator("[data-table-text]")).toHaveText("-- · 更新停止");
  await expect(value).toHaveAttribute("data-table-cell-state", "stale");
  await expect(page.locator(".error")).toHaveCount(0);
});

// #303 第1段: bit のセルは画面直下の Text と同じ bool 表示で文字と色を変え、
// stateTarget が fill なら状態の色をセルの塗りに使う（文字色は固定）。
const RUN = { text: "運転", color: "#16a34a" };
const STOP = { text: "停止", color: "#334155" };
const UNKNOWN = "#d97706";
async function sendBits(
  page: Page,
  sequence: number,
  bits: Record<string, boolean | "unresolved">,
  projectRevision = 1,
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
  // 編集で上がった Project の版に合わせる。
  update.text.projectRevision = update.slots.projectRevision = projectRevision;
  for (const [name, value] of Object.entries(bits)) {
    // Good の読取には由来が要る（Demo.Number と同じ由来を使う）。
    if (value !== "unresolved")
      update.text.provenance[name] = update.text.provenance["Demo.Number"];
    update.text.readings[name] =
      value === "unresolved"
        ? { state: "unresolved" }
        : {
            state: "resolved",
            quality: "good",
            numericValue: null,
            boolValue: value,
          };
  }
  return page.evaluate(
    (update) => (window as any).__readHarness.delivery.receive(update),
    update,
  );
}
for (const theme of ["light", "dark"] as const)
  test(`bool table cells change text, text color and fill by bit in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    const project = tableProject();
    const shape = project.screens[0].objects.at(-1).shape;
    const boolDisplay = { true: RUN, false: STOP, unknownColor: UNKNOWN };
    const bit = (externalName: string, stateTarget?: "fill") => ({
      text: "",
      fill: "#f1f5f9",
      color: "#0f172a",
      binding: { externalName },
      boolDisplay,
      ...(stateTarget ? { stateTarget } : {}),
    });
    shape.columns = [1, 1];
    shape.rows = [1, 1, 1, 1];
    shape.cells = [
      [{ text: "連動起動可" }, bit("Demo.RunA", "fill")],
      [{ text: "連動運転中" }, bit("Demo.RunB", "fill")],
      [{ text: "未解決" }, bit("Demo.Missing", "fill")],
      [{ text: "文字色" }, bit("Demo.RunA")],
    ];
    await openProject(page, {
      name: "table-bool.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project)),
    });
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const table = mainCanvas(page).locator(
      `[data-object-id="${tableId}"] [data-table]`,
    );
    const cell = (row: number) => table.locator(`[data-table-cell="${row}:1"]`);
    const expectCell = async (
      row: number,
      text: string,
      state: string,
      textFill: string,
      rectFill: string,
    ) => {
      await expect(cell(row).locator("[data-table-text]")).toHaveText(text);
      await expect(cell(row)).toHaveAttribute("data-table-cell-state", state);
      await expect(cell(row).locator("[data-table-text]")).toHaveAttribute(
        "fill",
        textFill,
      );
      await expect(cell(row).locator("rect")).toHaveAttribute("fill", rectFill);
    };

    expect(
      await sendBits(page, 1, {
        "Demo.RunA": true,
        "Demo.RunB": false,
        "Demo.Missing": "unresolved",
      }),
    ).toBe(true);
    // 塗りに使うセル: 状態の色で塗り、文字色はセルの色のまま。
    await expectCell(0, RUN.text, "true", "#0f172a", RUN.color);
    await expectCell(1, STOP.text, "false", "#0f172a", STOP.color);
    // 取得不能は理由の文字と unknownColor の塗り（false の色を代用しない）。
    await expectCell(2, "-- · 未解決", "unresolved", "#0f172a", UNKNOWN);
    // 文字に使うセル: 状態の色を文字色にし、塗りはセルの塗りのまま。
    await expectCell(3, RUN.text, "true", RUN.color, "#f1f5f9");
    for (const row of [0, 1, 2])
      await expect(cell(row)).toHaveAttribute("data-table-cell-state-fill", "");
    await expect(
      table.locator('[data-table-cell="3:1"][data-table-cell-state-fill]'),
    ).toHaveCount(0);
    await expect(cell(0).locator("title")).toHaveText("Demo.RunA · Good");

    expect(
      await sendBits(page, 2, {
        "Demo.RunA": false,
        "Demo.RunB": true,
        "Demo.Missing": "unresolved",
      }),
    ).toBe(true);
    await expectCell(0, STOP.text, "false", "#0f172a", STOP.color);
    await expectCell(1, RUN.text, "true", "#0f172a", RUN.color);
    await expectCell(3, STOP.text, "false", STOP.color, "#f1f5f9");

    expect(
      await sendBits(page, 3, {
        "Demo.RunA": "unresolved",
        "Demo.RunB": true,
        "Demo.Missing": "unresolved",
      }),
    ).toBe(true);
    await expectCell(0, "-- · 未解決", "unresolved", "#0f172a", UNKNOWN);
    await expectCell(3, "-- · 未解決", "unresolved", UNKNOWN, "#f1f5f9");
    await expect(page.locator(".error")).toHaveCount(0);
  });

test("the Inspector binds table cells to tags with a format", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await open(page);
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${tableId}"]`).click();
  const form = page.locator('form[data-editor-form="object"]');
  await expect(form.getByLabel("セルのタグ", { exact: true })).toHaveValue("");
  await form.getByLabel("セルのタグ", { exact: true }).fill("\n\tDemo.Number");
  // タグのないセルの書式は拒否する。
  await form.getByLabel("セルの書式", { exact: true }).fill("1;");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(
    page.getByText(/タグも機器のslotもないセル/).first(),
  ).toBeVisible();
  await form.getByLabel("セルの書式", { exact: true }).fill("\n\t1;℃");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(form.getByLabel("セルの書式", { exact: true })).toHaveValue(
    "\n\t1;℃",
  );
  const project = await save(page);
  const saved = project.screens[0].objects.find(
    (object: { id: string }) => object.id === tableId,
  );
  expect(saved.shape.cells[1][1]).toEqual({
    text: "08:00",
    color: "#22c55e",
    binding: { externalName: "Demo.Number" },
    format: { decimals: 1, unit: "℃" },
  });
});

// #303 第2段: Inspector の「セルの状態表示」で bool の表示と塗りを設定し、描画に反映する。
test("the Inspector sets a bool display painted to a table cell's fill", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await fixtureEntry(page);
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const project = tableProject();
  const cells = project.screens[0].objects.at(-1).shape.cells;
  cells[1][1] = {
    text: "",
    fill: "#f1f5f9",
    color: "#0f172a",
    binding: { externalName: "Demo.RunA" },
    format: { decimals: 1 },
  };
  await openProject(page, {
    name: "table-states.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${tableId}"]`).click();
  const form = page.locator('form[data-editor-form="object"]');
  const states = form.getByRole("region", { name: "セルの状態表示" });
  await expect(
    states.getByLabel("状態表示のセル", { exact: true }),
  ).toHaveValue("1:1");
  await expect(
    states.getByRole("option", { name: "2:2 · Demo.RunA", exact: true }),
  ).toHaveCount(1);
  const editor = states.locator('[data-table-cell-state-editor="1:1"]');
  await editor
    .getByLabel("bool の表示を使う", { exact: true })
    .selectOption("enabled");
  // 使うにすると、そのセルの書式を下書きから消す（同時に持てない）。
  await expect(form.getByLabel("セルの書式", { exact: true })).toHaveValue("");
  await editor.getByLabel("true の文字", { exact: true }).fill(RUN.text);
  await editor.getByLabel("true の文字の訳（en）").fill("Running");
  await editor.getByLabel("true の色", { exact: true }).fill(RUN.color);
  await editor.getByLabel("false の文字", { exact: true }).fill(STOP.text);
  await editor.getByLabel("false の色", { exact: true }).fill(STOP.color);
  await editor.getByLabel("取得不能の色", { exact: true }).fill(UNKNOWN);
  await editor
    .getByLabel("状態の色の使い先", { exact: true })
    .selectOption("fill");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(page.locator(".error")).toHaveCount(0);
  await expect(
    editor.getByLabel("状態の色の使い先", { exact: true }),
  ).toHaveValue("fill");

  // 保存した形を確かめ、表示プレビューで描画を確かめる。
  const saved = await save(page);
  expect(saved.screens[0].objects.at(-1).shape.cells[1][1]).toEqual({
    text: "",
    fill: "#f1f5f9",
    color: "#0f172a",
    binding: { externalName: "Demo.RunA" },
    boolDisplay: {
      true: { ...RUN, textTranslations: { en: "Running" } },
      false: STOP,
      unknownColor: UNKNOWN,
    },
    stateTarget: "fill",
  });
  const revision = saved.manifest.projectRevision;
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const cell = mainCanvas(page).locator(
    `[data-object-id="${tableId}"] [data-table] [data-table-cell="1:1"]`,
  );
  expect(await sendBits(page, 1, { "Demo.RunA": true }, revision)).toBe(true);
  await expect(cell.locator("[data-table-text]")).toHaveText(RUN.text);
  await expect(cell.locator("[data-table-text]")).toHaveAttribute(
    "fill",
    "#0f172a",
  );
  await expect(cell.locator("rect")).toHaveAttribute("fill", RUN.color);
  expect(await sendBits(page, 2, { "Demo.RunA": false }, revision)).toBe(true);
  await expect(cell.locator("[data-table-text]")).toHaveText(STOP.text);
  await expect(cell.locator("rect")).toHaveAttribute("fill", STOP.color);
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  const word = page
    .getByRole("region", { name: "Operator view" })
    .locator(
      `[data-object-id="${tableId}"] [data-table-cell="1:1"] [data-table-text]`,
    );
  await expect(word).toHaveText(STOP.text);
  await expect(word).toHaveAttribute("lang", "ja");
  expect(await sendBits(page, 3, { "Demo.RunA": true }, revision)).toBe(true);
  await expect(word).toHaveText("Running");
  await expect(word).toHaveAttribute("lang", "en");
});

test("the Inspector keeps each table cell's state draft while switching cells", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const [OPEN, SHUT] = ["開", "閉"];
  const project = tableProject();
  const cells = project.screens[0].objects.at(-1).shape.cells;
  cells[1][1] = { text: "", binding: { externalName: "Demo.RunA" } };
  cells[2][1] = { text: "", binding: { externalName: "Demo.RunA" } };
  await openProject(page, {
    name: "table-state-drafts.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${tableId}"]`).click();
  const form = page.locator('form[data-editor-form="object"]');
  const states = form.getByRole("region", { name: "セルの状態表示" });
  const picker = states.getByLabel("状態表示のセル", { exact: true });
  const mode = states.getByLabel("bool の表示を使う", { exact: true });
  const trueText = states.getByLabel("true の文字", { exact: true });
  const falseText = states.getByLabel("false の文字", { exact: true });
  const target = states.getByLabel("状態の色の使い先", { exact: true });
  // 実の欄は選んだセルの分だけ作る。
  await expect(trueText).toHaveCount(1);
  await mode.selectOption("enabled");
  await trueText.fill(OPEN);
  await picker.selectOption("2:1");
  await expect(
    states.locator("[data-table-cell-state-editor]"),
  ).toHaveAttribute("data-table-cell-state-editor", "2:1");
  await expect(mode).toHaveValue("disabled");
  await expect(trueText).not.toHaveValue(OPEN);
  await mode.selectOption("enabled");
  await falseText.fill(SHUT);
  await target.selectOption("fill");
  // 前のセルへ戻っても下書きが残る。
  await picker.selectOption("1:1");
  await expect(mode).toHaveValue("enabled");
  await expect(trueText).toHaveValue(OPEN);
  await expect(target).toHaveValue("text");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(page.locator(".error")).toHaveCount(0);

  const saved = (await save(page)).screens[0].objects.at(-1).shape.cells;
  expect(saved[1][1].boolDisplay.true.text).toBe(OPEN);
  expect(saved[1][1].stateTarget).toBeUndefined();
  expect(saved[2][1].boolDisplay.false.text).toBe(SHUT);
  expect(saved[2][1].stateTarget).toBe("fill");
  // 元に戻すと、見えている欄も保存前の値へ戻る。
  await page.keyboard.press("Control+z");
  await expect(mode).toHaveValue("disabled");
  await expect(trueText).not.toHaveValue(OPEN);
});

// #310 第2段: セルごとの点滅は hidden の JSON を経由するので、切替・適用・再読込で混ざらない。
test("the Inspector keeps each table cell's blink apart and clears one", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const project = tableProject();
  const cells = project.screens[0].objects.at(-1).shape.cells;
  cells[1][1] = { text: "", binding: { externalName: "Demo.RunA" } };
  cells[2][1] = { text: "", binding: { externalName: "Demo.RunA" } };
  await openProject(page, {
    name: "table-state-blinks.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${tableId}"]`).click();
  const form = page.locator('form[data-editor-form="object"]');
  const states = form.getByRole("region", { name: "セルの状態表示" });
  const picker = states.getByLabel("状態表示のセル", { exact: true });
  const mode = states.getByLabel("bool の表示を使う", { exact: true });
  const blink = states.getByLabel("true の点滅", { exact: true });
  const second = states.getByLabel("true の点滅の2つめの色", { exact: true });
  const apply = form.getByRole("button", { name: "変更を適用" });
  // セル A（2:2）は 2 色の点滅。2つめの色は 2 色を選んだときだけ出る。
  await mode.selectOption("enabled");
  await expect(second).toBeHidden();
  await blink.selectOption("color");
  await expect(second).toBeVisible();
  await expect(second).toHaveValue("#fde047");
  await second.fill("#ffffff");
  // セル B（3:2）は薄く点滅。2つめの色は出さない。
  await picker.selectOption("2:1");
  await expect(blink).toHaveValue("none");
  await expect(second).toBeHidden();
  await mode.selectOption("enabled");
  await blink.selectOption("fade");
  await expect(second).toBeHidden();
  // 切り替えても各セルの値が残る。
  await picker.selectOption("1:1");
  await expect(blink).toHaveValue("color");
  await expect(second).toBeVisible();
  await expect(second).toHaveValue("#ffffff");
  await picker.selectOption("2:1");
  await expect(blink).toHaveValue("fade");
  await expect(second).toBeHidden();
  await apply.click();
  await expect(page.locator(".error")).toHaveCount(0);
  const saved = await save(page);
  let shape = saved.screens[0].objects.at(-1).shape;
  expect(shape.cells[1][1].boolDisplay.true).toMatchObject({
    blink: true,
    blinkColor: "#ffffff",
  });
  expect(shape.cells[2][1].boolDisplay.true.blink).toBe(true);
  expect(shape.cells[2][1].boolDisplay.true.blinkColor).toBeUndefined();

  // 再読込しても各セルへ戻り、A だけ解除できる。
  await openProject(page, {
    name: "table-state-blinks-saved.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(saved)),
  });
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${tableId}"]`).click();
  await expect(picker).toHaveValue("1:1");
  await expect(blink).toHaveValue("color");
  await expect(second).toHaveValue("#ffffff");
  await picker.selectOption("2:1");
  await expect(blink).toHaveValue("fade");
  await expect(second).toBeHidden();
  await picker.selectOption("1:1");
  await blink.selectOption("none");
  await expect(second).toBeHidden();
  await apply.click();
  await expect(page.locator(".error")).toHaveCount(0);
  shape = (await save(page)).screens[0].objects.at(-1).shape;
  expect(shape.cells[1][1].boolDisplay.true.blink).toBeUndefined();
  expect(shape.cells[1][1].boolDisplay.true.blinkColor).toBeUndefined();
  expect(shape.cells[2][1].boolDisplay.true.blink).toBe(true);
  expect(shape.cells[2][1].boolDisplay.true.blinkColor).toBeUndefined();
});

test("the Inspector sets where a Symbol table cell's state color goes", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const project = tableProject();
  const cellId = "0199f6aa-0000-7000-8000-000000000902";
  project.symbols[0].objects.push({
    id: cellId,
    order: 900,
    x: 0,
    y: 0,
    width: 60,
    height: 20,
    rotation: 0,
    fill: "#e5e7eb",
    shape: {
      type: "table",
      columns: [1],
      rows: [1],
      cells: [
        [
          {
            text: "",
            slotBinding: { slotName: "running" },
            stateColors: { unknownColor: "#64748b" },
          },
        ],
      ],
      style: { fontSize: 12, fontWeight: "normal", align: "center" },
    },
  });
  await openProject(page, {
    name: "table-symbol-states.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await selectPanel(page, "プロジェクト");
  await page
    .getByRole("button", { name: "定義を編集", exact: true })
    .first()
    .click();
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${cellId}"]`).click();
  const form = page.locator('form[data-editor-form="object"]');
  const states = form.getByRole("region", { name: "セルの状態表示" });
  await expect(
    states.getByRole("option", { name: "1:1 · running", exact: true }),
  ).toHaveCount(1);
  // Symbol 定義の表は bool の表示を持たない（slot の状態の定義に従う）。
  await expect(states.getByLabel("bool の表示を使う")).toHaveCount(0);
  await states
    .getByLabel("状態の色の使い先", { exact: true })
    .selectOption("fill");
  await form.getByRole("button", { name: "変更を適用" }).click();
  await expect(page.locator(".error")).toHaveCount(0);
  const saved = await save(page);
  const table = saved.symbols[0].objects.find(
    (object: { id: string }) => object.id === cellId,
  );
  expect(table.shape.cells[0][0]).toEqual({
    text: "",
    slotBinding: { slotName: "running" },
    stateColors: { unknownColor: "#64748b" },
    stateTarget: "fill",
  });
});

// 2b: Symbol 定義の中の表のセルは slot に結合し、Text と同じ規則で状態の文字・色と
// 書式付きの数値を出す。取得不能の色はセル単位。
test("slot-bound table cells in a Symbol show the state text, colors and numbers", async ({
  page,
}) => {
  await page.goto("/");
  const cells = await page.evaluate(async (sample) => {
    const { mount, unmount, tick } =
      await import("/node_modules/.vite/deps/svelte.js");
    const { parseProject } = await import("/src/lib/project.ts");
    const { slotPresentation } = await import("/src/lib/slot-presentation.ts");
    const { default: ScreenPainting } =
      await import("/src/lib/ScreenPainting.svelte");
    const definition = (sample as any).symbols[0];
    const tableId = "0199f6aa-0000-7000-8000-000000000890";
    definition.objects.push({
      id: tableId,
      order: 900,
      x: 0,
      y: 0,
      width: 120,
      height: 40,
      rotation: 0,
      fill: "#111827",
      shape: {
        type: "table",
        columns: [1, 1, 1],
        rows: [1],
        cells: [
          [
            {
              text: "",
              slotBinding: { slotName: "running" },
              stateColors: { unknownColor: "#d97706" },
            },
            {
              text: "",
              slotBinding: { slotName: "current" },
              format: { decimals: 1, unit: "A" },
            },
            {
              text: "",
              fill: "#e2e8f0",
              slotBinding: { slotName: "running" },
              stateColors: { unknownColor: "#d97706" },
              stateTarget: "fill",
            },
          ],
        ],
        style: { fontSize: 10, fontWeight: "normal", align: "center" },
      },
    });
    (sample as any).equipmentTypes[0].slots = [
      {
        name: "running",
        type: "bool",
        direction: "read",
        boolDisplay: {
          true: { text: "運転", color: "#16a34a" },
          false: { text: "停止", color: "#64748b" },
        },
      },
      { name: "current", type: "number", direction: "read" },
    ];
    const [p101, p102] = (sample as any).equipment;
    for (const [equipment, tag] of [
      [p101, "P101"],
      [p102, "P102"],
    ])
      equipment.bindings = [
        { slotName: "running", externalName: `${tag}.Run` },
        { slotName: "current", externalName: `${tag}.Current` },
      ];
    const project = parseProject(JSON.stringify(sample));
    const good = (value: any) => ({
      state: "good",
      label: "Good",
      text: String(value.value),
      value,
      provenance: {
        valueSource: "real",
        collectionMode: "configured",
        catalogRevision: 1,
        runId: null,
        sourceTimestampMs: 0,
      },
    });
    const values: Record<string, any> = {
      "P101.Run": slotPresentation("bad"),
      "P101.Current": good({ type: "number", value: 12.345 }),
      "P102.Run": good({ type: "bool", value: true }),
      "P102.Current": slotPresentation("disconnected"),
    };
    const target = document.createElement("div");
    target.style.cssText =
      "position:fixed;left:0;top:0;width:960px;height:700px";
    document.body.append(target);
    const app = mount(ScreenPainting, {
      target,
      props: {
        screen: project.screens[0],
        screens: project.screens,
        symbols: project.symbols,
        equipmentContext: {
          equipmentTypes: project.equipmentTypes,
          equipment: project.equipment,
          readSlot: (_id: string, _slot: string, _type: string, name: string) =>
            values[name],
        },
      },
    });
    await tick();
    const read = (equipmentId: string, cell: string) =>
      [...target.querySelectorAll("[data-symbol-id]")]
        .filter((svg) =>
          project.screens[0].objects.some(
            (object: any) =>
              object.shape.equipmentId === equipmentId &&
              svg.closest(`[data-projected-object-id="${object.id}"]`),
          ),
        )
        .map((svg) => {
          const node = svg.querySelector(
            `[data-symbol-child-id="${tableId}"] [data-table-cell="${cell}"]`,
          );
          return {
            slot: node?.getAttribute("data-table-cell-slot"),
            state: node?.getAttribute("data-table-cell-state"),
            title: node?.querySelector("title")?.textContent,
            text: node?.querySelector("[data-table-text]")?.textContent,
            fill: node
              ?.querySelector("[data-table-text]")
              ?.getAttribute("fill"),
            rect: node?.querySelector("rect")?.getAttribute("fill"),
            stateFill: node?.hasAttribute("data-table-cell-state-fill"),
          };
        });
    const result = {
      p101Run: read(p101.id, "0:0"),
      p101Current: read(p101.id, "0:1"),
      p102Run: read(p102.id, "0:0"),
      p102Current: read(p102.id, "0:1"),
      p101Fill: read(p101.id, "0:2"),
      p102Fill: read(p102.id, "0:2"),
      bad: slotPresentation("bad"),
      disconnected: slotPresentation("disconnected"),
    };
    unmount(app);
    target.remove();
    return result;
  }, structuredClone(stateSample));
  for (const key of [
    "p101Run",
    "p101Current",
    "p102Run",
    "p102Current",
  ] as const)
    expect(cells[key].length).toBeGreaterThan(0);
  // Bad bool: 読取の文字と、セルの取得不能の色。
  for (const cell of cells.p101Run)
    expect(cell).toMatchObject({
      slot: "running",
      state: "bad",
      text: cells.bad.text,
      title: `running · ${cells.bad.label}`,
      fill: "#d97706",
    });
  // bool true: boolDisplay の文字と色。
  for (const cell of cells.p102Run)
    expect(cell).toMatchObject({
      slot: "running",
      state: "good",
      text: "運転",
      fill: "#16a34a",
    });
  // number: 書式付きの数値。状態の色に従わないセルは通常の色。
  for (const cell of cells.p101Current) {
    expect(cell).toMatchObject({
      slot: "current",
      state: "good",
      text: "12.3 A",
    });
    expect(cell.fill).not.toBe("#d97706");
  }
  for (const cell of cells.p102Current)
    expect(cell).toMatchObject({
      state: "disconnected",
      text: cells.disconnected.text,
    });
  // stateTarget fill: 機器ごとに状態の色で塗り、文字色は配置の色のまま。
  expect(cells.p101Fill.length).toBeGreaterThan(0);
  expect(cells.p102Fill.length).toBeGreaterThan(0);
  for (const cell of cells.p101Fill)
    expect(cell).toMatchObject({
      state: "bad",
      rect: "#d97706",
      stateFill: true,
    });
  for (const cell of cells.p102Fill)
    expect(cell).toMatchObject({
      state: "good",
      text: "運転",
      rect: "#16a34a",
      stateFill: true,
    });
  for (const cell of [...cells.p101Fill, ...cells.p102Fill])
    expect(["#d97706", "#16a34a"]).not.toContain(cell.fill);
});
