import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/screen-template.project.json" with { type: "json" };
import { openProject } from "./helpers/project-files";

// 画面のひな形（#536）: ひな形 1 枚と表 3 行が、運転表示で 3 ページになる。
const rows = sample.screens[1].template!.instances;
const menu = sample.screens[0].id;

async function openOperator(page: Page, project: object) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await openProject(page, {
    name: "screen-template.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await page.getByRole("button", { name: "運転表示", exact: true }).click();
}
const view = (page: Page) => page.getByRole("region", { name: "運転表示" });
// 描いた文字（SVG の text）。同じ文は title（読み上げ）にも出る。
const drawn = (page: Page, text: string) =>
  main(page).locator("text", { hasText: text });
const main = (page: Page) =>
  view(page).locator('[data-operator-region="main"]');

test("each row of a template is a page of the operator view", async ({
  page,
}) => {
  await openOperator(page, sample);
  await expect(view(page)).toHaveAttribute("data-operator-screen", menu);
  for (const [index, row] of rows.entries()) {
    const name = row.values.name;
    await main(page)
      .getByRole("button", { name: `${name}：分析装置 ${name}へ移る` })
      .click();
    await expect(view(page)).toHaveAttribute("data-operator-screen", row.id);
    await expect(main(page).locator("svg").first()).toHaveAttribute(
      "aria-label",
      `分析装置 ${name}`,
    );
    // 文言の引数は行の値に、文字としての {{ }} は { } になる。
    await expect(drawn(page, `分析装置 ${name}`).first()).toBeVisible();
    await expect(drawn(page, `${name} 運転`).first()).toBeVisible();
    await expect(
      drawn(page, "書式の例 {0.0}（共通の文言）").first(),
    ).toBeVisible();
    await expect(drawn(page, "{name}")).toHaveCount(0);
    expect(index).toBeLessThan(3);
    await main(page)
      .getByRole("button", { name: "メニューへ：メニューへ移る" })
      .click();
    await expect(view(page)).toHaveAttribute("data-operator-screen", menu);
  }
});

test("a row added to the table is one more page", async ({ page }) => {
  const project = structuredClone(sample) as any;
  const fourth = "019c0536-0000-7000-8000-000000000104";
  project.screens[1].template.instances.push({
    id: fourth,
    values: { name: "4号機", prefix: "LINE1.AN4" },
  });
  project.screens[0].objects.push({
    ...project.screens[0].objects[3],
    id: "019c0536-0000-7000-8000-000000000014",
    order: 4,
    x: 570,
    shape: {
      ...project.screens[0].objects[3].shape,
      target: { kind: "screen", screenId: fourth },
      label: "4号機",
    },
  });
  await openOperator(page, project);
  await main(page)
    .getByRole("button", { name: "4号機：分析装置 4号機へ移る" })
    .click();
  await expect(view(page)).toHaveAttribute("data-operator-screen", fourth);
  await expect(drawn(page, "4号機 運転").first()).toBeVisible();
});
