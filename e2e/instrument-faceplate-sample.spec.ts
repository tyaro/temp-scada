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
    ).toHaveText("72.4 ℃");
    // 盤面は模擬かどうかを出さない（Hub の責任、2026-12-05）。
    await expect(
      popup.getByRole("region", { name: "機器の盤面" }),
    ).not.toContainText("SIM");
    await expect(
      popup.locator('[data-faceplate-bar="pv"] [data-faceplate-marker="sv"]'),
    ).toHaveAttribute("data-marker-state", "good");
    await expect(popup.locator('[data-faceplate-hbar="mv"]')).toHaveCount(1);
    // 段 7: 今のモードの文字のボタン 1 つ（生の値は出さない）。Enter で
    // モードの選択が開き、今のモードへ移る。Esc で閉じてボタンへ戻る。
    const mode = popup.locator("[data-operation-slot='mode']");
    const chooser = mode.locator("[data-mode-chooser]");
    await expect(chooser).toContainText("AUTO");
    await expect(mode).not.toContainText("現在値");
    await expect(chooser).toHaveAttribute("aria-expanded", "false");
    await expect(mode.locator("[data-mode-choices]")).toHaveCount(0);
    await chooser.focus();
    await page.keyboard.press("Enter");
    await expect(chooser).toHaveAttribute("aria-expanded", "true");
    const choices = mode.locator("[data-mode-choices]");
    await expect(
      choices.getByRole("button", { name: "AUTO", exact: true }),
    ).toBeFocused();
    // 選択肢は幅の揃った縦の並び。
    const choiceBoxes = await Promise.all(
      (await choices.getByRole("button").all()).map(
        async (item) => (await item.boundingBox())!,
      ),
    );
    expect(choiceBoxes[1].y).toBeGreaterThan(choiceBoxes[0].y);
    expect(Math.abs(choiceBoxes[1].width - choiceBoxes[0].width)).toBeLessThan(
      1,
    );
    // 選択は今のモードのボタンの上に浮かぶ小窓で、盤面を押し下げない。
    const chooserBox = (await chooser.boundingBox())!;
    const choicesBox = (await choices.boundingBox())!;
    expect(choicesBox.y + choicesBox.height).toBeLessThanOrEqual(
      chooserBox.y + 1,
    );
    await popup.screenshot({
      path: test.info().outputPath(`faceplate-look-mode-open-${theme}.png`),
    });
    // 外を押すと閉じる。
    await popup.locator("[data-faceplate-code]").click();
    await expect(choices).toHaveCount(0);
    await chooser.click();
    await expect(choices).toHaveCount(1);
    await expect(
      (await chooser.boundingBox())!.y,
      "the chooser does not move when the choices open",
    ).toBeCloseTo(chooserBox.y, 0);
    await page.keyboard.press("Escape");
    await expect(chooser).toHaveAttribute("aria-expanded", "false");
    await expect(choices).toHaveCount(0);
    await expect(chooser).toBeFocused();
    await expect(popup).toBeVisible();
    // Space でも開く。選ぶと閉じて確認の小窓へ（取消なら書かない）。
    await page.keyboard.press(" ");
    await expect(chooser).toHaveAttribute("aria-expanded", "true");
    await choices.getByRole("button", { name: "CAS", exact: true }).click();
    const cancelDialog = page.getByRole("dialog", { name: "操作の確認" });
    await expect(cancelDialog).toBeVisible();
    await expect(choices).toHaveCount(0);
    await cancelDialog.getByRole("button", { name: "取消" }).click();
    await expect(cancelDialog).toHaveCount(0);
    await expect(chooser).toContainText("AUTO");
    // 選択肢は消えているので、焦点は今のモードのボタンへ戻る（Esc で閉じても同じ）。
    await expect(chooser).toBeFocused();
    await page.keyboard.press("Enter");
    await choices.getByRole("button", { name: "CAS", exact: true }).click();
    await expect(cancelDialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(cancelDialog).toHaveCount(0);
    await expect(chooser).toBeFocused();
    await chooser.click();
    await expect(
      mode.locator("[data-mode-choices]").getByRole("button"),
    ).toHaveText(["MAN", "AUTO", "CAS"]);
    const modeButton = (name: string) =>
      mode.getByRole("button", { name, exact: true });
    await expect(modeButton("AUTO")).toHaveAttribute("aria-pressed", "true");
    await expect(modeButton("MAN")).toHaveAttribute("aria-pressed", "false");
    await page.screenshot({
      path: test.info().outputPath(`instrument-pid-${theme}.png`),
    });
    await popup.screenshot({
      path: test.info().outputPath(`faceplate-look-pid-${theme}.png`),
    });
    // 選択の小窓は下の行に重なるので閉じてから行を押す。
    await page.keyboard.press("Escape");
    await expect(choices).toHaveCount(0);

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
      "モードがMANのときだけ書けます",
    );
    // 手動にすると（模擬の書込み）、MV も押せる。SV は手動でも書ける（先に SV を置いてからモードを変える使い方）。
    await chooser.click();
    await modeButton("MAN").click();
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(dialog).toHaveCount(0);
    // 実行で閉じても焦点は小窓の中に残る（送信中は操作の欄、body へ落とさない）。
    await expect
      .poll(() =>
        popup.evaluate((element) => element.contains(document.activeElement)),
      )
      .toBe(true);
    // 選ぶと選択は閉じ、ボタンの文字が今のモードになる。
    await expect(chooser).toContainText("MAN");
    await chooser.click();
    await expect(modeButton("MAN")).toHaveAttribute("aria-pressed", "true");
    await chooser.click();
    await expect(mvSet).toBeEnabled();
    await expect(mv.locator("[data-operation-condition]")).toHaveCount(0);
    await expect(svSet).toBeEnabled();
    await expect(sv.locator("[data-operation-condition]")).toHaveCount(0);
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
    // カスケードでは SV は演算が決めるので、SV も MV も押せず理由が出る。
    await chooser.click();
    await modeButton("CAS").click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(chooser).toContainText("CAS");
    await expect(svSet).toBeDisabled();
    await expect(sv.locator("[data-operation-condition]")).toHaveText(
      "モードがMAN・AUTOのときだけ書けます",
    );
    // MV の行は上で閉じたので開き直す。
    await popup
      .locator('[data-faceplate-number="mv"]')
      .getByRole("button", { expanded: false })
      .click();
    await expect(mvSet).toBeDisabled();
    await expect(mv.locator("[data-operation-condition]")).toHaveText(
      "モードがMANのときだけ書けます",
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
    await second.screenshot({
      path: test.info().outputPath(`faceplate-look-indicator-${theme}.png`),
    });
  });

test("the instrument sample's SIM values do not stay after another Project opens", async ({
  page,
}) => {
  await page.goto("/");
  await button(page, "編集").click();
  await fileCommand(page, "計器のサンプルを開く");
  const canvas = mainCanvas(page);
  await button(page, "表示プレビュー").click();
  await expect(canvas).toContainText("72.4");
  await button(page, "編集").click();
  await fileCommand(page, "インターロック図のサンプルを開く");
  await expect(canvas.locator("[data-object-id]")).not.toHaveCount(
    sample.screens[0].objects.length,
  );
  await button(page, "表示プレビュー").click();
  await expect(canvas).not.toContainText("72.4");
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
  // 実Hubの購読中は模擬を書けないのでモードのボタンは押せず、文字で今の値を出す。
  const chooser = popup
    .locator("[data-operation-slot='mode']")
    .locator("[data-mode-chooser]");
  await expect(chooser).toContainText("CAS");
  await expect(chooser).toBeDisabled();
});
