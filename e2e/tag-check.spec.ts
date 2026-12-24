import { test, expect } from "@playwright/test";
import sample from "../examples/screen-template.project.json" with { type: "json" };
import { entry, publish } from "./helpers/catalog-harness";
import { chooseTheme } from "./helpers/designer";
import { openProject } from "./helpers/project-files";

// 画面のタグと Hub のタグ一覧との照合（#536 T3）。

// 部品を 1 つだけ選べるよう、グループを外す。
const project = structuredClone(sample) as any;
const template = project.screens[1];
template.groups = [];
const tag = (externalName: string, dataType: string) => ({
  externalName,
  connection: "LINE1",
  group: "AN",
  name: externalName,
  dataType,
  unit: null,
  enabled: true,
  writable: false,
});
const view = (tags: object[]) => ({
  projectId: "",
  projectRevision: 1,
  catalogRevision: 1,
  runId: null,
  collectionMode: "configured",
  tags,
});

for (const theme of ["light", "dark"] as const)
  test(`a missing tag leads to the page and part that reads it (${theme})`, async ({
    page,
  }, testInfo) => {
    await page.setViewportSize({ width: 1600, height: 1000 });
    await entry(page);
    await page.goto("/");
    await chooseTheme(page, theme);
    await openProject(page, {
      name: "screen-template.json",
      mimeType: "application/json",
      buffer: Buffer.from(JSON.stringify(project)),
    });
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await page.locator(".references-toggle").click();
    const check = page.getByRole("region", { name: "Hub のタグ一覧との照合" });
    // 一覧が無い間は照合しない。
    await expect(check).toContainText("一覧を取得すると");
    await expect(check.locator("[data-tag-problem]")).toHaveCount(0);

    // 2 号機の値が無く、3 号機の値は bit。
    const good = [1, 2, 3].map((n) => tag(`LINE1.AN${n}.RUN`, "bit"));
    expect(
      await publish(
        page,
        view([...good, tag("LINE1.AN1.PV", "f64"), tag("LINE1.AN3.PV", "bit")]),
      ),
    ).toBe(true);
    await expect(check.locator("[data-tag-check-summary]")).toHaveText(
      "Hub のタグ一覧と照合: 6 件中、一覧に無い 1 件・型が合わない 1 件",
    );
    const missing = check.locator('[data-tag-problem="LINE1.AN2.PV"]');
    await expect(missing).toContainText("一覧に無い");
    await expect(
      check.locator('[data-tag-problem="LINE1.AN3.PV"]'),
    ).toContainText("型が合わない");
    await page.screenshot({ path: testInfo.outputPath("check.png") });

    // 使用箇所を押すと、その行を表示して、ひな形の部品を選ぶ。
    await missing
      .getByRole("button", { name: /^分析装置 2号機 の Text \d+ を開く$/ })
      .click();
    await expect(page.getByLabel("表示する行")).toHaveValue(
      template.template.instances[1].id,
    );
    await expect(
      page.getByLabel("表示タグ（外部名）", { exact: true }),
    ).toHaveValue("{prefix}.PV");
    await page.screenshot({ path: testInfo.outputPath("opened.png") });
  });

test("every problem can be reached and opened when there are many (#671 review)", async ({
  page,
}) => {
  const many = structuredClone(project);
  const screen = many.screens[1];
  screen.template.instances = Array.from({ length: 99 }, (_, index) => ({
    id:
      screen.template.instances[index]?.id ??
      `019c0536-0000-7000-8000-${(0x200 + index).toString(16).padStart(12, "0")}`,
    values: { name: `${index + 1}号機`, prefix: `L.A${index + 1}` },
  }));
  // 展開後の画面は 100 枚まで。どのページも同じ名前を読む部品を 2 つ足す。
  const text = screen.objects.find(
    (object: any) => object.shape.binding?.externalName === "{prefix}.PV",
  );
  ["PV", "SP"].forEach((name, index) =>
    screen.objects.push({
      ...structuredClone(text),
      id: `019c0536-0000-7000-8000-0000000000e${index + 1}`,
      name: `共通の${name}`,
      order: 90 + index,
      y: text.y + 150 + 50 * index,
      shape: { ...text.shape, binding: { externalName: `COMMON.${name}` } },
    }),
  );
  await page.setViewportSize({ width: 1600, height: 1000 });
  await entry(page);
  await page.goto("/");
  await openProject(page, {
    name: "many.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(many)),
  });
  await page.getByRole("button", { name: "編集", exact: true }).click();
  await page.locator(".references-toggle").click();
  const check = page.getByRole("region", { name: "Hub のタグ一覧との照合" });
  const running = screen.template.instances.map((row: any) =>
    tag(`${row.values.prefix}.RUN`, "bit"),
  );
  expect(await publish(page, view(running))).toBe(true);
  // 一覧に無いのは、ページごとの 99 個と共通の 2 個。
  await expect(check.locator("[data-tag-check-summary]")).toContainText(
    "一覧に無い 101 件",
  );
  const problems = check.locator("[data-tag-problem]");
  await expect(problems).toHaveCount(100);
  await check.getByRole("button", { name: "さらに表示（残り 1 件）" }).click();
  await expect(problems).toHaveCount(101);

  // 同じ名前の使用箇所も、最後のページまで出せる。
  const common = check.locator('[data-tag-problem="COMMON.PV"]');
  const uses = common.getByRole("button", { name: /を開く$/ });
  await expect(uses).toHaveCount(20);
  for (const left of [79, 59, 39, 19])
    await common
      .getByRole("button", { name: `さらに表示（残り ${left} か所）` })
      .click();
  await expect(uses).toHaveCount(99);
  await uses.last().click();
  const row = page.getByLabel("表示する行");
  await expect(row).toHaveValue(screen.template.instances[98].id);
  await expect(
    page.getByLabel("表示タグ（外部名）", { exact: true }),
  ).toHaveValue("COMMON.PV");

  // ページ名で絞り込むと、そのページの使用箇所だけが残る。
  await check.getByLabel("照合の結果を検索").fill("57号機");
  await expect(problems).toHaveCount(3);
  await expect(uses).toHaveCount(1);
  await uses.click();
  await expect(row).toHaveValue(screen.template.instances[56].id);
});
