import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, mainCanvas, selectPanel } from "./helpers/designer";
import {
  downloadBytes,
  downloadProject,
  openProject,
} from "./helpers/project-files";

// 画面直下の Text の状態の表（#598 S1）。仕様: docs/design/graphics/state-text.md
// 描画は設定を含む Project の JSON を開いて確かめ、Inspector（S2）は最後の試験で確かめる。

/** Same test-only read source as state-blink.spec.ts. */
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

/** The tag is a state word. Without an applied edit the Project revision stays 1. */
async function send(
  page: Page,
  sequence: number,
  reading:
    | { quality: "good"; numericValue: number }
    | { quality: "good"; boolValue: boolean }
    | { quality: "bad" },
  revision = 1,
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
  update.text.projectRevision = revision;
  update.slots.projectRevision = revision;
  update.text.readings["Demo.Number"] = {
    state: "resolved",
    numericValue: null,
    ...reading,
  };
  for (const row of update.slots.slots)
    if (row.externalName === "Demo.Number") {
      if ("numericValue" in reading)
        row.reading.value = { type: "number", value: reading.numericValue };
      else {
        row.reading = { state: "invalid", reason: "typeMismatch" };
        row.provenance = null;
      }
    }
  expect(
    await page.evaluate(
      (update) => (window as any).__readHarness.delivery.receive(update),
      update,
    ),
  ).toBe(true);
}

const source = sample.screens[0].objects[6];
const UNKNOWN = "#d97706";
/** 編集画面に出る Text 自身の文言（枠に収まる長さ）。 */
const OWN = "ポンプ1";

function project() {
  const value = structuredClone(sample) as any;
  value.screens[0].objects[6].shape.text = OWN;
  value.screens[0].objects[6].shape.stateDisplay = {
    source: "value",
    rows: [
      { match: 0, text: "停止", color: "#64748b" },
      { match: 1, text: "運転中", color: "#16a34a" },
      {
        match: 2,
        text: "異常",
        color: "#dc2626",
        blink: true,
        blinkColor: "#fde047",
      },
    ],
    otherwise: { text: "不明", color: "#9333ea" },
    unknownColor: UNKNOWN,
  };
  return value;
}

const textOf = (root: Locator) =>
  root.locator(`[data-object-id="${source.id}"] [data-text-content]`).first();

async function expectShown(
  text: Locator,
  words: string,
  fill: string,
  blink = false,
) {
  await expect(text).toHaveText(words);
  await expect(text).toHaveAttribute("fill", fill);
  if (blink) await expect(text).toHaveAttribute("data-state-blink", "fill");
  else await expect(text).not.toHaveAttribute("data-state-blink", /.*/);
}

