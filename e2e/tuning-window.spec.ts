import { readFile } from "node:fs/promises";
import { test, expect, type Locator, type Page } from "@playwright/test";
import instrument from "../examples/instrument-faceplate.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";
import { fixtureEntry } from "./helpers/read-harness";

// #311 F5a（docs/design/runtime/instrument-faceplate.md「3. チューニングの窓の並び」）:
// 機器の小窓の段 9「詳細」でチューニングの窓を開く。左に項目の表（基本・全体の
// タブと選んだ行の説明）、右に小窓と同じ盤面と「閉じる」。小窓と合わせて 4 枚まで。
// 中央のトレンドの列（F6a）は「この窓で収集」の開始・停止・クリアを確かめる。
// セルからの書込み（F5b）は runtime-mode.spec.ts。

const tic = instrument.equipment.find((item) => item.code === "TIC-01")!;
const tic2 = instrument.equipment.find((item) => item.code === "TIC-02")!;
const placementOf = (equipmentId: string) =>
  (instrument.screens[0].objects as any[]).find(
    (object) =>
      object.shape.type === "symbol" &&
      object.shape.equipmentId === equipmentId,
  )!;
/** `scale` を持たない機器（図面に置かない。一覧から開く）。 */
const pumpId = "0199f900-0000-7000-8000-0000000002f1";

function tuningProject() {
  const project = structuredClone(instrument) as any;
  project.equipmentTypes.push({
    id: "0199f900-0000-7000-8000-0000000001f1",
    name: "ポンプ",
    slots: [
      {
        name: "run",
        type: "bool",
        direction: "read",
        label: "運転",
        description: "運転中なら真",
      },
      {
        name: "hours",
        type: "number",
        direction: "read",
        label: "運転時間",
        description: "積算の運転時間",
      },
    ],
  });
  project.equipment.push({
    id: pumpId,
    typeId: "0199f900-0000-7000-8000-0000000001f1",
    code: "P-01",
    name: "送液ポンプ",
    bindings: [
      { slotName: "run", externalName: "Sample.Pump1.run" },
      { slotName: "hours", externalName: "Sample.Pump1.hours" },
    ],
  });
  return project;
}

/** 全機器の slot を Good で届ける。`values` に無い slot は 0 / false。 */
async function send(
  page: Page,
  sequence: number,
  values: Record<string, number | boolean> = {},
) {
  const project = tuningProject();
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  const { projectId, projectRevision } = project.manifest;
  update.sequence = sequence;
  Object.assign(update.text, {
    projectId,
    projectRevision,
    readings: {},
    provenance: {},
  });
  const [template] = update.slots.slots;
  Object.assign(update.slots, { projectId, projectRevision });
  update.slots.slots = project.equipment.flatMap((equipment: any) => {
    const type = project.equipmentTypes.find(
      (item: any) => item.id === equipment.typeId,
    );
    return equipment.bindings.map((binding: any) => {
      const slot = type.slots.find(
        (item: any) => item.name === binding.slotName,
      );
      const kind = slot.type === "bool" ? "bool" : "number";
      const value =
        values[`${equipment.code}.${binding.slotName}`] ??
        (kind === "bool" ? false : 0);
      return {
        ...structuredClone(template),
        key: { equipmentId: equipment.id, slotName: binding.slotName },
        expectedType: kind,
        externalName: binding.externalName,
        reading: {
          state: "resolved",
          quality: "good",
          value: { type: kind, value },
        },
      };
    });
  });
  return page.evaluate(
    (update) => (window as any).__readHarness.delivery.receive(update),
    update,
  );
}

