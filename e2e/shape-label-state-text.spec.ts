import { test, expect, type Locator, type Page } from "@playwright/test";
import { readFile } from "node:fs/promises";
import sample from "../examples/shape-label-flow.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import { chooseTheme, fileCommand, mainCanvas } from "./helpers/designer";
import { openProject } from "./helpers/project-files";
import { fixtureEntry } from "./helpers/read-harness";
import { holdBeat } from "./helpers/state-blink";

// 図形の中の文字の状態表示（#598 S3）。仕様: docs/design/graphics/state-text.md
// フロー図のサンプルの工程の箱「バーナ 点火」の文字に、塗り（#343 の bit）と別の状態のタグを
// Project の JSON で入れ、塗りと文字が別々に動くことを確かめる。Inspector の欄は S4。

const FILL = "PLC01.Step.Ignition";
const STATUS = "PLC01.Step.IgnitionStatus";
const OWN = "バーナ 点火";
const UNKNOWN = "#d97706";
const GREEN = "rgb(22, 163, 74)";
const PALE_BLUE = "rgb(219, 234, 254)";
const box = sample.screens[0].objects.find(
  (o) =>
    (o.shape as unknown as { binding?: { externalName: string } }).binding
      ?.externalName === FILL,
)!;

function project(labelTag = STATUS) {
  const value = structuredClone(sample) as any;
  const shape = value.screens[0].objects.find(
    (o: any) => o.id === box.id,
  ).shape;
  shape.label.binding = { externalName: labelTag };
  shape.label.stateDisplay = {
    source: "value",
    rows: [
      { match: 0, text: "停止", color: "#64748b" },
      { match: 1, text: "運転中", color: "#15803d" },
      {
        match: 2,
        text: "異常",
        color: "#dc2626",
        blink: true,
        blinkColor: "#fde047",
      },
    ],
    otherwise: { text: "不明", color: "#9333ea" },
    unknownColor: UNKNOWN,
  };
  return value;
}

type Reading =
  | { quality: "good"; boolValue: boolean }
  | { quality: "good"; numericValue: number }
  | { quality: "bad" };

/** 塗りの bit のタグと文字の状態のタグの読取を届ける（Project の版は 1 のまま）。 */
async function send(
  page: Page,
  sequence: number,
  fill: Reading,
  status: Reading,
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
  // 読取は購読するタグのすべてを届ける。ほかの工程の箱と矢印は偽。
  const others = sample.screens[0].objects
    .map(
      (o) =>
        (o.shape as unknown as { binding?: { externalName: string } }).binding
          ?.externalName,
    )
    .filter((name): name is string => !!name && name !== FILL);
  for (const [name, reading] of [
    ...others.map(
      (name) => [name, { quality: "good", boolValue: false }] as const,
    ),
    [FILL, fill],
    [STATUS, status],
  ] as const) {
    update.text.readings[name] = {
      state: "resolved",
      numericValue: null,
      ...reading,
    };
    update.text.provenance[name] = provenance;
  }
  expect(
    await page.evaluate(
      (update) => (window as any).__readHarness.delivery.receive(update),
      update,
    ),
  ).toBe(true);
}

const labelOf = (root: Locator) =>
  root
    .locator(
      `[data-object-id="${box.id}"] [data-shape-label] [data-text-content]`,
    )
    .first();
const fillOf = (root: Locator) =>
  root.locator(`[data-object-id="${box.id}"] rect`).first();
const titleOf = (root: Locator) =>
  root.locator(`[data-object-id="${box.id}"] > title`);
const computed = (locator: Locator, property: string) =>
  locator.evaluate(
    (node, property) => getComputedStyle(node).getPropertyValue(property),
    property,
  );

async function expectLabel(
  label: Locator,
  words: string,
  fill: string,
  blink = false,
) {
  await expect(label).toHaveText(words);
  await expect(label).toHaveAttribute("fill", fill);
  if (blink) await expect(label).toHaveAttribute("data-state-blink", "fill");
  else await expect(label).not.toHaveAttribute("data-state-blink", /.*/);
}

