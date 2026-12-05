import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme } from "./helpers/designer";
import { openProject } from "./helpers/project-files";
import { fixtureEntry } from "./helpers/read-harness";

// #311 F1b-1: 機器の小窓の上段に、scale を持つ number slot の縦の棒を出す。
// 塗り・欠測・範囲外は液位（levelFromSlot）と同じ規則。
const [pump] = sample.equipment;
const tags = { pv: "Demo.PV", sv: "Demo.SV", mv: "Demo.MV" } as const;

/** The sample's motor type with PID-like pv・sv・mv slots bound on P-101. */
function pidProject() {
  const project = structuredClone(sample) as any;
  project.equipmentTypes[0].slots.push(
    {
      name: "pv",
      type: "number",
      direction: "read",
      scale: { min: 0, max: 200, unit: "℃", decimals: 1 },
    },
    {
      name: "sv",
      type: "number",
      direction: "read",
      scale: { min: 0, max: 200, unit: "℃", decimals: 1 },
      write: { label: "SV 設定", input: { min: 0, max: 200 } },
    },
    {
      name: "mv",
      type: "number",
      direction: "read",
      scale: { min: 0, max: 100, unit: "%" },
    },
  );
  project.equipment[0].bindings.push(
    ...Object.entries(tags).map(([slotName, externalName]) => ({
      slotName,
      externalName,
    })),
  );
  return project;
}

/** The Good fixture plus pv・sv・mv rows; `pvBad` turns pv Bad. */
async function send(
  page: Page,
  sequence: number,
  values: Record<keyof typeof tags, number>,
  pvBad = false,
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
  const [template] = update.slots.slots;
  for (const [slotName, externalName] of Object.entries(tags)) {
    const row = structuredClone(template);
    row.key = { equipmentId: pump.id, slotName };
    row.externalName = externalName;
    row.reading =
      pvBad && slotName === "pv"
        ? { state: "resolved", quality: "bad", value: null }
        : {
            state: "resolved",
            quality: "good",
            value: {
              type: "number",
              value: values[slotName as keyof typeof tags],
            },
          };
    update.slots.slots.push(row);
  }
  return page.evaluate(
    (update) => (window as any).__readHarness.delivery.receive(update),
    update,
  );
}

for (const theme of ["light", "dark"] as const)
  test(`the equipment faceplate draws scale bars like a level in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await openProject(page, {
      name: "pid.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(pidProject())),
    });
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await page
      .getByRole("button", { name: "機器の読取詳細", exact: true })
      .click();
    const picker = page.getByRole("dialog", {
      name: "機器の読取詳細を開く",
      exact: true,
    });
    await picker.locator(`input[value="${pump.id}"]`).check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    const popup = page.locator(
      `[data-preview-popup="${pump.id}"][data-popup-kind="equipment"]`,
    );
    const bars = popup.locator("[data-faceplate-bar]");
    await expect(bars).toHaveCount(3);
    // Before a reading arrives nothing is filled.
    await expect(popup.locator("[data-level-fill]")).toHaveCount(0);

    expect(await send(page, 1, { pv: 50.27, sv: 80, mv: 37.5 })).toBe(true);
    const bar = (name: string) =>
      popup.locator(`[data-faceplate-bar="${name}"]`);
    await expect(bar("pv")).toHaveAttribute("data-level-state", "good");
    await expect(bars.locator(".heading")).toHaveText(["pv", "SV 設定", "mv"]);
    await expect(bars.locator("[data-faceplate-value]")).toHaveText([
      "50.3 ℃",
      "80.0 ℃",
      "37.5 %",
    ]);
    await expect(bars.locator("[data-level-fill]")).toHaveCount(3);
    // pv 50.27 of 0〜200 fills a quarter of the 140px bar; its scale's ends
    // read at the bar's ends (max on top, min and the unit at the bottom).
    const fill = bar("pv").locator("[data-level-fill]");
    expect(Number(await fill.getAttribute("height"))).toBeCloseTo(
      140 * (50.27 / 200),
    );
    await expect(bar("pv").locator("[data-faceplate-scale-max]")).toHaveText(
      "200.0",
    );
    await expect(bar("pv").locator("[data-faceplate-scale-min]")).toHaveText(
      "0.0 ℃",
    );
    // The rows below stay, including the bar slots.
    await expect(popup.locator('[data-equipment-slot="pv"]')).toHaveCount(1);
    await page.screenshot({
      path: test.info().outputPath(`faceplate-bars-${theme}.png`),
    });

    // Bad: pv is not filled and carries the mark; mv above its range stops with a mark.
    expect(await send(page, 2, { pv: 0, sv: 80, mv: 120 }, true)).toBe(true);
    await expect(bar("pv")).toHaveAttribute("data-level-state", "unavailable");
    await expect(bar("pv").locator("[data-level-fill]")).toHaveCount(0);
    await expect(bar("pv").locator("[data-level-marker]")).toHaveCount(1);
    await expect(bar("pv").locator("[data-faceplate-value]")).toHaveText(
      "-- · 不良",
    );
    await expect(bar("mv")).toHaveAttribute("data-level-state", "high");
    await expect(bar("mv").locator("[data-level-fill]")).toHaveCount(0);
    await expect(bar("mv").locator("[data-level-marker]")).toHaveCount(1);
    await expect(bar("sv").locator("[data-level-fill]")).toHaveCount(1);
  });

// オーナーのレビュー（P3）: 狭い小窓で 4 本が横にはみ出さず、折り返して 4 本目まで見える。
test("four scale bars wrap inside a narrow faceplate", async ({ page }) => {
  await page.setViewportSize({ width: 300, height: 900 });
  await fixtureEntry(page);
  await page.goto("/");
  const project = pidProject();
  project.equipmentTypes[0].slots.push({
    name: "out",
    type: "number",
    direction: "read",
    scale: { min: 0, max: 100, unit: "%" },
  });
  project.equipment[0].bindings.push({
    slotName: "out",
    externalName: "Demo.OUT",
  });
  await openProject(page, {
    name: "pid4.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page
    .getByRole("button", { name: "機器の読取詳細", exact: true })
    .click();
  const picker = page.getByRole("dialog", {
    name: "機器の読取詳細を開く",
    exact: true,
  });
  await picker.locator(`input[value="${pump.id}"]`).check();
  await picker.getByRole("button", { name: "小窓を表示", exact: true }).click();
  const popup = page.locator(
    `[data-preview-popup="${pump.id}"][data-popup-kind="equipment"]`,
  );
  const bars = popup.locator("[data-faceplate-bar]");
  await expect(bars).toHaveCount(4);
  const box = (await popup.boundingBox())!;
  const group = popup.locator('[role="group"][aria-label="機器の計器の棒"]');
  const scroll = await group.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(scroll).toBeLessThanOrEqual(0);
  const last = (await bars.nth(3).boundingBox())!;
  expect(last.x + last.width).toBeLessThanOrEqual(box.x + box.width);
  await expect(bars.nth(3).locator(".heading")).toBeInViewport();
});