async function start(page: Page, theme: "light" | "dark") {
  await page.setViewportSize({ width: 1400, height: 1000 });
  await fixtureEntry(page);
  await page.goto("/");
  await chooseTheme(page, theme);
  await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
  await openProject(page, {
    name: "tuning.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(tuningProject())),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  expect(
    await send(page, 1, {
      "TIC-01.pv": 72.4,
      "TIC-01.sv": 80,
      "TIC-01.mv": 35,
      "TIC-01.mode": 2,
      "P-01.run": true,
      "P-01.hours": 1234,
    }),
  ).toBe(true);
}

const equipmentPopup = (page: Page, id: string) =>
  page.locator(`[data-preview-popup="${id}"][data-popup-kind="equipment"]`);
const tuningWindow = (page: Page, id: string) =>
  page.locator(`[data-preview-popup="${id}"][data-popup-kind="tuning"]`);

async function openFromPlacement(page: Page, equipmentId: string) {
  // 先に開いた小窓が図面の機器を覆うことがあるので、キーで開く。
  const symbol = mainCanvas(page).locator(
    `g[data-object-id="${placementOf(equipmentId).id}"]`,
  );
  await symbol.focus();
  await symbol.press("Enter");
  const popup = equipmentPopup(page, equipmentId);
  await expect(popup).toBeVisible();
  return popup;
}

const rowNames = (window: Locator) =>
  window
    .locator("[data-tuning-row]")
    .evaluateAll((rows) =>
      rows.map((row) => row.getAttribute("data-tuning-row")),
    );

for (const theme of ["light", "dark"] as const) {
  test(`詳細 opens the tuning window with the item table and the faceplate in ${theme}`, async ({
    page,
  }) => {
    await start(page, theme);
    const popup = await openFromPlacement(page, tic.id);
    const detail = popup.getByRole("button", { name: "詳細", exact: true });
    await detail.click();
    const window = tuningWindow(page, tic.id);
    await expect(window).toBeVisible();
    await expect(window).toHaveAttribute(
      "aria-label",
      "チューニングの窓：TIC-01 · 温度調節 1",
    );
    // 既定の寸法（1240×600 ほど）。
    const box = (await window.boundingBox())!;
    const area = (await page
      .getByRole("group", { name: "小窓表示領域" })
      .boundingBox())!;
    expect(Math.round(box.width)).toBe(
      Math.round(Math.min(1240, area.width * 0.9)),
    );
    expect(Math.round(box.height)).toBe(
      Math.round(Math.min(600, area.height * 0.9)),
    );

    // 基本: scale を持つ slot と write.input を持つ slot。宣言の順。
    const basic = window.getByRole("tab", { name: "基本", exact: true });
    const all = window.getByRole("tab", { name: "全体", exact: true });
    await expect(basic).toHaveAttribute("aria-selected", "true");
    expect(await rowNames(window)).toEqual(["pv", "sv", "mv"]);
    const pv = window.locator('[data-tuning-row="pv"]');
    await expect(pv.locator("td")).toHaveText(["1", "PV", /72\.4/, /./]);
    // 選んだ行（既定は先頭）の説明。
    const description = window.locator("[data-tuning-description]");
    await expect(description).toContainText("測定値");
    await window.locator('[data-tuning-row="sv"]').click();
    await expect(window.locator('[data-tuning-row="sv"]')).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(description).toContainText("設定値");
    // 上下キーで選ぶ。
    await window.getByRole("grid").focus();
    await page.keyboard.press("ArrowDown");
    await expect(description).toContainText("操作出力");
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    await expect(description).toContainText("測定値");

    // 全体: 採用した全 slot。
    await all.click();
    await expect(all).toHaveAttribute("aria-selected", "true");
    expect(await rowNames(window)).toEqual(["pv", "sv", "mv", "mode"]);
    await window.locator('[data-tuning-row="mode"]').click();
    await expect(description).toContainText("運転モード");

    // 右: 小窓と同じ盤面（同じ部品・同じ操作の可否）。窓の中に「詳細」は無い。
    // 読取の harness は実 Hub の購読なので、Editor の模擬の操作は小窓と同じく止まる。
    // 配置の引き継ぎと一覧からの読むだけは runtime-mode.spec.ts で確かめる。
    const rows = window.getByRole("region", { name: "機器の操作" });
    await expect(rows).toBeVisible();
    await expect(rows.locator("[data-operation-disabled]")).toHaveText(
      (await popup.locator("[data-operation-disabled]").textContent()) ?? "",
    );
    await expect(window.locator("[data-equipment-detail]")).toHaveCount(0);
    // 模擬の表示は出さない。
    await expect(window).not.toContainText("SIM");
    // 右の盤面の操作が止まっている間は、書ける数値の行（SV）のデータの欄も
    // 入力にならない（#311 F5b。書込みは runtime-mode.spec.ts で確かめる）。
    const sv = window.locator('[data-tuning-row="sv"] [data-tuning-value]');
    await expect(sv).toHaveAttribute("aria-readonly", "true");
    await expect(sv).not.toHaveAttribute("data-tuning-editable");
    await window.locator('[data-tuning-row="sv"]').click();
    await sv.click();
    await window.getByRole("grid").press("Enter");
    await expect(window.getByRole("grid").getByRole("textbox")).toHaveCount(0);

    // 「閉じる」で閉じ、小窓は残る。
    await window.getByRole("button", { name: "閉じる", exact: true }).click();
    await expect(window).toHaveCount(0);
    await expect(popup).toBeVisible();
    // Esc でも閉じる。開き直すと既定のタブに戻る。
    await detail.click();
    await expect(window).toBeVisible();
    await expect(basic).toHaveAttribute("aria-selected", "true");
    await window.getByRole("grid").focus();
    await page.keyboard.press("Escape");
    await expect(window).toHaveCount(0);
    await expect(popup).toBeVisible();
  });

  test(`a device without scale opens the tuning window on 全体 from the list in ${theme}`, async ({
    page,
  }) => {
    await start(page, theme);
    await page.getByRole("button", { name: "機器一覧", exact: true }).click();
    const picker = page.getByRole("dialog", { name: "機器一覧", exact: true });
    await picker.locator(`input[value="${pumpId}"]`).check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    const popup = equipmentPopup(page, pumpId);
    await popup.getByRole("button", { name: "詳細", exact: true }).click();
    const window = tuningWindow(page, pumpId);
    await expect(window).toBeVisible();
    await expect(
      window.getByRole("tab", { name: "全体", exact: true }),
    ).toHaveAttribute("aria-selected", "true");
    expect(await rowNames(window)).toEqual(["run", "hours"]);
    await expect(window.locator('[data-tuning-row="hours"] td')).toHaveText([
      "2",
      "運転時間",
      "1234",
      "",
    ]);
    await expect(window.locator("[data-tuning-description]")).toContainText(
      "運転中なら真",
    );
    await window.getByRole("tab", { name: "基本", exact: true }).click();
    await expect(window.locator("[data-tuning-row]")).toHaveCount(0);
    await expect(window).toContainText("基本の項目がありません");
    // scale を持つ slot が無いのでトレンドの列は出ない（§3）。
    await expect(window.getByRole("region", { name: "トレンド" })).toHaveCount(
      0,
    );
  });

  test(`the tuning trend collects from 開始 and stops and clears in ${theme}`, async ({
    page,
  }) => {
    await start(page, theme);
    const popup = await openFromPlacement(page, tic.id);
    await popup.getByRole("button", { name: "詳細", exact: true }).click();
    const window = tuningWindow(page, tic.id);
    const trend = window.getByRole("region", { name: "トレンド" });
    await expect(trend).toBeVisible();
    // ペンは scale を持つ slot（PV・SV・MV）。既定は全部選ぶ。
    const pens = trend.locator("[data-tuning-pen]");
    await expect(pens).toHaveCount(3);
    expect(
      await pens.evaluateAll((items) =>
        items.map((item) => item.getAttribute("data-tuning-pen")),
      ),
    ).toEqual(["pv", "sv", "mv"]);
    for (const box of await trend.getByRole("checkbox").all())
      await expect(box).toBeChecked();
    const state = trend.locator("[data-tuning-trend-state]");
    await expect(state).toHaveAttribute("data-tuning-trend-state", "idle");
    await expect(trend).toContainText("「開始」で");

    // 開始: 1 秒ごとに今の読取の値を貯める。
    await trend.getByRole("button", { name: "開始", exact: true }).click();
    await expect(state).toHaveAttribute(
      "data-tuning-trend-state",
      "collecting",
    );
    await expect(state).toContainText(/[2-9] 点|\d{2,} 点/, { timeout: 5000 });
    await expect(
      window.getByRole("list", { name: "ペンの凡例" }),
    ).toContainText("PV（この窓で収集・左の目盛）");
    // 外したペンは描かない。
    await trend.locator('[data-tuning-pen="mv"] input').uncheck();
    await expect(
      window.getByRole("list", { name: "ペンの凡例" }),
    ).not.toContainText("MV（この窓で収集）");

    // 停止: 貯めるのを止め、点は残す。
    await trend.getByRole("button", { name: "停止", exact: true }).click();
    await expect(state).toHaveAttribute("data-tuning-trend-state", "stopped");
    const stopped = await state.textContent();
    await page.waitForTimeout(1500);
    await expect(state).toHaveText(stopped!);
    // クリア: 点を消し、開始の前へ戻る。
    await trend.getByRole("button", { name: "クリア", exact: true }).click();
    await expect(state).toHaveAttribute("data-tuning-trend-state", "idle");
    await expect(state).toContainText("0 点");

    // 窓を列の最小幅より狭くしても、右の盤面へ横のスクロールで届く。
    await page.setViewportSize({ width: 820, height: 1000 });
    const grid = window.locator(".tuning");
    await expect
      .poll(() =>
        grid.evaluate((el) => ({
          overflowX: getComputedStyle(el).overflowX,
          scrolls: el.scrollWidth > el.clientWidth,
        })),
      )
      .toEqual({ overflowX: "auto", scrolls: true });
    const close = window.getByRole("button", { name: "閉じる", exact: true });
    await close.scrollIntoViewIfNeeded();
    await expect(close).toBeInViewport();
    await close.click();
    await expect(window).toHaveCount(0);
  });
}

/** 重なった小窓の「詳細」もキーで押す（押すと窓が前面へ出る）。 */
async function pressDetail(popup: Locator) {
  const detail = popup.getByRole("button", { name: "詳細", exact: true });
  await detail.focus();
  await detail.press("Enter");
}

test("tuning windows share the four-window limit and front an open one", async ({
  page,
}) => {
  await start(page, "light");
  const first = await openFromPlacement(page, tic.id);
  const second = await openFromPlacement(page, tic2.id);
  await pressDetail(first);
  await pressDetail(second);
  await expect(page.locator("[data-preview-popup]")).toHaveCount(4);
  // 同じ機器の窓は前面へ出すだけ。
  await pressDetail(first);
  await expect(page.locator("[data-preview-popup]")).toHaveCount(4);
  await expect(tuningWindow(page, tic.id)).toHaveCSS("z-index", "4");
  // 5 枚目は開けない。
  await page.getByRole("button", { name: "機器一覧", exact: true }).click();
  const picker = page.getByRole("dialog", { name: "機器一覧", exact: true });
  await expect(picker.locator(`input[value="${pumpId}"]`)).toBeDisabled();
  await expect(picker).toContainText("小窓は4件まで");
  await page.keyboard.press("Escape");
  await expect(page.locator("[data-preview-popup]")).toHaveCount(4);
});

// #311 F6c: 縦軸スケール（窓の間だけ）と、いま収集している窓の一覧。
test("the tuning trend changes the vertical axis and lists collecting windows", async ({
  page,
}) => {
  await start(page, "light");
  const first = await openFromPlacement(page, tic.id);
  const second = await openFromPlacement(page, tic2.id);
  await pressDetail(first);
  await pressDetail(second);
  const one = tuningWindow(page, tic.id);
  const two = tuningWindow(page, tic2.id);
  const legend = (window: Locator) =>
    window.getByRole("list", { name: "ペンの凡例" });

  const startIn = (window: Locator) =>
    window.locator("[data-tuning-trend-start]").click();
  // 後から開いた窓（TIC-02）が前にあるうちに収集を始め、TIC-01 の窓を前へ出す。
  await startIn(two);
  await pressDetail(first);

  // 縦軸: 最小が最大以上なら誤りで変えない。正しければ凡例の範囲が変わる。
  await one.locator("[data-tuning-axes-toggle]").click();
  const axes = one.getByRole("form", { name: "縦軸スケール" });
  await axes.getByLabel("PVの最小").fill("120");
  await axes.getByLabel("PVの最大").fill("100");
  await axes.getByRole("button", { name: "適用", exact: true }).click();
  await expect(axes.getByRole("alert")).toContainText("最小は最大より小さく");
  await axes.getByLabel("PVの最小").fill("50");
  await axes.getByRole("button", { name: "適用", exact: true }).click();
  await expect(axes).toHaveCount(0);
  await expect(legend(one)).toContainText("50.0〜100.0");
  await expect(one.locator("[data-tuning-axes-toggle]")).toContainText(
    "変更あり",
  );
  // 既定に戻す。
  await one.locator("[data-tuning-axes-toggle]").click();
  await axes.getByRole("button", { name: "既定に戻す", exact: true }).click();
  await expect(legend(one)).toContainText("0.0〜200.0");

  // 収集中一覧: 2 つの窓で開始すると両方載り、一覧から止められる。
  await startIn(one);
  await one.locator("[data-tuning-collections-toggle]").click();
  const list = one.getByRole("region", { name: "収集中一覧" });
  await expect(list.locator("[data-tuning-collection]")).toHaveCount(2);
  await expect(one.locator("[data-tuning-collections-toggle]")).toContainText(
    "（2）",
  );
  const row = list.locator(`[data-tuning-collection="${tic2.id}"]`);
  await expect(row).toContainText("TIC-02");
  // 前面へ: もう一方の窓が前に出る。
  await row.getByRole("button", { name: "前面へ", exact: true }).click();
  await expect(two).toHaveCSS("z-index", "4");
  // 停止: その窓の収集が止まり、一覧から外れる。
  await row
    .getByRole("button", { name: "停止", exact: true })
    .dispatchEvent("click");
  await expect(two.locator("[data-tuning-trend-state]")).toHaveAttribute(
    "data-tuning-trend-state",
    "stopped",
  );
  await expect(list.locator("[data-tuning-collection]")).toHaveCount(1);
  // 窓を閉じると外れる。
  await one
    .getByRole("button", { name: "閉じる", exact: true })
    .dispatchEvent("click");
  await expect(one).toHaveCount(0);
  await two.locator("[data-tuning-collections-toggle]").click();
  await expect(
    two
      .getByRole("region", { name: "収集中一覧" })
      .locator("[data-tuning-collection]"),
  ).toHaveCount(0);
});

// #311 F6c レビュー: ペンが 3 本以上のとき、左右の目盛の持ち主と目盛の無いペンを
// 出す。目盛の無いペンはそれぞれの範囲で描かれ、カーソルは実値を返す。
test("with three pens the axis owners are named and the cursor reads real values", async ({
  page,
}) => {
  await page.clock.install();
  await start(page, "light");
  expect(
    await send(page, 2, {
      "TIC-01.pv": 25,
      "TIC-01.sv": 250,
      "TIC-01.mv": 750,
      "TIC-01.mode": 2,
    }),
  ).toBe(true);
  const popup = await openFromPlacement(page, tic.id);
  await popup.getByRole("button", { name: "詳細", exact: true }).click();
  const window = tuningWindow(page, tic.id);
  const trend = window.getByRole("region", { name: "トレンド" });
  // PV 0–100・SV 0–500・MV 0–1,000 にする。
  await trend.locator("[data-tuning-axes-toggle]").click();
  const axes = trend.getByRole("form", { name: "縦軸スケール" });
  for (const [label, max] of [
    ["PV", "100"],
    ["SV", "500"],
    ["MV", "1000"],
  ] as const) {
    await axes.getByLabel(`${label}の最小`).fill("0");
    await axes.getByLabel(`${label}の最大`).fill(max);
  }
  await axes.getByRole("button", { name: "適用", exact: true }).click();
  const owners = trend.locator("[data-tuning-axis-owners]");
  await expect(owners).toContainText("左の目盛は PV、右の目盛は SV");
  const legend = window.getByRole("list", { name: "ペンの凡例" });
  await expect(legend).toContainText("PV（この窓で収集・左の目盛）");
  await expect(legend).toContainText("MV（この窓で収集・目盛なし）");

  const t = await page.evaluate(() => Date.now());
  await page.clock.pauseAt(t + 2000);
  await trend.locator("[data-tuning-trend-start]").click();
  await page.clock.runFor(3000);
  await expect(trend.locator("[data-tuning-trend-state]")).toContainText(
    "4 点",
  );
  const mvValue = () =>
    legend
      .locator("li", { hasText: "MV（" })
      .locator(".bi-trend__value")
      .first();
  /** 描画域の右端（最後の点）を指す。 */
  async function pointLatest() {
    const grid = (await window
      .locator("line.bi-trend__grid")
      .first()
      .boundingBox())!;
    await page.mouse.move(grid.x + grid.width - 2, grid.y);
  }
  await pointLatest();
  await expect(mvValue()).toContainText("750");
  // PV を隠すと左が SV・右が MV になり、MV のカーソルは同じ実値のまま。
  await trend.locator('[data-tuning-pen="pv"] input').uncheck();
  await expect(owners).toHaveCount(0);
  await expect(legend).toContainText("MV（この窓で収集）");
  await pointLatest();
  await expect(mvValue()).toContainText("750");
});

// #311 F6d: 「CSV 出力」。窓で集めた点だけのとき、履歴は読まずに書き出す。
test("the tuning trend exports the collected pens as CSV", async ({ page }) => {
  await page.clock.install();
  await start(page, "light");
  expect(
    await send(page, 2, {
      "TIC-01.pv": 25,
      "TIC-01.sv": 250,
      "TIC-01.mv": 750,
      "TIC-01.mode": 2,
    }),
  ).toBe(true);
  const popup = await openFromPlacement(page, tic.id);
  await popup.getByRole("button", { name: "詳細", exact: true }).click();
  const window = tuningWindow(page, tic.id);
  const trend = window.getByRole("region", { name: "トレンド" });
  const button = trend.locator("[data-tuning-trend-csv]");
  // 点がまだ無い間は押せない。
  await expect(button).toBeDisabled();
  const t = await page.evaluate(() => Date.now());
  await page.clock.pauseAt(t + 2000);
  await trend.locator("[data-tuning-trend-start]").click();
  await page.clock.runFor(3000);
  await expect(trend.locator("[data-tuning-trend-state]")).toContainText(
    "4 点",
  );
  await expect(button).toBeEnabled();
  const downloading = page.waitForEvent("download");
  await button.click();
  const download = await downloading;
  expect(download.suggestedFilename()).toMatch(
    new RegExp(`^tuning-${tic.id}-\\d{8}-\\d{6}\\.csv$`),
  );
  const text = (await readFile((await download.path())!, "utf8")).replace(
    "﻿",
    "",
  );
  const rows = text.trimEnd().split("\r\n");
  expect(rows[0]).toMatch(
    /^時刻,PV( \[.*\])?,PV 品質,SV.*,SV 品質,MV.*,MV 品質$/,
  );
  expect(rows).toHaveLength(5);
  // 窓で集めた値には品質が無い。
  expect(rows[1]).toMatch(
    /^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3},25,,250,,750,$/,
  );
  await expect(trend.getByRole("alert")).toHaveCount(0);
});