for (const theme of ["light", "dark"] as const) {
  test(`a screen Text shows its state rows in the preview and the runtime, and its own words while editing in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "state-text.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project())),
    });
    await send(page, 1, { quality: "good", numericValue: 1 });

    // 編集画面（本体・ミニマップ）は読取の値でなく元の文言を取得不能の色で出す（D3 の C）。
    const canvas = mainCanvas(page);
    await expectShown(textOf(canvas), OWN, UNKNOWN);
    await expectShown(textOf(page.locator(".minimap")), OWN, UNKNOWN);

    // 表示プレビューは状態の行の文言と色。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const text = textOf(canvas);
    await expectShown(text, "運転中", "#16a34a");
    await send(page, 2, { quality: "good", numericValue: 0 });
    await expectShown(text, "停止", "#64748b");
    await send(page, 3, { quality: "good", numericValue: 2 });
    await expectShown(text, "異常", "#dc2626", true);
    await page.screenshot({
      path: test.info().outputPath(`state-text-preview-${theme}.png`),
    });
    await send(page, 4, { quality: "good", numericValue: 9 });
    await expectShown(text, "不明", "#9333ea");
    // 取得不能は理由の文字と取得不能の色で、点滅しない。
    await send(page, 5, { quality: "bad" });
    await expectShown(text, "-- · 不良", UNKNOWN);
    // 整数でない値・bool は型不一致。
    await send(page, 6, { quality: "good", numericValue: 1.5 });
    await expectShown(text, "-- · 型不一致", UNKNOWN);
    await send(page, 7, { quality: "good", boolValue: true });
    await expectShown(text, "-- · 型不一致", UNKNOWN);
    await send(page, 8, { quality: "good", numericValue: 2 });
    await expectShown(text, "異常", "#dc2626", true);

    // 運転表示も同じ見え方。
    await page.getByRole("button", { name: "運転表示", exact: true }).click();
    const runtime = textOf(page.getByRole("region", { name: "運転表示" }));
    await expectShown(runtime, "異常", "#dc2626", true);
    await send(page, 9, { quality: "good", numericValue: 1 });
    await expectShown(runtime, "運転中", "#16a34a");
    await page.screenshot({
      path: test.info().outputPath(`state-text-runtime-${theme}.png`),
    });
  });
}

for (const theme of ["light", "dark"] as const) {
  test(`the Inspector sets state rows on a screen Text, and they survive Undo, save and reload in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    const plain = structuredClone(sample) as any;
    plain.screens[0].objects[6].shape.text = OWN;
    await openProject(page, {
      name: "state-text-edit.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(plain)),
    });
    await selectPanel(page, "レイヤー");
    const layer = page.locator(`button[data-layer-id="${source.id}"]`);
    await layer.click();
    const form = page.getByRole("form", { name: "値の表示", exact: true });
    const mode = form.getByLabel("表示の種類", { exact: true });
    const rows = form.getByRole("group", { name: "状態の欄", exact: true });
    await expect(mode).toHaveValue("format");
    await expect(rows).toBeHidden();
    await mode.selectOption("state");
    await expect(rows).toBeVisible();
    await expect(form.getByLabel("小数桁", { exact: true })).toBeHidden();

    // 例（停止・運転・故障、該当なし「不明」）から始め、行を足して直す。
    await rows.getByRole("button", { name: "例を入れる", exact: true }).click();
    await expect(rows.getByLabel("行3の文字", { exact: true })).toHaveValue(
      "故障",
    );
    await rows.getByLabel("行3の文字", { exact: true }).fill("異常");
    await rows
      .getByLabel("行1の文字の訳（en）", { exact: true })
      .fill("Stopped");
    await rows
      .getByLabel("該当なしの文字の訳（en）", { exact: true })
      .fill("Other");
    await rows.getByLabel("行3の点滅", { exact: true }).selectOption("fade");
    await rows
      .getByRole("button", { name: "状態の行を追加", exact: true })
      .click();
    const added = rows.getByLabel("行4の値", { exact: true });
    await expect(added).toHaveValue("3");
    await rows.getByLabel("行4の文字", { exact: true }).fill("保守");
    await rows.getByLabel("行4の色", { exact: true }).fill("#2563eb");
    // 行の問題は行の横に出る。
    await added.fill("1");
    await expect(rows.getByRole("alert")).toContainText(
      "同じ値の行が上にあります",
    );
    await added.fill("3");
    await expect(rows.getByRole("alert")).toHaveCount(0);
    // 並べ替え: 保守を 1 つ上へ（行3）、もう一度下へ戻す。
    await rows.getByRole("button", { name: "行4を上へ", exact: true }).click();
    await expect(rows.getByLabel("行3の文字", { exact: true })).toHaveValue(
      "保守",
    );
    await rows.getByRole("button", { name: "行3を下へ", exact: true }).click();
    await expect(rows.getByLabel("行4の文字", { exact: true })).toHaveValue(
      "保守",
    );
    // 取得不能の色が行の色と同じなら適用しない。
    const unknown = rows.getByLabel("取得不能の色", { exact: true });
    await unknown.fill("#16a34a");
    await expect(rows.getByRole("alert")).toContainText(
      "取得不能の色は状態の行・該当なしの色と別の色",
    );
    await unknown.fill("#d97706");
    await page.screenshot({
      path: test.info().outputPath(`state-text-inspector-${theme}.png`),
    });
    await form.getByRole("button", { name: "表示を適用", exact: true }).click();
    await expect(mode).toHaveValue("state");

    // 表示プレビューで行の文言と色に替わる（適用 1 回で Project の版は 2）。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const text = textOf(mainCanvas(page));
    await send(page, 1, { quality: "good", numericValue: 1 }, 2);
    await expectShown(text, "運転", "#16a34a");
    await send(page, 2, { quality: "good", numericValue: 3 }, 2);
    await expectShown(text, "保守", "#2563eb");
    await send(page, 3, { quality: "good", numericValue: 2 }, 2);
    await expectShown(text, "異常", "#dc2626", true);
    await send(page, 4, { quality: "good", numericValue: 9 }, 2);
    await expectShown(text, "不明", "#f59e0b");

    // Undo 1 回で表示ごと外れ、やり直しで戻る。
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await layer.click();
    await page.keyboard.press("Control+z");
    await expect(mode).toHaveValue("format");
    await expect(rows).toBeHidden();
    await page.keyboard.press("Control+y");
    await expect(mode).toHaveValue("state");
    await expect(rows.getByLabel("行4の文字", { exact: true })).toHaveValue(
      "保守",
    );

    // 保存して開き直しても残る。
    const bytes = await downloadBytes(await downloadProject(page));
    const saved = JSON.parse(bytes.toString("utf8"));
    expect(saved.screens[0].objects[6].shape.stateDisplay).toEqual({
      source: "value",
      rows: [
        {
          match: 0,
          text: "停止",
          textTranslations: { en: "Stopped" },
          color: "#64748b",
        },
        { match: 1, text: "運転", color: "#16a34a" },
        { match: 2, text: "異常", color: "#dc2626", blink: true },
        { match: 3, text: "保守", color: "#2563eb" },
      ],
      otherwise: {
        text: "不明",
        textTranslations: { en: "Other" },
        color: "#f59e0b",
      },
      unknownColor: "#d97706",
    });
    await openProject(page, {
      name: "state-text-edit.json",
      mimeType: "application/json",
      buffer: bytes,
    });
    await selectPanel(page, "レイヤー");
    await layer.click();
    await expect(mode).toHaveValue("state");

    // 未適用の行の入力は、別の配置へ移ると確定する（離れたら確定）。
    await rows.getByLabel("行1の文字", { exact: true }).fill("休止");
    await page
      .locator(`button[data-layer-id="${sample.screens[0].objects[1].id}"]`)
      .click();
    await layer.click();
    await expect(rows.getByLabel("行1の文字", { exact: true })).toHaveValue(
      "休止",
    );
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    // 保存した版から、離れて確定した 1 回の適用で 1 つ上がる。
    await send(
      page,
      5,
      { quality: "good", numericValue: 0 },
      saved.manifest.projectRevision + 1,
    );
    await expectShown(text, "休止", "#64748b");
    await page.getByRole("button", { name: "運転表示", exact: true }).click();
    await page.getByLabel("表示言語", { exact: true }).selectOption("en");
    const runtime = textOf(page.getByRole("region", { name: "Operator view" }));
    await expectShown(runtime, "Stopped", "#64748b");
    await send(
      page,
      6,
      { quality: "good", numericValue: 9 },
      saved.manifest.projectRevision + 1,
    );
    await expectShown(runtime, "Other", "#f59e0b");
    await send(
      page,
      7,
      { quality: "good", numericValue: 3 },
      saved.manifest.projectRevision + 1,
    );
    await expectShown(runtime, "保守", "#2563eb");
  });
}
