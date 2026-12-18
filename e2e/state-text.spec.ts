import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 画面直下の Text の状態の表（#598 S1）。仕様: docs/design/graphics/state-text.md
// Inspector はまだ無い（S2）ので、設定を含む Project の JSON を開いて確かめる。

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

/** The tag is a state word; no edit is applied, so the Project revision stays 1. */
async function send(
  page: Page,
  sequence: number,
  reading:
    | { quality: "good"; numericValue: number }
    | { quality: "good"; boolValue: boolean }
    | { quality: "bad" },
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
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