for (const theme of ["light", "dark"] as const)
  test(`a process box's words follow their own state tag while the fill follows its bit in ${theme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await fixtureEntry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await openProject(page, {
      name: "shape-label-state-text.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project())),
    });
    const canvas = mainCanvas(page);
    await send(
      page,
      1,
      { quality: "good", boolValue: true },
      { quality: "good", numericValue: 2 },
    );

    // 編集画面（本体・ミニマップ）は元の文言を取得不能の色で、点滅しない（D3 の C）。塗りは #343 のまま動く。
    await expectLabel(labelOf(canvas), OWN, UNKNOWN);
    await expectLabel(labelOf(page.locator(".minimap")), OWN, UNKNOWN);
    await expect.poll(() => computed(fillOf(canvas), "fill")).toBe(GREEN);

    // 表示プレビューは状態の行の文言と色。0 → 1 → 2 → Bad → 0。
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    const label = labelOf(canvas);
    await expectLabel(label, "異常", "#dc2626", true);
    await send(
      page,
      2,
      { quality: "good", boolValue: true },
      { quality: "good", numericValue: 0 },
    );
    await expectLabel(label, "停止", "#64748b");
    await send(
      page,
      3,
      { quality: "good", boolValue: false },
      { quality: "good", numericValue: 1 },
    );
    await expectLabel(label, "運転中", "#15803d");
    // 塗りは別のタグで、文字と独立に替わる。
    await expect.poll(() => computed(fillOf(canvas), "fill")).toBe(PALE_BLUE);
    await send(
      page,
      4,
      { quality: "good", boolValue: true },
      { quality: "good", numericValue: 2 },
    );
    await expectLabel(label, "異常", "#dc2626", true);
    // 表示プレビューでは塗りも点滅するので、点灯側で止めてから色を読む。
    await expect(fillOf(canvas)).toHaveAttribute("data-state-blink", "fill");
    await holdBeat(page, 0);
    expect(await computed(fillOf(canvas), "fill")).toBe(GREEN);
    await page.screenshot({
      path: test.info().outputPath(`shape-label-state-preview-${theme}.png`),
    });
    // 文字のタグだけ取得不能: 理由の文字と取得不能の色、点滅しない。<title> に理由。
    await send(
      page,
      5,
      { quality: "good", boolValue: true },
      { quality: "bad" },
    );
    await expectLabel(label, "-- · 不良", UNKNOWN);
    await expect(titleOf(canvas)).toHaveText(/取得不能: -- · 不良$/);
    // 塗りと文字の両方が取得不能なら、<title> に 2 行で並べる。
    await send(page, 6, { quality: "bad" }, { quality: "bad" });
    await expect(titleOf(canvas)).toHaveText(
      /取得不能（塗り）: -- · 不良\n取得不能（文字）: -- · 不良$/,
    );
    await send(
      page,
      7,
      { quality: "good", boolValue: false },
      { quality: "good", numericValue: 0 },
    );
    await expectLabel(label, "停止", "#64748b");
    await expect(titleOf(canvas)).not.toHaveText(/取得不能/);

    // 運転表示も同じ見え方。
    await page.getByRole("button", { name: "運転表示", exact: true }).click();
    const runtime = labelOf(page.getByRole("region", { name: "運転表示" }));
    await expectLabel(runtime, "停止", "#64748b");
    await send(
      page,
      8,
      { quality: "good", boolValue: false },
      { quality: "good", numericValue: 2 },
    );
    await expectLabel(runtime, "異常", "#dc2626", true);
    await page.screenshot({
      path: test.info().outputPath(`shape-label-state-runtime-${theme}.png`),
    });
  });

test("the reference list shows the fill and the words of one box, and the bulk replacement renames both", async ({
  page,
}) => {
  const TO = "PLC02.Step.Ignition";
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
  // 塗りと文字を同じタグにする。
  await openProject(page, {
    name: "shape-label-state-text-references.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project(FILL))),
  });
  await page.locator(".references-toggle").click();
  const panel = page.getByRole("region", {
    name: "Project のタグ参照",
    exact: true,
  });
  await expect(
    panel.locator(`[data-tag-reference="${FILL}"] .usages button`),
  ).toHaveText([/工程 バーナ 点火 · 塗り$/, /工程 バーナ 点火 · 文字$/]);
  await page
    .getByRole("button", { name: `${FILL} を一括置換`, exact: true })
    .click();
  const replace = page.getByRole("form", { name: "タグ参照名の一括置換" });
  await replace.getByLabel("置換先", { exact: true }).fill(TO);
  await replace
    .getByRole("button", { name: "差分を確認", exact: true })
    .click();
  await expect(replace.getByRole("status")).toHaveText(/対象 1 配置/);
  await replace
    .getByRole("button", { name: "全1配置を置換", exact: true })
    .click();
  await expect(replace).toHaveCount(0);
  await expect(
    panel.locator(`[data-tag-reference="${TO}"] .usages button`),
  ).toHaveCount(2);
  await expect(panel.locator(`[data-tag-reference="${FILL}"]`)).toHaveCount(0);

  const downloading = page.waitForEvent("download");
  await fileCommand(page, "Project を保存");
  const saved = JSON.parse(
    await readFile((await (await downloading).path())!, "utf8"),
  );
  const shape = saved.screens[0].objects.find(
    (o: any) => o.id === box.id,
  ).shape;
  expect(shape.binding).toEqual({ externalName: TO });
  expect(shape.label.binding).toEqual({ externalName: TO });
  expect(shape.label.stateDisplay.rows).toHaveLength(3);
});