// #311 F6c 罫線間隔（trend-v0.3.0 の `timeStepMs`）。
test("the tuning trend fixes the time gridline interval", async ({ page }) => {
  await page.clock.install();
  await start(page, "light");
  expect(
    await send(page, 2, {
      "TIC-01.pv": 25,
      "TIC-01.sv": 250,
      "TIC-01.mv": 750,
      "TIC-01.mode": 2,
    }),
  ).toBe(true);
  const popup = await openFromPlacement(page, tic.id);
  await popup.getByRole("button", { name: "詳細", exact: true }).click();
  const window = tuningWindow(page, tic.id);
  const trend = window.getByRole("region", { name: "トレンド" });
  const t = await page.evaluate(() => Date.now());
  await page.clock.pauseAt(t + 2000);
  await trend.locator("[data-tuning-trend-start]").click();
  await page.clock.runFor(3000);
  // 縦の罫線（時刻）の x の位置。
  const xs = () =>
    window
      .locator("line.bi-trend__grid")
      .evaluateAll((lines) =>
        lines
          .filter((line) => line.getAttribute("x1") === line.getAttribute("x2"))
          .map((line) => Number(line.getAttribute("x1"))),
      );
  const auto = await xs();
  const select = trend.locator("[data-tuning-time-step]");
  await expect(select).toHaveValue("null");
  await select.selectOption({ label: "1 分" });
  // 既定の 2 分の範囲なら 1 分の罫線は 2〜3 本で、隣との間は図の幅の半分。
  await expect.poll(async () => (await xs()).length).toBeLessThanOrEqual(3);
  const minute = await xs();
  expect(minute.length).toBeGreaterThanOrEqual(2);
  const width = await window
    .locator("line.bi-trend__grid")
    .first()
    .evaluate((line) => Number(line.getAttribute("x2")));
  expect(Math.abs(minute[1] - minute[0] - width / 2)).toBeLessThan(2);
  await expect(trend.locator("[data-tuning-time-step-dense]")).toHaveCount(0);
  // 5 分なら 2 分の範囲に罫線は 1 本まで。
  await select.selectOption({ label: "5 分" });
  await expect.poll(async () => (await xs()).length).toBeLessThanOrEqual(1);
  await select.selectOption({ label: "自動" });
  await expect.poll(async () => (await xs()).length).toBe(auto.length);
});

