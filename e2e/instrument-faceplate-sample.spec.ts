import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, fileCommand, mainCanvas } from "./helpers/designer";
import { fixtureEntry } from "./helpers/read-harness";

// #311 F2a: 計器のサンプル。画面の「計器の値」（Symbol）を表示プレビューで押すと、
// その計器の小窓が開き、scale の棒と（PID なら）モードのボタンが出る。
const placements = sample.screens[0].objects.filter(
  (o) => o.shape.type === "symbol",
) as any[];
const equipmentByCode = (code: string) =>
  sample.equipment.find((e) => e.code === code)!;
const placementOf = (code: string) =>
  placements.find((o) => o.shape.equipmentId === equipmentByCode(code).id)!;
const button = (p: Page, name: string) =>
  p.getByRole("button", { name, exact: true });

/** Delivers Good numbers for every bound slot; `values` is keyed by tag. */
async function send(page: Page, values: Record<string, number>) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  const { projectId, projectRevision } = sample.manifest;
  Object.assign(update.text, {
    projectId,
    projectRevision,
    readings: {},
    provenance: {},
  });
  const [template] = update.slots.slots;
  Object.assign(update.slots, { projectId, projectRevision });
  update.slots.slots = sample.equipment.flatMap((item) =>
    item.bindings.map((binding) => ({
      ...structuredClone(template),
      key: { equipmentId: item.id, slotName: binding.slotName },
      expectedType: "number",
      externalName: binding.externalName,
      reading: {
        state: "resolved",
        quality: "good",
        value: { type: "number", value: values[binding.externalName!] ?? 0 },
      },
    })),
  );
  return page.evaluate(
    (update) => (window as any).__readHarness.delivery.receive(update),
    update,
  );
}

for (const theme of ["light", "dark"] as const)
  test(`the instrument sample opens each instrument's faceplate from its value in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await button(page, "編集").click();
    await fileCommand(page, "計器のサンプルを開く");
    const canvas = mainCanvas(page);
    await expect(canvas.locator("[data-object-id]")).toHaveCount(
      sample.screens[0].objects.length,
    );
    await button(page, "表示プレビュー").click();

    expect(
      await send(page, {
        "Sample.Loop1.PV": 123.45,
        "Sample.Loop1.SV": 120,
        "Sample.Loop1.MV": 40,
        "Sample.Loop1.MODE": 2,
        "Sample.Ind1.PV": 62.5,
      }),
    ).toBe(true);
    // 計器の値は機器番号と pv の数値を出す。
    const tic = canvas.locator(
      `g[data-object-id="${placementOf("TIC-01").id}"]`,
    );
    await expect(tic).toContainText("TIC-01");
    await expect(tic).toContainText("123.5");
    await expect(
      canvas.locator(`g[data-object-id="${placementOf("LI-01").id}"]`),
    ).toContainText("62.5");
    await page.screenshot({
      path: test.info().outputPath(`instrument-sample-${theme}.png`),
    });

    // PID: 押すとその計器の小窓。棒は pv・sv・mv の 3 本、モードは「自動」が選択中。
    const pid = equipmentByCode("TIC-01");
    await tic.click();
    const popup = page.locator(
      `[data-preview-popup="${pid.id}"][data-popup-kind="equipment"]`,
    );
    await expect(popup).toBeVisible();
    await expect(popup).toContainText(`${pid.code} · ${pid.name}`);
    await expect(popup.locator("[data-faceplate-bar]")).toHaveCount(3);
    await expect(
      popup.locator('[data-faceplate-bar="pv"] [data-faceplate-value]'),
    ).toHaveText("123.5 ℃");
    const mode = popup.locator("[data-operation-slot='mode']");
    await expect(mode.getByRole("button")).toHaveText([
      "手動",
      "自動",
      "カスケード",
    ]);
    const modeButton = (name: string) =>
      mode.getByRole("button", { name, exact: true });
    await expect(modeButton("自動")).toHaveAttribute("aria-pressed", "true");
    await expect(modeButton("手動")).toHaveAttribute("aria-pressed", "false");
    await page.screenshot({
      path: test.info().outputPath(`instrument-pid-${theme}.png`),
    });
    await popup.locator("[data-popup-move]").press("Escape");
    await expect(popup).toHaveCount(0);

    // 入力指示: 棒は 1 本で、操作の行は無い。
    const indicator = equipmentByCode("LI-01");
    await canvas
      .locator(`g[data-object-id="${placementOf("LI-01").id}"]`)
      .click();
    const second = page.locator(
      `[data-preview-popup="${indicator.id}"][data-popup-kind="equipment"]`,
    );
    await expect(second).toBeVisible();
    await expect(second.locator("[data-faceplate-bar]")).toHaveCount(1);
    await expect(second.locator("[data-operation-slot]")).toHaveCount(0);
  });
