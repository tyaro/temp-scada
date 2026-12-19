import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/shape-label-flow.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, mainCanvas, selectPanel } from "./helpers/designer";
import {
  downloadBytes,
  downloadProject,
  openProject,
} from "./helpers/project-files";
import { fixtureEntry } from "./helpers/read-harness";

// 図形の中の文字の状態表示の Inspector（#598 S4）。仕様: docs/design/graphics/state-text.md
// フロー図のサンプルの工程の箱「バーナ 点火」（塗りは bit のタグ #343）の文字に、Inspector で
// 真偽・状態を設定し、適用・運転表示・Undo・保存・再読込を確かめる。

const FILL = "PLC01.Step.Ignition";
const STATUS = "PLC01.Step.IgnitionStatus";
const box = sample.screens[0].objects.find(
  (o) =>
    (o.shape as unknown as { binding?: { externalName: string } }).binding
      ?.externalName === FILL,
)!;
const others = sample.screens[0].objects
  .map(
    (o) =>
      (o.shape as unknown as { binding?: { externalName: string } }).binding
        ?.externalName,
  )
  .filter((name): name is string => !!name && name !== FILL);

type Reading =
  | { quality: "good"; boolValue: boolean }
  | { quality: "good"; numericValue: number }
  | { quality: "bad" };

async function send(
  page: Page,
  sequence: number,
  fill: Reading,
  status?: Reading,
  revision?: number,
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
  update.text.projectId = sample.manifest.projectId;
  update.slots.projectId = sample.manifest.projectId;
  if (revision !== undefined) {
    update.text.projectRevision = revision;
    update.slots.projectRevision = revision;
  }
  update.slots.slots = [];
  const provenance = update.text.provenance["Demo.Number"];
  update.text.readings = {};
  update.text.provenance = {};
  for (const [name, reading] of [
    ...others.map(
      (name) => [name, { quality: "good", boolValue: false }] as const,
    ),
    [FILL, fill],
    ...(status ? ([[STATUS, status]] as const) : []),
  ] as const) {
    update.text.readings[name] = {
      state: "resolved",
      numericValue: null,
      ...reading,
    };
    update.text.provenance[name] = provenance;
  }
  expect(
    await page.evaluate(
      (update) => (window as any).__readHarness.delivery.receive(update),
      update,
    ),
  ).toBe(true);
}

const labelOf = (root: Locator) =>
  root
    .locator(
      `[data-object-id="${box.id}"] [data-shape-label] [data-text-content]`,
    )
    .first();

/** 文字のタグを持たない工程の箱の Project（サンプルの文字の状態表示（#598 S5）を外す）。 */
const plain = () => {
  const value = structuredClone(sample) as any;
  const label = value.screens[0].objects.find((o: any) => o.id === box.id).shape
    .label;
  delete label.binding;
  delete label.stateDisplay;
  return value;
};