// #465 レビュー: 1 分のまま範囲を広げて罫線が細かすぎると、部品は自動で描き、
// 窓は選択を変えずに案内を出す。範囲を狭めて 1 分で描けるようになると案内だけ消える。
test("the tuning trend says when the chosen gridline interval is too dense", async ({
  page,
}) => {
  await page.clock.install();
  await start(page, "light");
  expect(
    await send(page, 2, {
      "TIC-01.pv": 25,
      "TIC-01.sv": 250,
      "TIC-01.mv": 750,
      "TIC-01.mode": 2,
    }),
  ).toBe(true);
  const popup = await openFromPlacement(page, tic.id);
  await popup.getByRole("button", { name: "詳細", exact: true }).click();
  const window = tuningWindow(page, tic.id);
  const trend = window.getByRole("region", { name: "トレンド" });
  const t = await page.evaluate(() => Date.now());
  await page.clock.pauseAt(t + 2000);
  await trend.locator("[data-tuning-trend-start]").click();
  await page.clock.runFor(3000);
  const select = trend.locator("[data-tuning-time-step]");
  await select.selectOption({ label: "1 分" });
  const dense = trend.locator("[data-tuning-time-step-dense]");
  await expect(dense).toHaveCount(0);
  // Ctrl+ホイールで範囲を広げる（1 回で 1.25 倍）。
  const plot = window
    .locator("svg")
    .filter({ has: page.locator("line.bi-trend__grid") })
    .first();
  const box = (await plot.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.keyboard.down("Control");
  for (let i = 0; i < 30 && (await dense.count()) === 0; i++)
    await page.mouse.wheel(0, 100);
  await expect(dense).toBeVisible();
  await expect(select).toHaveValue("60000");
  // 狭めると 1 分で描けるようになり、案内だけ消える。
  for (let i = 0; i < 30 && (await dense.count()) > 0; i++)
    await page.mouse.wheel(0, -100);
  await page.keyboard.up("Control");
  await expect(dense).toHaveCount(0);
  await expect(select).toHaveValue("60000");
});
