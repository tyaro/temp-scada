import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/instrument-faceplate.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, fileCommand, mainCanvas } from "./helpers/designer";
import { fixtureEntry } from "./helpers/read-harness";

// #311 F2a: 計器のサンプル。画面の「計器の値」（Symbol）を表示プレビューで押すと、
// その計器の小窓が開き、scale の棒と（PID なら）モードのボタンが出る。Hub に
// 未接続の Editor では、開いたときの模擬の初期値（SIM）で最初から確かめられる。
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
  test(`the instrument sample shows its SIM values from the menu alone in ${theme}`, async ({
    page,
  }) => {
    // テスト用の注入なし: 利用者がメニューから開く経路と同じ。Hub に未接続の
    // Editor は、サンプルを開いたときだけ模擬の初期値（SIM）を表示に重ねる。
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await button(page, "編集").click();
    await fileCommand(page, "計器のサンプルを開く");
    const canvas = mainCanvas(page);
    await expect(canvas.locator("[data-object-id]")).toHaveCount(
      sample.screens[0].objects.length,
    );
    await button(page, "表示プレビュー").click();

    // 計器の値は機器番号と pv の模擬値を出す。
    const tic = canvas.locator(
      `g[data-object-id="${placementOf("TIC-01").id}"]`,
    );
    await expect(tic).toContainText("TIC-01");
    await expect(tic).toContainText("72.4");
    await expect(
      canvas.locator(`g[data-object-id="${placementOf("LI-01").id}"]`),
    ).toContainText("63.8");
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
    // 盤面（#311 F4b）: pv の縦の棒に sv の印、mv は横の棒。
    await expect(popup.locator("[data-faceplate-bar]")).toHaveCount(1);
    await expect(
      popup.locator('[data-faceplate-bar="pv"] [data-faceplate-value]'),
    ).toHaveText("SIM · 72.4 ℃");
    await expect(
      popup.locator('[data-faceplate-bar="pv"] [data-faceplate-marker="sv"]'),
    ).toHaveAttribute("data-marker-state", "good");
    await expect(popup.locator('[data-faceplate-hbar="mv"]')).toHaveCount(1);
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

    // #311 F4a: 書ける条件。自動の TIC-01 は SV を書け、MV は押せず理由が出る。
    // SV・MV の入力と ▲▼ は数値の行を押すと開く。
    for (const name of ["sv", "mv"])
      await popup
        .locator(`[data-faceplate-number="${name}"]`)
        .getByRole("button", { expanded: false })
        .click();
    const sv = popup.locator("[data-operation-slot='sv']");
    const mv = popup.locator("[data-operation-slot='mv']");
    const svSet = sv.getByRole("button", { name: "設定", exact: true });
    const mvSet = mv.getByRole("button", { name: "設定", exact: true });
    await expect(svSet).toBeEnabled();
    await expect(sv.locator("[data-operation-condition]")).toHaveCount(0);
    await expect(mvSet).toBeDisabled();
    await expect(mv.getByRole("textbox")).toBeDisabled();
    await expect(mv.getByRole("button", { name: "MVを増やす" })).toBeDisabled();
    await expect(mv.locator("[data-operation-condition]")).toHaveText(
      "モードが手動のときだけ書けます",
    );
    // 手動にすると（模擬の書込み）、MV が押せ SV が押せなくなる。
    await modeButton("手動").click();
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(modeButton("手動")).toHaveAttribute("aria-pressed", "true");
    await expect(mvSet).toBeEnabled();
    await expect(mv.locator("[data-operation-condition]")).toHaveCount(0);
    await expect(svSet).toBeDisabled();
    await expect(sv.locator("[data-operation-condition]")).toHaveText(
      "モードが自動・カスケードのときだけ書けます",
    );
    await mv.getByRole("textbox").fill("40");
    await mvSet.click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(mv.locator("[data-operation-result]")).toContainText(
      "書込みました",
    );
    // 行を閉じても、結果（送信中・応答を失った注意も同じ欄）は行の下に残る。
    const mvToggle = popup
      .locator('[data-faceplate-number="mv"]')
      .getByRole("button", { expanded: true });
    await mvToggle.click();
    await expect(mv.getByRole("textbox")).toHaveCount(0);
    await expect(mv.locator("[data-operation-result]")).toContainText(
      "書込みました",
    );
    await page.screenshot({
      path: test.info().outputPath(`instrument-pid-when-${theme}.png`),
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

test("the instrument sample's SIM values do not stay after another Project opens", async ({
  page,
}) => {
  await page.goto("/");
  await button(page, "編集").click();
  await fileCommand(page, "計器のサンプルを開く");
  const canvas = mainCanvas(page);
  await button(page, "表示プレビュー").click();
  await expect(canvas).toContainText("SIM");
  await button(page, "編集").click();
  await fileCommand(page, "インターロック図のサンプルを開く");
  await expect(canvas.locator("[data-object-id]")).not.toHaveCount(
    sample.screens[0].objects.length,
  );
  await button(page, "表示プレビュー").click();
  await expect(canvas).not.toContainText("SIM");
  // 同じサンプルを開き直すと、模擬値は初期値から始まる。
  await button(page, "編集").click();
  await fileCommand(page, "計器のサンプルを開く");
  await button(page, "表示プレビュー").click();
  await expect(
    canvas.locator(`g[data-object-id="${placementOf("TIC-01").id}"]`),
  ).toContainText("72.4");
});

test("the instrument sample's SIM values are not laid over a Hub read", async ({
  page,
}) => {
  // Hub の読取があるときは模擬の初期値を重ねず、届いた値を出す。
  await page.setViewportSize({ width: 1920, height: 1080 });
  await fixtureEntry(page);
  await page.goto("/");
  await button(page, "編集").click();
  await fileCommand(page, "計器のサンプルを開く");
  const canvas = mainCanvas(page);
  await button(page, "表示プレビュー").click();
  const tic = canvas.locator(`g[data-object-id="${placementOf("TIC-01").id}"]`);
  await expect(tic).toContainText("TIC-01");
  expect(
    await send(page, {
      "Sample.Loop1.PV": 123.45,
      "Sample.Loop1.SV": 120,
      "Sample.Loop1.MV": 40,
      "Sample.Loop1.MODE": 3,
    }),
  ).toBe(true);
  await expect(tic).toContainText("123.5");
  await expect(canvas).not.toContainText("SIM");
  await tic.click();
  const popup = page.locator(
    `[data-preview-popup="${equipmentByCode("TIC-01").id}"][data-popup-kind="equipment"]`,
  );
  await expect(
    popup
      .locator("[data-operation-slot='mode']")
      .getByRole("button", { name: "カスケード", exact: true }),
  ).toHaveAttribute("aria-pressed", "true");
});