for (const theme of ["light", "dark"] as const)
  test(`the Inspector sets a state display on a process box's words, and it survives Undo, save and reload in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "shape-label-state-text-edit.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(plain())),
    });
    await selectPanel(page, "レイヤー");
    const layer = page.locator(`button[data-layer-id="${box.id}"]`);
    await layer.click();
    const form = page.getByRole("form", {
      name: "図形の文字の状態表示",
      exact: true,
    });
    const mode = form.getByLabel("文字の表示の種類", { exact: true });
    const tag = form.getByLabel("文字の状態表示のタグ（外部名）", {
      exact: true,
    });
    const rows = form.getByRole("group", {
      name: "文字の状態の欄",
      exact: true,
    });
    const bools = form.getByRole("group", {
      name: "文字の真偽の欄",
      exact: true,
    });
    await expect(mode).toHaveValue("none");
    await expect(rows).toBeHidden();
    await expect(bools).toBeHidden();

    // 状態: 別のタグ、例の表（停止・運転・故障、該当なし「不明」）。
    await mode.selectOption("state");
    await expect(rows).toBeVisible();
    await tag.fill(STATUS);
    await rows.getByRole("button", { name: "例を入れる", exact: true }).click();
    await rows.getByLabel("行3の文字", { exact: true }).fill("異常");
    // 塗りの上のコントラストの注記: 該当なしの色を塗り（淡い青）に近い色にすると出る。
    await rows.getByLabel("行2の色", { exact: true }).fill("#e0f2fe");
    await expect(form.locator("[data-contrast-note]")).toContainText("行2／偽");
    await expect(form.locator("[data-contrast-low]").first()).toBeVisible();
    await rows.getByLabel("行2の色", { exact: true }).fill("#14532d");
    await expect(form.locator("[data-contrast-note]")).not.toContainText(
      "行2／偽",
    );
    await page.screenshot({
      path: test
        .info()
        .outputPath(`shape-label-display-inspector-${theme}.png`),
    });
    await form
      .getByRole("button", { name: "文字の状態表示を適用", exact: true })
      .click();
    await expect(mode).toHaveValue("state");
    const translation = page.locator("textarea[name=translatedLabel]");
    await expect(translation).not.toBeEditable();
    await expect(translation).toHaveAccessibleDescription(/文字の状態表示/);

    // 表示プレビュー: 状態の行の文言と色。塗りは別の bit。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const label = labelOf(mainCanvas(page));
    await send(
      page,
      1,
      { quality: "good", boolValue: false },
      { quality: "good", numericValue: 1 },
      2,
    );
    await expect(label).toHaveText("運転");
    await expect(label).toHaveAttribute("fill", "#14532d");
    await send(
      page,
      2,
      { quality: "good", boolValue: false },
      { quality: "good", numericValue: 2 },
      2,
    );
    await expect(label).toHaveText("異常");
    await send(
      page,
      3,
      { quality: "good", boolValue: false },
      { quality: "bad" },
      2,
    );
    await expect(label).toHaveText("-- · 不良");

    // Undo 1 回で表示ごと外れ、やり直しで戻る。
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await layer.click();
    await page.keyboard.press("Control+z");
    await expect(mode).toHaveValue("none");
    await page.keyboard.press("Control+y");
    await expect(mode).toHaveValue("state");
    await expect(tag).toHaveValue(STATUS);

    // 保存して開き直しても残る。
    const bytes = await downloadBytes(await downloadProject(page));
    const saved = JSON.parse(bytes.toString("utf8"));
    const label0 = saved.screens[0].objects.find((o: any) => o.id === box.id)
      .shape.label;
    expect(label0.binding).toEqual({ externalName: STATUS });
    expect(label0.stateDisplay.rows[2]).toMatchObject({
      match: 2,
      text: "異常",
    });
    expect(label0.boolDisplay).toBeUndefined();
    await openProject(page, {
      name: "shape-label-state-text-edit.json",
      mimeType: "application/json",
      buffer: bytes,
    });
    await selectPanel(page, "レイヤー");
    await layer.click();
    await expect(mode).toHaveValue("state");
    await expect(tag).toHaveValue(STATUS);

    // タグを空にして適用すると、タグと表示が同じ履歴で外れる（文言は残る）。
    await tag.fill("");
    await form
      .getByRole("button", { name: "文字の状態表示を適用", exact: true })
      .click();
    await expect(mode).toHaveValue("none");
    await expect(tag).toHaveValue("");
    await page.keyboard.press("Control+z");
    await expect(mode).toHaveValue("state");
    await expect(tag).toHaveValue(STATUS);
  });

for (const theme of ["light", "dark"] as const)
  test(`the same-tag button and the same-color stop work for a boolean display in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "shape-label-bool-edit.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(plain())),
    });
    await selectPanel(page, "レイヤー");
    await page.locator(`button[data-layer-id="${box.id}"]`).click();
    const form = page.getByRole("form", {
      name: "図形の文字の状態表示",
      exact: true,
    });
    const mode = form.getByLabel("文字の表示の種類", { exact: true });
    const tag = form.getByLabel("文字の状態表示のタグ（外部名）", {
      exact: true,
    });
    const bools = form.getByRole("group", {
      name: "文字の真偽の欄",
      exact: true,
    });
    await mode.selectOption("bool");
    await expect(bools).toBeVisible();
    await form
      .getByRole("button", { name: "図形と同じタグ", exact: true })
      .click();
    await expect(tag).toHaveValue(FILL);

    // 取得不能の色が真の色と同じなら、適用を止める（エラー表示、Project は変わらない）。
    const unknown = bools.getByLabel("取得不能の色", { exact: true });
    await unknown.fill("#16a34a");
    await expect(form.locator("[data-label-display-error]")).toContainText(
      "取得不能の色は真・偽の色と別の色",
    );
    await form
      .getByRole("button", { name: "文字の状態表示を適用", exact: true })
      .click();
    await expect(
      page.getByRole("alert").filter({ hasText: "別の色" }).first(),
    ).toBeVisible();
    // 別の色にすると適用でき、図形のタグ（bit）で文字が替わる。
    await unknown.fill("#d97706");
    await expect(form.locator("[data-label-display-error]")).toHaveCount(0);
    await form
      .getByRole("button", { name: "文字の状態表示を適用", exact: true })
      .click();
    const saved = JSON.parse(
      (await downloadBytes(await downloadProject(page))).toString("utf8"),
    );
    const shape = saved.screens[0].objects.find(
      (o: any) => o.id === box.id,
    ).shape;
    expect(shape.label.binding).toEqual({ externalName: FILL });
    expect(shape.label.boolDisplay.true).toMatchObject({ text: "運転" });
    expect(shape.binding).toEqual({ externalName: FILL });
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const runtime = labelOf(mainCanvas(page));
    await send(page, 1, { quality: "good", boolValue: true }, undefined, 2);
    await expect(runtime).toHaveText("運転");
    await send(page, 2, { quality: "good", boolValue: false }, undefined, 2);
    await expect(runtime).toHaveText("停止");
  });

