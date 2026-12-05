import { test, expect, type Locator, type Page } from "@playwright/test";
import instrument from "../examples/instrument-faceplate.project.json" with { type: "json" };
import presentation from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";
import { fixtureEntry } from "./helpers/read-harness";

// #311 F4b（docs/design/runtime/instrument-faceplate.md「1. 小窓の並び」）:
// 機器の小窓は細長い 1 列の盤面。上から 札掛け・状態の札 → 機器番号・名称 →
// 警報の灯 → 縦の棒と印 → 数値の行 → 横の棒 → モードのボタン → モードの灯・
// 制御の形式。灯・札は Good の値だけで点き、取得不能は印で出る。段 5 の書ける
// 行を押すと入力と ▲▼ が開く。小窓は盤面だけで、読取の一覧は出さない
// （2026-12-05）。模擬かどうかも盤面には出さない（Hub の責任）。

const tic = instrument.equipment.find((item) => item.code === "TIC-01")!;
const ticPlacement = (instrument.screens[0].objects as any[]).find(
  (object) =>
    object.shape.type === "symbol" && object.shape.equipmentId === tic.id,
)!;
const extraSlots = [
  {
    name: "status",
    type: "state",
    direction: "read",
    label: "状態",
    faceplate: { show: "badge" },
    stateDisplay: {
      source: "value",
      rows: [
        { match: 0, text: "正常", color: "#16a34a" },
        { match: 1, text: "異常", color: "#dc2626" },
      ],
      otherwise: { text: "不明", color: "#64748b" },
    },
  },
  {
    name: "pvHigh",
    type: "bool",
    direction: "read",
    faceplate: { show: "alarm", text: "PVH" },
  },
  {
    name: "pvLow",
    type: "bool",
    direction: "read",
    faceplate: { show: "alarm", text: "PVL" },
  },
  {
    name: "auto",
    type: "bool",
    direction: "read",
    faceplate: { show: "lamp", text: "AUT" },
  },
  {
    name: "form",
    type: "state",
    direction: "read",
    faceplate: { show: "text" },
    stateDisplay: {
      source: "value",
      rows: [{ match: 1, text: "単ループ", color: "#2563eb" }],
      otherwise: { text: "不明", color: "#64748b" },
    },
  },
] as const;

/** The instrument sample with a badge, alarm and mode lamps and a control text on TIC-01. */
function instrumentProject() {
  const project = structuredClone(instrument) as any;
  const type = project.equipmentTypes.find(
    (item: any) => item.id === tic.typeId,
  );
  type.slots.push(...structuredClone(extraSlots));
  const equipment = project.equipment.find((item: any) => item.id === tic.id);
  for (const slot of extraSlots)
    equipment.bindings.push({
      slotName: slot.name,
      externalName: `Sample.Loop1.${slot.name}`,
    });
  return project;
}

type Reading = number | boolean | "bad" | { simulated: number | boolean };
/**
 * Delivers TIC-01's slots; a slot not in `values` reads Good 0. A
 * `{ simulated }` value reads Good from the Hub's simulation.
 */
