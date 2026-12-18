import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import alarmSample from "../examples/process.project.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 状態の点滅（#310）。仕様: docs/design/graphics/bool-text-colors.md の「点滅」。

/**
 * Same test-only read source as screen-state-color.spec.ts. With `alarms`, the
 * mock alarm feed of alarm-badge.spec.ts is mounted too (`window.__bantoAlarmMock`).
 */
async function fixtureEntry(page: Page, alarms = false) {
  await page.route("**/src/main.ts*", async (route) => {
    const response = await route.fetch();
    const original = await response.text();
    const mount =
      /if \("__TAURI_INTERNALS__" in window\) \{[\s\S]*?\} else \{\s*mount\(App,\s*\{\s*target:\s*document\.getElementById\("app"\)\s*\}\);\s*\}/;
    expect(original).toMatch(mount);
    const alarmFeed = alarms
      ? `const { createMockAlarmFeed } = await import("/src/lib/mock-alarm-feed.ts");
      const { feed, control } = createMockAlarmFeed();
      window.__bantoAlarmMock = control;`
      : "";
    const injected = `
      import { createSubscriber } from "/node_modules/.vite/deps/svelte_reactivity.js";
      const trackSource = createSubscriber(() => () => {});
      const h = window.__readHarness = {};
      const source = {subscribe(project, begin) {
        h.delivery = begin();
        return () => {};
      }};
      ${alarmFeed}
      mount(App, {target: document.getElementById("app"), props: {${alarms ? "alarmFeed: feed, " : ""}get readSource() {trackSource(); return source;}}});
    `;
    await route.fulfill({ response, body: original.replace(mount, injected) });
  });
}

/** The tag is a bit; no edit is applied, so the Project revision stays 1. */
async function sendBit(
  page: Page,
  sequence: number,
  reading: { quality: "good"; boolValue: boolean } | { quality: "bad" },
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
      row.reading = { state: "invalid", reason: "typeMismatch" };
      row.provenance = null;
    }
  expect(
    await page.evaluate(
      (update) => (window as any).__readHarness.delivery.receive(update),
      update,
    ),
  ).toBe(true);
}

const RECT = "0199f600-0000-7000-8000-000000000d01";
const PIPE = "0199f600-0000-7000-8000-000000000d02";
const TABLE = "0199f600-0000-7000-8000-000000000d03";
const source = sample.screens[0].objects[6];
const RED = "rgb(220, 38, 38)";
const YELLOW = "rgb(253, 224, 71)";
const BLUE = "rgb(37, 99, 235)";
const UNKNOWN = "rgb(217, 119, 6)";
/** 編集画面に出る Text 自身の文言（#598 D3 の C）。 */
const OWN = "ポンプ1";

/** 故障（true）は赤 ⇄ 黄の 2 色、表のセルの true は青 ⇄ 薄い青。 */
function project() {
  const value = structuredClone(sample) as any;
  const screen = value.screens[0];
  screen.objects[6].shape.text = OWN;
  screen.objects[6].shape.boolDisplay = {
    true: {
      text: "故障",
      color: "#dc2626",
      blink: true,
      blinkColor: "#fde047",
    },
    false: { text: "正常", color: "#16a34a" },
    unknownColor: "#d97706",
  };
  screen.objects.push(
    {
      id: RECT,
      order: 60,
      x: 450,
      y: 100,
      width: 120,
      height: 40,
      rotation: 0,
      shape: {
        type: "rectangle",
        paint: {
          fill: {
            enabled: true,
            paint: { type: "solid", color: "#abcdef", alpha: 1 },
          },
          stroke: { color: "#112233", width: 2, alpha: 1 },
        },
        stateColor: { textId: source.id },
      },
    },
    {
      id: PIPE,
      order: 61,
      x: 0,
      y: 0,
      rotation: 0,
      fill: "#83bfcd",
      shape: {
        type: "polyline",
        points: [
          { x: 450, y: 200 },
          { x: 700, y: 200 },
        ],
        strokeWidth: 8,
        arrow: "none",
        stateColor: { textId: source.id },
      },
    },
    {
      id: TABLE,
      order: 62,
      x: 450,
      y: 240,
      width: 200,
      height: 40,
      rotation: 0,
      fill: "#e5e7eb",
      shape: {
        type: "table",
        columns: [1, 1],
        rows: [1],
        cells: [
          [
            { text: "ポンプ" },
            {
              text: "",
              binding: { externalName: "Demo.Number" },
              boolDisplay: {
                true: { text: "起動中", color: "#2563eb", blink: true },
                false: { text: "停止", color: "#64748b" },
                unknownColor: "#d97706",
              },
            },
          ],
        ],
        style: { fontSize: 14, fontWeight: "normal", align: "center" },
        background: "#0f172a",
      },
    },
  );
  return value;
}