test("the same-tag button is disabled with a reason when the shape has no tag", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const value = plain();
  const shape = value.screens[0].objects.find(
    (o: any) => o.id === box.id,
  ).shape;
  delete shape.binding;
  delete shape.boolColor;
  await openProject(page, {
    name: "shape-label-no-tag.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(value)),
  });
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${box.id}"]`).click();
  const form = page.getByRole("form", {
    name: "図形の文字の状態表示",
    exact: true,
  });
  await expect(
    form.getByRole("button", { name: "図形と同じタグ", exact: true }),
  ).toBeDisabled();
  await expect(form.locator("[data-same-tag-reason]")).toBeVisible();
});

test("clearing the words and editing their display together is rejected before any history entry", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await openProject(page, {
    name: "shape-label-remove-with-display.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(plain())),
  });
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${box.id}"]`).click();
  const words = page.getByRole("form", { name: "図形の文字", exact: true });
  const form = page.getByRole("form", {
    name: "図形の文字の状態表示",
    exact: true,
  });
  const mode = form.getByLabel("文字の表示の種類", { exact: true });
  await mode.selectOption("bool");
  await form
    .getByRole("button", { name: "図形と同じタグ", exact: true })
    .click();
  await words.getByLabel("図形の文言", { exact: true }).fill("");
  // 離れたら確定: 文字を消すと状態表示のフォームが外れるので、両方を先に断る。
  await page
    .locator(
      `button[data-layer-id="${sample.screens[0].objects.find((o) => o.id !== box.id)!.id}"]`,
    )
    .click();
  await page
    .getByRole("dialog", { name: "未適用の入力があります" })
    .getByRole("button", { name: "適用して続行", exact: true })
    .click();
  await expect(
    page
      .getByRole("alert")
      .getByText("文字の削除と文字の状態表示の変更は同時に適用できません。", {
        exact: false,
      }),
  ).toBeVisible();
  await expect(form).toBeVisible();
  await expect(mode).toHaveValue("bool");
  await expect(
    page.getByRole("button", { name: "元に戻す", exact: true }),
  ).toBeDisabled();
});
