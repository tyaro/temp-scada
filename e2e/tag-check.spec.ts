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
