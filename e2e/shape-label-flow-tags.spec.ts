import { test, expect, type Locator, type Page } from "@playwright/test";
import sample from "../examples/shape-label-flow.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, fileCommand, mainCanvas } from "./helpers/designer";
import { fixtureEntry } from "./helpers/read-harness";

// #343 B4: フロー図のサンプルの工程の箱 10 個と矢印 1 本は bit のタグを持つ。配色元の Text を
// 置かずに、今の工程の箱だけが塗りを変え、点滅を指定した箱は表示プレビューで点滅する。
const objects = sample.screens[0].objects;
type Bound = { binding: { externalName: string } };
const tagOf = (o: (typeof objects)[number]) =>
  (o.shape as unknown as Partial<Bound>).binding?.externalName;
const boxes = objects.filter(
  (o) => o.shape.type === "rectangle" && tagOf(o) !== undefined,
);
const line = objects.find((o) => o.shape.type === "polyline" && tagOf(o))!;
const current = boxes.find((o) => tagOf(o) === "PLC01.Step.Ignition")!;
// #598 S5: 「バーナ 点火」の箱の文字は、塗りと別の状態のタグで文言と色が替わる。
const BURNER = "PLC01.Burner.Status";
const GREEN = "rgb(22, 163, 74)";
const PALE_BLUE = "rgb(219, 234, 254)";
const SLATE = "rgb(71, 85, 105)";
const AMBER = "rgb(217, 119, 6)";
// 文字の取得不能の色。塗りの取得不能の橙と違う色で、理由の文字が塗りに溶けない。
const LABEL_UNKNOWN = "#111827";

/**
 * 工程のタグを 1 つだけ真、ほかを偽にし、条件のタグ（矢印）を `condition`、バーナの状態の
 * タグを `burner`（null は取得不能）にした読取を届ける（Project の版は 1 のまま）。
 * `stepBad` なら今の工程のタグ（`step`）を取得不能にする。
 */
async function sendStep(
  page: Page,
  sequence: number,
  step: string | null,
  condition: boolean,
  burner: number | null = 1,
  stepBad = false,
) {
  const update = structuredClone(
    fixtures.find((fixture) => fixture.name === "good")!.update,
  ) as any;
  update.sequence = sequence;
  update.text.projectId = sample.manifest.projectId;
  update.slots.projectId = sample.manifest.projectId;
  update.slots.slots = [];
  const provenance = update.text.provenance["Demo.Number"];
  update.text.readings = {};
  update.text.provenance = {};
  for (const name of [...boxes.map(tagOf), tagOf(line)] as string[]) {
    update.text.readings[name] =
      stepBad && name === step
        ? { state: "resolved", quality: "bad", numericValue: null }
        : {
            state: "resolved",
            quality: "good",
            numericValue: null,
            boolValue: name === tagOf(line) ? condition : name === step,
          };
    update.text.provenance[name] = provenance;
  }
  update.text.readings[BURNER] =
    burner === null
      ? { state: "resolved", quality: "bad", numericValue: null }
      : { state: "resolved", quality: "good", numericValue: burner };
  update.text.provenance[BURNER] = provenance;
  expect(
    await page.evaluate(
      (update) => (window as any).__readHarness.delivery.receive(update),
      update,
    ),
  ).toBe(true);
}

const fillOf = (page: Page, id: string) =>
  mainCanvas(page).locator(`[data-object-id="${id}"] rect`).first();
const labelOf = (page: Page) =>
  mainCanvas(page)
    .locator(
      `[data-object-id="${current.id}"] [data-shape-label] [data-text-content]`,
    )
    .first();
const style = (locator: Locator, property: string) =>
  locator.evaluate(
    (node, property) => getComputedStyle(node).getPropertyValue(property),
    property,
  );

test("the flow sample binds ten process boxes and one arrow to bit tags", () => {
  expect(boxes).toHaveLength(10);
  expect(new Set(boxes.map(tagOf)).size).toBe(10);
  expect(
    objects.filter((o) => o.shape.type === "polyline" && tagOf(o)),
  ).toHaveLength(1);
  expect(
    (current.shape as unknown as { boolColor: { true: { blink?: boolean } } })
      .boolColor.true.blink,
  ).toBe(true);
  const label = (
    current.shape as unknown as {
      label: { binding?: { externalName: string }; stateDisplay?: unknown };
    }
  ).label;
  expect(label.binding?.externalName).toBe(BURNER);
  expect(label.stateDisplay).toBeDefined();
});

