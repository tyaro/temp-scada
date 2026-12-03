import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 図形・線が bit のタグで色を替える（#343 B2）。仕様: docs/design/graphics/shape-bit-color.md。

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

const RECT = "0199f600-0000-7000-8000-000000000e01";
const PIPE = "0199f600-0000-7000-8000-000000000e02";
const BRANCH = "0199f600-0000-7000-8000-000000000e03";
const GREEN = "rgb(22, 163, 74)";
const GRAY = "rgb(100, 116, 139)";
const AMBER = "rgb(217, 119, 6)";
const FILL_RED = "rgb(220, 38, 38)";

const boolColor = {
  true: { color: "#16a34a", blink: true, blinkColor: "#dc2626" },
  false: { color: "#64748b" },
  unknownColor: "#d97706",
};

/** 矩形と矢印つきの Polyline（途中に別の線が T 字で付き、分岐の点が出る）。 */
function project() {
  const value = structuredClone(sample) as any;
  value.screens[0].objects.push(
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
            paint: { type: "solid", color: "#abcdef", alpha: 0.8 },
          },
          stroke: { color: "#112233", width: 2, alpha: 1 },
        },
        binding: { externalName: "Demo.Number" },
        boolColor,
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
        arrow: "end",
        binding: { externalName: "Demo.Number" },
        boolColor,
      },
    },
    {
      id: BRANCH,
      order: 62,
      x: 0,
      y: 0,
      rotation: 0,
      fill: "#83bfcd",
      shape: {
        type: "polyline",
        points: [
          { x: 575, y: 200 },
          { x: 575, y: 300 },
        ],
        strokeWidth: 8,
        arrow: "none",
      },
    },
  );
  return value;
}