async function send(
  page: Page,
  sequence: number,
  values: Record<string, Reading>,
) {
  const project = instrumentProject();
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
  // The read plan covers every equipment: the others read Good 0 / false.
  update.slots.slots = project.equipment.flatMap((equipment: any) => {
    const type = project.equipmentTypes.find(
      (item: any) => item.id === equipment.typeId,
    );
    return equipment.bindings.map((binding: any) => {
      const slot = type.slots.find(
        (item: any) => item.name === binding.slotName,
      );
      const kind = slot.type === "bool" ? "bool" : "number";
      const own =
        equipment.id === tic.id ? values[binding.slotName] : undefined;
      const simulated = typeof own === "object" && own !== null;
      const value = simulated
        ? own.simulated
        : (own ?? (kind === "bool" ? false : 0));
      const row = structuredClone(template);
      if (simulated) row.provenance.valueSource = "simulation";
      return {
        ...row,
        key: { equipmentId: equipment.id, slotName: binding.slotName },
        expectedType: kind,
        externalName: binding.externalName,
        reading:
          value === "bad"
            ? { state: "resolved", quality: "bad", value: null }
            : {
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

/** The faceplate's steps from the top: the numbers, and their tops increasing. */
async function stepsInOrder(popup: Locator) {
  const steps = popup.locator("[data-faceplate-step]");
  const numbers = await steps.evaluateAll((elements) =>
    elements.map((element) => element.getAttribute("data-faceplate-step")),
  );
  const tops = await steps.evaluateAll((elements) =>
    elements.map((element) => element.getBoundingClientRect().top),
  );
  expect(tops).toEqual([...tops].sort((a, b) => a - b));
  return numbers;
}

const lamp = (popup: Locator, name: string) =>
  popup.locator(`[data-faceplate-lamp="${name}"]`);

for (const theme of ["light", "dark"] as const)
  test(`the instrument faceplate is one column in order in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 1000 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await openProject(page, {
      name: "instrument.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(instrumentProject())),
    });
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    expect(
      await send(page, 1, {
        status: 0,
        pv: 72.4,
        sv: 80,
        mv: 35,
        mode: 2,
        pvHigh: true,
        pvLow: false,
        auto: true,
        form: 1,
      }),
    ).toBe(true);
    await mainCanvas(page)
      .locator(`g[data-object-id="${ticPlacement.id}"]`)
      .click();
    const popup = page.locator(
      `[data-preview-popup="${tic.id}"][data-popup-kind="equipment"]`,
    );
    await expect(popup).toBeVisible();
    // 既定の幅は細長い（最小の 320px）。
    expect((await popup.boundingBox())!.width).toBeLessThanOrEqual(321);
    // 高さは盤面の中身に合わせる（下に空きを残さず、スクロールも出さない）。
    await expect(popup.locator("header small")).toHaveCount(0);
    const fitGap = () =>
      popup.evaluate((element) => {
        const scroller = element.querySelector(".equipment-content")!;
        const content = element.querySelector(".fit")!;
        return {
          overflow: scroller.scrollHeight - scroller.clientHeight,
          gap:
            scroller.getBoundingClientRect().bottom -
            content.getBoundingClientRect().bottom,
        };
      });
    await expect
      .poll(async () => {
        const { overflow, gap } = await fitGap();
        return overflow <= 1 && Math.abs(gap) <= 2;
      })
      .toBe(true);
    // 低い画面では上限で抑えてスクロールし、画面の縦だけを広げると中身に合わせ直す。
    await page.setViewportSize({ width: 1280, height: 560 });
    await expect.poll(async () => (await fitGap()).overflow).toBeGreaterThan(1);
    await page.setViewportSize({ width: 1280, height: 1000 });
    await expect
      .poll(async () => {
        const { overflow, gap } = await fitGap();
        return overflow <= 1 && Math.abs(gap) <= 2;
      })
      .toBe(true);

    const panel = popup.getByRole("region", { name: "機器の盤面" });
    await expect(panel).toHaveAttribute("data-faceplate-kind", "instrument");
    expect(await stepsInOrder(panel)).toEqual([
      "1",
      "2",
      "3",
      "4",
      "5",
      "6",
      "7",
      "8",
    ]);
    await expect(panel.locator("[data-faceplate-tag-space]")).toBeVisible();
    await expect(panel.locator('[data-faceplate-badge="status"]')).toHaveText(
      "正常",
    );
    await expect(panel.locator("[data-faceplate-code]")).toHaveText("TIC-01");
    await expect(panel.locator("[data-faceplate-name]")).toHaveText(tic.name);

    // 段 3・8: 灯は Good の真で点き、偽で消える。点いた灯は地と違う塗り。
    await expect(lamp(panel, "pvHigh")).toHaveAttribute(
      "data-lamp-state",
      "on",
    );
    await expect(lamp(panel, "pvLow")).toHaveAttribute(
      "data-lamp-state",
      "off",
    );
    await expect(lamp(panel, "auto")).toHaveAttribute("data-lamp-state", "on");
    const background = (locator: Locator) =>
      locator.evaluate((element) => getComputedStyle(element).backgroundColor);
    expect(await background(lamp(panel, "pvHigh"))).not.toBe(
      await background(lamp(panel, "pvLow")),
    );
    await expect(panel.locator('[data-faceplate-control="form"]')).toHaveText(
      "単ループ",
    );

    // 段 4・6: pv の縦の棒に sv の印、mv は横の棒。
    await expect(panel.locator("[data-faceplate-bar]")).toHaveCount(1);
    await expect(
      panel.locator('[data-faceplate-bar="pv"] [data-faceplate-marker="sv"]'),
    ).toHaveAttribute("data-marker-state", "good");
    await expect(panel.locator('[data-faceplate-hbar="mv"]')).toHaveAttribute(
      "data-level-state",
      "good",
    );

    // 段 5: 数値の行（表示名・値・単位）。宣言の順。
    const numbers = panel.locator("[data-faceplate-number]");
    await expect(numbers).toHaveCount(3);
    await expect(numbers.locator(".label")).toHaveText(["PV", "SV", "MV"]);
    await expect(numbers.nth(0).locator(".value")).toHaveText("72.4 ℃");

    // 段 7: 今のモードの文字のボタン 1 つ（生の値は出さない）。実Hubの購読中の
    // 模擬は書けないので押せず、選択肢は開かない（理由は盤面の一番下）。
    // 開閉・キーボード・確認の小窓は instrument-faceplate-sample.spec.ts。
    const mode = panel.locator(
      '[data-faceplate-step="7"] [data-operation-slot="mode"]',
    );
    const chooser = mode.locator("[data-mode-chooser]");
    await expect(chooser).toContainText("AUTO");
    await expect(mode).not.toContainText("現在値");
    await expect(chooser).toBeDisabled();
    await expect(chooser).toHaveAttribute("aria-expanded", "false");
    await expect(mode.locator("[data-mode-choices]")).toHaveCount(0);
    // 注意は盤面の一番下（段 8 の下）。
    const disabledNotice = panel.locator("[data-operation-disabled]");
    await expect(disabledNotice).toBeVisible();
    expect((await disabledNotice.boundingBox())!.y).toBeGreaterThan(
      (await panel.locator('[data-faceplate-step="8"]').boundingBox())!.y,
    );

    // 段 5 の書ける行を押すと、その行の下に入力と ▲▼ が開く。読むだけの行は開かない。
    await expect(numbers.nth(0).getByRole("button")).toHaveCount(0);
    const svRow = numbers.nth(1);
    const svToggle = svRow.getByRole("button", { name: /SV/ }).first();
    await expect(svToggle).toHaveAttribute("aria-expanded", "false");
    await expect(svRow.locator("[data-operation-slot='sv']")).toHaveCount(0);
    await svToggle.click();
    await expect(svToggle).toHaveAttribute("aria-expanded", "true");
    // 行を開くと小窓の高さが中身に追従する。
    await expect.poll(async () => (await fitGap()).overflow <= 1).toBe(true);
    const sv = svRow.locator("[data-operation-slot='sv']");
    // 押せるかどうか（模擬・書ける条件）は今の規則のまま。条件の切替は
    // instrument-faceplate-sample.spec.ts が確かめる。
    await expect(sv.getByRole("textbox")).toBeVisible();
    await expect(sv.getByRole("button", { name: "SVを増やす" })).toBeVisible();
    await expect(sv.getByRole("button", { name: "SVを減らす" })).toBeVisible();
    // ほかの書ける行も開ける（開いた行は閉じない）。もう一度押すと閉じる。
    const mvToggle = numbers.nth(2).getByRole("button", { name: /MV/ }).first();
    await mvToggle.click();
    await expect(
      numbers.nth(2).locator("[data-operation-slot='mv']").getByRole("textbox"),
    ).toBeVisible();
    await expect(svRow.locator("[data-operation-slot='sv']")).toHaveCount(1);
    await mvToggle.click();
    await expect(
      numbers.nth(2).locator("[data-operation-slot='mv']"),
    ).toHaveCount(0);

    // 小窓は盤面だけ（読取の一覧は出さない）。
    await expect(popup.locator("[data-equipment-slot]")).toHaveCount(0);
    await popup.screenshot({
      path: test.info().outputPath(`faceplate-panel-${theme}.png`),
    });
    // 利用者が寸法を変えたら、以後は中身に合わせない。
    const resize = popup.locator("[data-popup-resize]");
    await resize.press("Shift+ArrowUp");
    const resized = (await popup.boundingBox())!.height;
    await svToggle.click();
    await expect(svRow.locator("[data-operation-slot='sv']")).toHaveCount(0);
    await page.waitForTimeout(100);
    expect((await popup.boundingBox())!.height).toBe(resized);

    // Bad は消灯にせず取得不能の印（破線の枠）。札・制御の形式・印も同じ。
    expect(
      await send(page, 2, {
        status: "bad",
        pv: 72.4,
        sv: "bad",
        mv: 35,
        mode: 2,
        pvHigh: "bad",
        pvLow: false,
        auto: "bad",
        form: "bad",
      }),
    ).toBe(true);
    await expect(lamp(panel, "pvHigh")).toHaveAttribute(
      "data-lamp-state",
      "unavailable",
    );
    await expect(lamp(panel, "auto")).toHaveAttribute(
      "data-lamp-state",
      "unavailable",
    );
    expect(
      await lamp(panel, "pvHigh").evaluate(
        (element) => getComputedStyle(element).borderTopStyle,
      ),
    ).toBe("dashed");
    await expect(lamp(panel, "pvLow")).toHaveAttribute(
      "data-lamp-state",
      "off",
    );
    await expect(
      panel.locator('[data-faceplate-badge="status"]'),
    ).toHaveAttribute("data-badge-state", "unavailable");
    await expect(
      panel.locator('[data-faceplate-control="form"]'),
    ).toHaveAttribute("data-control-state", "unavailable");
    await expect(panel.locator('[data-faceplate-marker="sv"]')).toHaveAttribute(
      "data-marker-state",
      "unavailable",
    );
    await popup.screenshot({
      path: test.info().outputPath(`faceplate-panel-unavailable-${theme}.png`),
    });
  });

const [pump] = presentation.equipment;
const linkedId = "0199f600-0000-7000-8000-000000000020";

/** The presentation sample: no `scale`, run・stop buttons and an alarm lamp. */
function operationProject() {
  const project = structuredClone(presentation) as any;
  const [type] = project.equipmentTypes;
  type.slots.find((slot: any) => slot.name === "running").write = {
    label: "運転指令",
    buttons: [
      { label: "運転", value: true },
      { label: "停止", value: false },
    ],
  };
  type.slots.push({
    name: "remote",
    type: "bool",
    direction: "read",
    faceplate: { show: "alarm", text: "中央" },
  });
  project.equipment[0].bindings.push({
    slotName: "remote",
    externalName: "Demo.Remote",
  });
  return project;
}

for (const theme of ["light", "dark"] as const)
  test(`a simulated value is not marked on the faceplate in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 1000 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await openProject(page, {
      name: "instrument.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(instrumentProject())),
    });
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    // The alarm lamp, the badge, the control form and PV read Good from the
    // Hub's simulation; the other lamps are real.
    expect(
      await send(page, 1, {
        status: { simulated: 0 },
        pv: { simulated: 72.4 },
        sv: 80,
        mv: 35,
        mode: 2,
        pvHigh: { simulated: true },
        pvLow: true,
        auto: true,
        form: { simulated: 1 },
      }),
    ).toBe(true);
    await mainCanvas(page)
      .locator(`g[data-object-id="${ticPlacement.id}"]`)
      .click();
    const popup = page.locator(
      `[data-preview-popup="${tic.id}"][data-popup-kind="equipment"]`,
    );
    const panel = popup.getByRole("region", { name: "機器の盤面" });
    // Lit as a real value would be: whether a value is simulated is the Hub's
    // concern, so the faceplate shows no mark (2026-12-05).
    const simulatedLamp = lamp(panel, "pvHigh");
    await expect(simulatedLamp).toHaveAttribute("data-lamp-state", "on");
    await expect(simulatedLamp).not.toHaveAttribute("title", /模擬/);
    await expect(lamp(panel, "pvLow")).toHaveAttribute("data-lamp-state", "on");
    await expect(panel.locator("[data-faceplate-sim]")).toHaveCount(0);
    // The badge, the control form, the numbers and the bar show the value only.
    await expect(panel.locator('[data-faceplate-badge="status"]')).toHaveText(
      "正常",
    );
    const numbers = panel.locator("[data-faceplate-number]");
    await expect(numbers.nth(0).locator(".value")).toHaveText("72.4 ℃");
    const pvBar = panel.locator('[data-faceplate-bar="pv"]');
    await expect(pvBar.locator("[data-level-fill]")).not.toHaveAttribute(
      "fill-opacity",
      /.*/,
    );
    await expect(panel).not.toContainText("SIM");
    await popup.screenshot({
      path: test.info().outputPath(`faceplate-sim-${theme}.png`),
    });
  });

for (const theme of ["light", "dark"] as const)
  test(`a kind without scale is an operation faceplate in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 1000 });
    await page.goto("/");
    await chooseTheme(page, theme);
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "operation.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(operationProject())),
    });
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await mainCanvas(page).locator(`g[data-object-id="${linkedId}"]`).click();
    const popup = page.locator(
      `[data-preview-popup="${pump.id}"][data-popup-kind="equipment"]`,
    );
    const panel = popup.getByRole("region", { name: "機器の盤面" });
    await expect(panel).toHaveAttribute("data-faceplate-kind", "operation");
    // 段 1・2・3・操作のボタン（段 7）だけ。棒・数値の行は無い。
    expect(await stepsInOrder(panel)).toEqual(["1", "2", "3", "7"]);
    await expect(panel.locator("[data-faceplate-bar]")).toHaveCount(0);
    await expect(panel.locator("[data-faceplate-number]")).toHaveCount(0);
    // 読めない灯は消灯でなく取得不能。
    await expect(lamp(panel, "remote")).toHaveAttribute(
      "data-lamp-state",
      "unavailable",
    );

    // 操作のボタンは今の状態を強調する（確認の小窓を通る）。
    const running = panel.locator("[data-operation-slot='running']");
    const run = running.getByRole("button", { name: "運転", exact: true });
    await run.click();
    await page
      .getByRole("dialog", { name: "操作の確認" })
      .getByRole("button", { name: "実行" })
      .click();
    await expect(run).toHaveAttribute("aria-pressed", "true");
    // 操作のボタンは幅いっぱいの大きいボタンを縦に積む。
    const stop = running.getByRole("button", { name: "停止", exact: true });
    const runBox = (await run.boundingBox())!;
    const stopBox = (await stop.boundingBox())!;
    expect(stopBox.y).toBeGreaterThan(runBox.y + runBox.height - 1);
    expect(Math.abs(stopBox.width - runBox.width)).toBeLessThan(1);
    expect(runBox.width).toBeGreaterThan(
      (await panel.boundingBox())!.width * 0.8,
    );

    // 小窓は盤面だけ（読取の一覧は出さない）。
    await expect(popup.locator("[data-equipment-slot]")).toHaveCount(0);
    await popup.screenshot({
      path: test.info().outputPath(`faceplate-look-operation-${theme}.png`),
    });
  });
