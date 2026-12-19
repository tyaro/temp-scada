import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import {
  openProject,
  downloadBytes,
  downloadProject,
} from "./helpers/project-files";
import { mainCanvas, selectPanel } from "./helpers/designer";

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

/** The tag is a bit: the Text reads it as bool; a number slot on it is a type mismatch. */
async function sendBit(
  page: Page,
  sequence: number,
  reading:
    | { quality: "good"; boolValue: boolean }
    | { quality: "stale" | "bad" }
    | { quality: "good"; numericValue: number },
  revision = 2,
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
  // One applied edit raised the Project revision from 1 to 2.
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
  return page.evaluate(
    (update) => (window as any).__readHarness.delivery.receive(update),
    update,
  );
}

const bound = sample.screens[0].objects[6];

test("the Inspector sets a bool display and the Text follows the bit tag", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await fixtureEntry(page);
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "bool-display.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  await selectPanel(page, "レイヤー");
  const form = page.getByRole("form", { name: "値の表示", exact: true });
  const fields = form.getByRole("group", { name: "真偽の欄", exact: true });
  // A static Text has no tag to read.
  await page
    .locator(`button[data-layer-id="${sample.screens[0].objects[1].id}"]`)
    .click();
  await expect(form).toHaveCount(0);

  await page.locator(`button[data-layer-id="${bound.id}"]`).click();
  await form.getByLabel("表示の種類", { exact: true }).selectOption("bool");
  await fields.getByLabel("true の文字", { exact: true }).fill("運転");
  await fields.getByLabel("true の文字の訳（en）").fill("Running");
  await fields.getByLabel("false の文字の訳（en）").fill("Stopped");
  await fields.getByLabel("true の色", { exact: true }).fill("#16a34a");
  await fields.getByLabel("false の文字", { exact: true }).fill("停止");
  await fields.getByLabel("false の色", { exact: true }).fill("#64748b");
  await fields.getByLabel("取得不能の色", { exact: true }).fill("#d97706");
  await form.getByRole("button", { name: "表示を適用", exact: true }).click();
  // The numeric format fields are hidden while the Text shows a bool.
  await expect(form.getByLabel("小数桁", { exact: true })).toBeHidden();

  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const text = mainCanvas(page)
    .locator(`[data-object-id="${bound.id}"] [data-text-content]`)
    .first();
  expect(await sendBit(page, 1, { quality: "good", boolValue: true })).toBe(
    true,
  );
  await expect(text).toHaveText("運転");
  await expect(text).toHaveAttribute("fill", "#16a34a");
  expect(await sendBit(page, 2, { quality: "good", boolValue: false })).toBe(
    true,
  );
  await expect(text).toHaveText("停止");
  await expect(text).toHaveAttribute("fill", "#64748b");
  // Anything but a Good bool shows the reason in the unknown color.
  expect(await sendBit(page, 3, { quality: "stale" })).toBe(true);
  await expect(text).toHaveText("-- · 更新停止");
  await expect(text).toHaveAttribute("fill", "#d97706");
  expect(await sendBit(page, 4, { quality: "good", boolValue: true })).toBe(
    true,
  );
  await expect(text).toHaveAttribute("fill", "#16a34a");
  expect(await sendBit(page, 5, { quality: "good", numericValue: 3 })).toBe(
    true,
  );
  await expect(text).toHaveText("-- · 型不一致");
  await expect(text).toHaveAttribute("fill", "#d97706");

  // Undo removes the whole display in one step.
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.locator(`button[data-layer-id="${bound.id}"]`).click();
  await expect(form.getByLabel("表示の種類", { exact: true })).toHaveValue(
    "bool",
  );
  await page.keyboard.press("Control+z");
  await expect(form.getByLabel("表示の種類", { exact: true })).toHaveValue(
    "format",
  );
  await page.keyboard.press("Control+y");
  await expect(fields.getByLabel("true の文字の訳（en）")).toHaveValue(
    "Running",
  );
  const bytes = await downloadBytes(await downloadProject(page));
  const saved = JSON.parse(bytes.toString("utf8"));
  await openProject(page, {
    name: "bool-translated.json",
    mimeType: "application/json",
    buffer: bytes,
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  const shown = page
    .getByRole("region", { name: "Operator view" })
    .locator(`[data-object-id="${bound.id}"] [data-text-content]`)
    .first();
  for (const [sequence, value, word, color] of [
    [1, true, "Running", "#16a34a"],
    [2, false, "Stopped", "#64748b"],
  ] as const) {
    expect(
      await sendBit(
        page,
        sequence,
        { quality: "good", boolValue: value },
        saved.manifest.projectRevision,
      ),
    ).toBe(true);
    await expect(shown).toHaveText(word);
    await expect(shown).toHaveAttribute("fill", color);
  }
  await page
    .getByRole("combobox", { name: "Display language" })
    .selectOption("ja");
  await expect(
    page
      .getByRole("region", { name: "運転表示" })
      .locator(`[data-object-id="${bound.id}"] [data-text-content]`)
      .first(),
  ).toHaveText("停止");
});

test("choosing the bool display replaces a numeric format in one step", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const project = structuredClone(sample) as any;
  project.screens[0].objects[6].shape.format = { decimals: 1 };
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "bool-display-format.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await selectPanel(page, "レイヤー");
  await page.locator(`button[data-layer-id="${bound.id}"]`).click();
  const form = page.getByRole("form", { name: "値の表示", exact: true });
  const mode = form.getByLabel("表示の種類", { exact: true });
  await expect(mode).toHaveValue("format");
  await expect(form.getByLabel("小数桁", { exact: true })).toHaveValue("1");
  await mode.selectOption("bool");
  await expect(form.getByLabel("小数桁", { exact: true })).toBeHidden();
  await form.getByRole("button", { name: "表示を適用", exact: true }).click();
  await expect(mode).toHaveValue("bool");
  // One Undo brings the format back.
  await page.keyboard.press("Control+z");
  await expect(mode).toHaveValue("format");
  await expect(form.getByLabel("小数桁", { exact: true })).toHaveValue("1");
});