function painted(page: Page) {
  const canvas = mainCanvas(page);
  const rectGroup = canvas.locator(`[data-object-id="${RECT}"]`);
  const pipeGroup = canvas.locator(`[data-object-id="${PIPE}"]`);
  return {
    rect: rectGroup.locator("rect").first(),
    rectMark: rectGroup.locator("[data-bool-color-unknown]"),
    rectGroup,
    pipe: pipeGroup.locator('polyline:not([stroke="transparent"])'),
    arrow: pipeGroup.locator("polygon"),
    dot: canvas.locator(`[data-line-junction="${BRANCH}"]`),
    dotAll: canvas.locator("[data-line-junction]"),
  };
}
const style = (locator: Locator, property: string) =>
  locator.evaluate(
    (node, property) => getComputedStyle(node).getPropertyValue(property),
    property,
  );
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
  test(`shape bit color: fill, line, mark and blink follow the bit in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "shape-bit-color.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project())),
    });
    const { rect, rectMark, rectGroup, pipe, arrow, dot, dotAll } =
      painted(page);

    // 読取の無い編集画面は取得不能の色・実の印・止まった点滅の印なし。
    await expect.poll(() => style(rect, "fill")).toBe(AMBER);
    await expect(rectMark).toHaveCount(1);
    await expect(rectMark).toHaveAttribute("stroke-dasharray", "6 4");
    await expect(rectMark).toHaveAttribute("stroke-width", "2");
    await expect(rect).not.toHaveAttribute("data-state-blink", /.*/);
    // α・opacity・枠線は保つ。
    await expect(rect).toHaveAttribute("fill-opacity", "0.8");
    await expect(rect).toHaveAttribute("stroke", "#112233");

    // true（Good）: 編集画面では点滅を止めて枠の印を出す。
    await sendBit(page, 1, { quality: "good", boolValue: true });
    await expect.poll(() => style(rect, "fill")).toBe(GREEN);
    await expect(rectMark).toHaveCount(0);
    for (const node of [rect, pipe, arrow]) {
      await expect(node).toHaveAttribute("data-state-blink", /fill|stroke/);
      await expect.poll(() => style(node, "animation-name")).toBe("none");
      await expect.poll(() => style(node, "outline-style")).toBe("dashed");
    }
    await expect(dot).toHaveCount(1);
    await expect.poll(() => style(dot, "fill")).toBe(GREEN);

    // 表示プレビュー: 点滅し、点灯側・消灯側の色（blinkColor）になる。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await expect(rect).toHaveAttribute("data-state-blink", "fill");
    await expect.poll(() => style(rect, "animation-name")).not.toBe("none");
    await holdBeat(page, 0);
    expect(await style(rect, "fill")).toBe(GREEN);
    expect(await style(pipe, "stroke")).toBe(GREEN);
    expect(await style(arrow.first(), "fill")).toBe(GREEN);
    expect(await style(dot, "fill")).toBe(GREEN);
    await holdBeat(page, 500);
    expect(await style(rect, "fill")).toBe(FILL_RED);
    expect(await style(pipe, "stroke")).toBe(FILL_RED);
    expect(await style(dot, "fill")).toBe(FILL_RED);
    await page.screenshot({
      path: test.info().outputPath(`shape-bit-color-true-${theme}.png`),
    });

    // false: 点滅せず、印も無い。
    await sendBit(page, 2, { quality: "good", boolValue: false });
    await expect.poll(() => style(rect, "fill")).toBe(GRAY);
    await expect.poll(() => style(pipe, "stroke")).toBe(GRAY);
    await expect(rect).not.toHaveAttribute("data-state-blink", /.*/);
    await expect(pipe).not.toHaveAttribute("data-state-blink", /.*/);
    await expect(rectMark).toHaveCount(0);
    await expect(pipe).not.toHaveAttribute("data-bool-color-unknown", /.*/);
    await expect(dot).toHaveCount(1);
    await expect.poll(() => style(dot, "fill")).toBe(GRAY);

    // Bad: 取得不能の色・点滅なし・面は外周の破線の印、線は破線（矢印は実線）。
    await sendBit(page, 3, { quality: "bad" });
    await expect.poll(() => style(rect, "fill")).toBe(AMBER);
    await expect.poll(() => style(pipe, "stroke")).toBe(AMBER);
    await expect.poll(() => style(dot, "fill")).toBe(AMBER);
    await expect(rect).not.toHaveAttribute("data-state-blink", /.*/);
    await expect(rectMark).toHaveCount(1);
    await expect(rectMark).toHaveAttribute("stroke-dasharray", "6 4");
    await expect(rectMark).toHaveAttribute("stroke", "#0f172a");
    await expect(pipe).toHaveAttribute("data-bool-color-unknown", "");
    await expect(pipe).toHaveAttribute("stroke-dasharray", "6 4");
    // 丸い端だと太い線で隙間が埋まるので、破線の間は端を切る。
    await expect(pipe).toHaveAttribute("stroke-linecap", "butt");
    await expect(arrow).not.toHaveAttribute("stroke-dasharray", /.*/);
    await expect(arrow.first()).toHaveAttribute("fill", "#d97706");
    // 配管の中点（575, 200）は枝の分岐の点と重なる。印は分岐の点より後（上）に描く。
    const pipeBadge = mainCanvas(page).locator(
      `[data-bool-color-badge-for="${PIPE}"] [data-bool-color-unknown-badge]`,
    );
    await expect(pipeBadge).toHaveCount(1);
    expect(
      await dot.evaluate(
        (node, badge) =>
          (node.compareDocumentPosition(badge as Node) &
            Node.DOCUMENT_POSITION_FOLLOWING) !==
          0,
        await pipeBadge.elementHandle(),
      ),
    ).toBe(true);
    // 取得不能の理由は当たり判定側の <title> に出る。
    await expect(rectGroup.locator("> title")).toContainText("取得不能");
    // 枝の線の色は変わらない。
    await expect(
      mainCanvas(page).locator(`[data-object-id="${BRANCH}"] polyline`).first(),
    ).toHaveAttribute("stroke", "#83bfcd");
    await page.screenshot({
      path: test.info().outputPath(`shape-bit-color-unknown-${theme}.png`),
    });

    // false へ戻ると印は消える。
    await sendBit(page, 4, { quality: "good", boolValue: false });
    await expect.poll(() => style(rect, "fill")).toBe(GRAY);
    await expect(rectMark).toHaveCount(0);
    await expect(pipe).not.toHaveAttribute("data-bool-color-unknown", /.*/);
    await expect(pipe).toHaveAttribute("stroke-linecap", "round");
    await expect(dotAll).toHaveCount(1);
  });
}

const SHORT_SOLID = "0199f600-0000-7000-8000-000000000e04";
const SHORT_DASHED = "0199f600-0000-7000-8000-000000000e05";
const FAINT = "0199f600-0000-7000-8000-000000000e06";

/** 長さ 5・幅 2 の短い実線と、元から破線の短い線。破線に変えても形が変わらない。 */
function shortLinesProject() {
  const value = structuredClone(sample) as any;
  const line = (id: string, order: number, x: number, extra: object) => ({
    id,
    order,
    x: 0,
    y: 0,
    rotation: 0,
    fill: "#83bfcd",
    shape: {
      type: "polyline",
      points: [
        { x, y: 400 },
        { x: x + 5, y: 400 },
      ],
      strokeWidth: 2,
      arrow: "none",
      ...extra,
      binding: { externalName: "Demo.Number" },
      boolColor,
    },
  });
  value.screens[0].objects.push(
    line(SHORT_SOLID, 63, 450, {}),
    line(SHORT_DASHED, 64, 500, { lineStyle: "dashed" }),
    // 薄く設定した線。線の不透明度は印に掛からない。
    { ...line(FAINT, 65, 550, {}), opacity: 0.1 },
  );
  return value;
}

for (const theme of ["light", "dark"] as const) {
  test(`shape bit color: short and dashed lines show the "!" badge only while unavailable in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "shape-bit-color-short.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(shortLinesProject())),
    });
    const badges = [SHORT_SOLID, SHORT_DASHED, FAINT].map((id) =>
      mainCanvas(page).locator(
        `[data-bool-color-badge-for="${id}"] [data-bool-color-unknown-badge]`,
      ),
    );
    // 色や <title> を見ずに、印の有無だけで見分ける。
    await sendBit(page, 1, { quality: "good", boolValue: false });
    for (const badge of badges) await expect(badge).toHaveCount(0);
    await sendBit(page, 2, { quality: "bad" });
    for (const badge of badges) {
      await expect(badge).toHaveCount(1);
      await expect(badge.locator("text")).toHaveText("!");
      // 印は線より大きく、線の長さ（5）に収まらない。
      const box = await badge.boundingBox();
      expect(box!.width).toBeGreaterThan(5);
      // 印と祖先に配置の不透明度が掛からない。
      expect(
        await badge.evaluate((node) => {
          let opacity = 1;
          for (let el: Element | null = node; el; el = el.parentElement)
            opacity *= Number(getComputedStyle(el).opacity);
          return opacity;
        }),
      ).toBe(1);
    }
    // 薄い線そのものは不透明度を保つ。
    await expect(
      mainCanvas(page).locator(`[data-object-id="${FAINT}"] > g`).first(),
    ).toHaveAttribute("opacity", "0.1");
    await sendBit(page, 3, { quality: "good", boolValue: false });
    for (const badge of badges) await expect(badge).toHaveCount(0);
  });
}