for (const theme of ["light", "dark"] as const)
  test(`only the current step box of the flow sample changes color by its tag, and the burner box's words follow their state tag in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await fileCommand(page, "フロー図のサンプルを開く");
    const canvas = mainCanvas(page);
    await expect(canvas.locator("[data-object-id]")).toHaveCount(
      objects.length,
    );

    // 読取が届く前は、どの箱も取得不能の色と破線の印。
    for (const box of boxes)
      await expect.poll(() => style(fillOf(page, box.id), "fill")).toBe(AMBER);
    await expect(canvas.locator("[data-bool-color-unknown]")).toHaveCount(
      boxes.length + 1,
    );

    // 今の工程（バーナ 点火）だけ真: その箱だけ緑、ほかは元の淡い青。風量の条件の矢印も緑。
    await sendStep(page, 1, "PLC01.Step.Ignition", true);
    for (const box of boxes)
      await expect
        .poll(() => style(fillOf(page, box.id), "fill"))
        .toBe(box.id === current.id ? GREEN : PALE_BLUE);
    const stroke = canvas
      .locator(
        `[data-object-id="${line.id}"] polyline:not([stroke="transparent"])`,
      )
      .first();
    await expect.poll(() => style(stroke, "stroke")).toBe(GREEN);
    await expect(canvas.locator("[data-bool-color-unknown]")).toHaveCount(0);
    // 編集画面の文字は元の文言を取得不能の色で出す（state-text.md の D3 の C）。
    const label = labelOf(page);
    await expect(label).toHaveText("バーナ 点火");
    await expect(label).toHaveAttribute("fill", LABEL_UNKNOWN);
    // 編集画面では点滅を止め、表示プレビューで点滅する。
    const currentFill = fillOf(page, current.id);
    await expect(currentFill).toHaveAttribute("data-state-blink", "fill");
    await expect.poll(() => style(currentFill, "animation-name")).toBe("none");
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await expect
      .poll(() => style(currentFill, "animation-name"))
      .not.toBe("none");
    // 表示プレビューの文字はバーナの状態の行: 運転中 → 異常（点滅）→ 取得不能 → 停止。
    await expect(label).toHaveText("バーナ 運転中");
    await expect(label).toHaveAttribute("fill", "#052e16");
    await page.screenshot({
      path: test.info().outputPath(`shape-label-flow-tags-${theme}.png`),
    });
    await sendStep(page, 2, "PLC01.Step.Ignition", true, 2);
    await expect(label).toHaveText("バーナ 異常");
    await expect(label).toHaveAttribute("fill", "#450a0a");
    await expect(label).toHaveAttribute("data-state-blink", "fill");
    await sendStep(page, 3, "PLC01.Step.Ignition", true, null);
    await expect(label).toHaveText("-- · 不良");
    await expect(label).toHaveAttribute("fill", LABEL_UNKNOWN);
    await expect(label).not.toHaveAttribute("data-state-blink", /.*/);
    // 文字のタグだけ取得不能でも、塗りは自分の bit のまま。
    await expect(currentFill).toHaveAttribute("data-state-blink", "fill");
    await expect
      .poll(() => style(currentFill, "fill"))
      .toMatch(/^rgba?\(22, 163, 74(?:, 0\.35)?\)$/);
    // 塗りも文字も取得不能: 塗りは橙、文字は理由を別の色で出す（橙に溶けない）。
    await sendStep(page, 4, "PLC01.Step.Ignition", true, null, true);
    await expect.poll(() => style(currentFill, "fill")).toBe(AMBER);
    await expect(label).toHaveText("-- · 不良");
    await expect(label).toHaveAttribute("fill", LABEL_UNKNOWN);
    await sendStep(page, 5, "PLC01.Step.Ignition", true, 0);
    await expect(label).toHaveText("バーナ 停止");
    await expect(label).toHaveAttribute("fill", "#0f172a");

    // 工程が進むと、緑の箱が次へ移る。
    await sendStep(page, 6, "PLC01.Step.HeatUp", true);
    const next = boxes.find((o) => tagOf(o) === "PLC01.Step.HeatUp")!;
    await expect.poll(() => style(fillOf(page, next.id), "fill")).toBe(GREEN);
    await expect.poll(() => style(currentFill, "fill")).toBe(PALE_BLUE);
    // 条件だけが外れると、工程の箱はそのままで矢印だけ元の色へ戻る（工程と条件は別のタグ）。
    await sendStep(page, 7, "PLC01.Step.HeatUp", false);
    await expect.poll(() => style(stroke, "stroke")).toBe(SLATE);
    await expect.poll(() => style(fillOf(page, next.id), "fill")).toBe(GREEN);
    // 工程がすべて偽なら、箱はすべて元の色。条件は真に戻せば矢印だけ緑になる。
    await sendStep(page, 8, null, true);
    await expect.poll(() => style(stroke, "stroke")).toBe(GREEN);
    for (const box of boxes)
      await expect
        .poll(() => style(fillOf(page, box.id), "fill"))
        .toBe(PALE_BLUE);
  });