function painted(page: Page) {
  const canvas = mainCanvas(page);
  return {
    text: canvas.locator(`[data-object-id="${source.id}"] [data-text-content]`),
    rect: canvas.locator(`[data-object-id="${RECT}"] rect`).first(),
    pipe: canvas.locator(
      `[data-object-id="${PIPE}"] polyline:not([stroke="transparent"])`,
    ),
    cell: canvas
      .locator(`[data-object-id="${TABLE}"] [data-table-text]`)
      .nth(1),
  };
}
const style = (locator: Locator, property: string) =>
  locator.evaluate(
    (node, property) => getComputedStyle(node).getPropertyValue(property),
    property,
  );
/** Stops every blink at `at` ms into the shared 1 s beat (0 = lit, 500 = off). */
const holdBeat = (page: Page, at: number) =>
  page.evaluate((at) => {
    for (const animation of document.getAnimations())
      if (
        animation instanceof CSSAnimation &&
        animation.animationName.includes("blink")
      ) {
        animation.pause();
        animation.currentTime = at;
      }
  }, at);

for (const theme of ["light", "dark"] as const) {
  test(`state blink: lit and off sides, shared beat, unknown steady and stilled marks in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "state-blink.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project())),
    });
    const { text, rect, pipe, cell } = painted(page);
    await sendBit(page, 1, { quality: "good", boolValue: true });
    await expect(rect).toHaveAttribute("data-state-blink", "fill");

    // 編集画面の bool 表示の Text は読取の値でなく元の文言を取得不能の色で出し、
    // 点滅しない（#598 D3 の C）。
    await expect(text).toHaveText(OWN);
    await expect(text).not.toHaveAttribute("data-state-blink", /.*/);
    await expect.poll(() => style(text, "fill")).toBe(UNKNOWN);
    // 編集モードでは点滅を止め、枠の印だけを出す。
    for (const node of [rect, pipe, cell]) {
      await expect(node).toHaveAttribute("data-state-blink", /fill|stroke/);
      await expect.poll(() => style(node, "animation-name")).toBe("none");
      await expect.poll(() => style(node, "outline-style")).toBe("dashed");
    }
    await expect.poll(() => style(rect, "fill")).toBe(RED);
    // 編集画面のミニマップも本体と同じく止める（編集操作の可否とは別の指定）。
    const map = page.locator(".minimap");
    const mapText = map.locator(
      `[data-object-id="${source.id}"] [data-text-content]`,
    );
    const mapRect = map.locator(`[data-object-id="${RECT}"] rect`).first();
    await expect(mapRect).toHaveAttribute("data-state-blink", "fill");
    await expect.poll(() => style(mapRect, "animation-name")).toBe("none");
    await expect(mapText).toHaveText(OWN);
    await expect.poll(() => style(mapText, "fill")).toBe(UNKNOWN);

    // 表示プレビューでは点滅し、すべてが同じ拍（開始時刻 0）に揃う。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await expect(text).toHaveText("故障");
    await expect
      .poll(() =>
        page.evaluate(() =>
          document
            .getAnimations()
            .filter(
              (animation) =>
                animation instanceof CSSAnimation &&
                animation.animationName.startsWith("scada-state-blink"),
            )
            .map((animation) => animation.startTime),
        ),
      )
      .toEqual([0, 0, 0, 0]);
    await expect.poll(() => style(text, "outline-style")).toBe("none");

    await holdBeat(page, 0);
    expect(await style(text, "fill")).toBe(RED);
    expect(await style(rect, "fill")).toBe(RED);
    expect(await style(pipe, "stroke")).toBe(RED);
    expect(await style(cell, "fill")).toBe(BLUE);
    await page.screenshot({
      path: test.info().outputPath(`state-blink-lit-${theme}.png`),
    });

    await holdBeat(page, 500);
    expect(await style(text, "fill")).toBe(YELLOW);
    expect(await style(rect, "fill")).toBe(YELLOW);
    expect(await style(pipe, "stroke")).toBe(YELLOW);
    // 2 つめの色が無ければ薄くする（同じ色相で透明にしない）。
    expect(await style(cell, "fill")).toBe("rgba(37, 99, 235, 0.35)");
    await page.screenshot({
      path: test.info().outputPath(`state-blink-off-${theme}.png`),
    });

    // 取得不能は点滅せず、取得不能の色を点灯で出す。
    await sendBit(page, 2, { quality: "bad" });
    for (const node of [text, rect, pipe, cell])
      await expect(node).not.toHaveAttribute("data-state-blink", /.*/);
    await expect.poll(() => style(text, "fill")).toBe(UNKNOWN);
    await expect.poll(() => style(rect, "fill")).toBe(UNKNOWN);

    // 点滅しない状態（false）も点灯のまま。
    await sendBit(page, 3, { quality: "good", boolValue: false });
    await expect(text).toHaveText("正常");
    await expect(text).not.toHaveAttribute("data-state-blink", /.*/);

    // 動きを減らす設定では止めて枠の印で示す。
    await sendBit(page, 4, { quality: "good", boolValue: true });
    await expect.poll(() => style(text, "animation-name")).not.toBe("none");
    await page.emulateMedia({ reducedMotion: "reduce" });
    for (const node of [text, rect, pipe, cell]) {
      await expect.poll(() => style(node, "animation-name")).toBe("none");
      await expect.poll(() => style(node, "outline-style")).toBe("dashed");
    }
    await expect.poll(() => style(text, "fill")).toBe(RED);
    // 印刷は点灯側で止め、印も出さない。
    await page.emulateMedia({ reducedMotion: "no-preference", media: "print" });
    await expect.poll(() => style(text, "animation-name")).toBe("none");
    await expect.poll(() => style(text, "outline-style")).toBe("none");
    await expect.poll(() => style(text, "fill")).toBe(RED);
  });
}

// 先に警報の小札が点滅し、遅れて状態が点滅し始めても、同じフレームで両方が点灯側／消灯側になる
// （端末で 1 拍。alarm-badge.md・bool-text-colors.md）。
const ALARM = alarmSample.alarms.definitions[0];
const BADGE = "0199f600-0000-7000-8000-000000000d04";
test("a badge that started blinking earlier and a later state blink share one beat", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await fixtureEntry(page, true);
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const value = project();
  value.alarms = { definitions: [ALARM], blinkUnacked: true };
  value.screens[0].objects.push({
    id: BADGE,
    order: 63,
    x: 450,
    y: 300,
    width: 48,
    height: 24,
    rotation: 0,
    shape: {
      type: "alarmBadge",
      alarmId: ALARM.id,
      limit: "hh",
      text: "HH",
      style: { fontSize: 12, fontWeight: "bold" },
    },
  });
  await openProject(page, {
    name: "state-blink-badge.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(value)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  const projectId = value.manifest.projectId;
  const hh = `${ALARM.id}:hh`;
  await page.evaluate(
    (snapshot) => (window as any).__bantoAlarmMock.setSnapshot(snapshot),
    {
      monitored: { projectId },
      applied: {
        projectId,
        projectRevision: 1,
        appliedAtMs: 1,
        displays: {
          [hh]: {
            name: ALARM.name,
            message: "温度 異常高",
            severity: "high",
            limitLabel: "HH",
          },
        },
      },
      engine: {
        session: { id: "session-1", generation: 1 },
        seq: 1,
        unavailable: null,
        conditions: {
          [hh]: {
            active: true,
            occurrence: "occ-1",
            recurrence: 0,
            acked: false,
            timer: null,
            unavailable: null,
            reportedUnavailable: null,
            orderKey: null,
            occurredAtMs: null,
            observation: null,
          },
        },
      },
      status: "running",
      pendingConditionChanges: false,
      pendingDisplayChanges: false,
      pendingUnknown: false,
      historyWriteFailure: null,
      rereadFailure: null,
    },
  );
  const badge = mainCanvas(page).getByRole("img", { name: /^警報の小札 / });
  await expect.poll(() => style(badge, "animation-name")).toContain("blink");
  const started = () =>
    page.evaluate(() =>
      document
        .getAnimations()
        .filter(
          (animation) =>
            animation instanceof CSSAnimation &&
            animation.animationName.includes("blink"),
        )
        .map((animation) => ({
          name: (animation as CSSAnimation).animationName,
          start: animation.startTime,
        })),
    );
  const badgeStarted = await page.evaluate(() => document.timeline.currentTime);

  // 小札の点滅の途中（半拍ずらした時刻）で、状態の点滅を始める。
  await page.waitForTimeout(1250);
  await sendBit(page, 1, { quality: "good", boolValue: true });
  const { text } = painted(page);
  await expect(text).toHaveAttribute("data-state-blink", "fill");
  await expect
    .poll(async () => (await started()).map((item) => item.start))
    .toEqual([0, 0, 0, 0, 0]);
  const stateStarted = await page.evaluate(() => document.timeline.currentTime);
  expect(Number(stateStarted) - Number(badgeStarted)).toBeGreaterThan(1000);

  // 同じフレームで止め、両方の側が一致することを確かめる。半拍進めて反対の側でも確かめる。
  const pauseAll = (shift: number) =>
    page.evaluate((shift) => {
      for (const animation of document.getAnimations())
        if (
          animation instanceof CSSAnimation &&
          animation.animationName.includes("blink")
        ) {
          animation.pause();
          animation.currentTime = Number(animation.currentTime) + shift;
        }
    }, shift);
  const sides = async () => ({
    badge: (await style(badge, "opacity")) === "1" ? "lit" : "off",
    state: (await style(text, "fill")) === RED ? "lit" : "off",
  });
  await pauseAll(0);
  const first = await sides();
  expect(first.state).toBe(first.badge);
  await pauseAll(500);
  const second = await sides();
  expect(second.state).toBe(second.badge);
  expect(second.state).not.toBe(first.state);
});
