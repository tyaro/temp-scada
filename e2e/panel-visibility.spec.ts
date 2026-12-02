import { test, expect, type Page } from "@playwright/test";
import { selectPanel, chooseTheme, chooseMenuItem } from "./helpers/designer";
import sample from "../examples/tag-binding.project.json" with { type: "json" };

// #331 D2: 左は dock の pane（Project・レイヤー・部品）。表に出ているどれかで見る。
const sidebar = (page: Page) =>
  page.locator("[data-designer-left-pane]:visible").first();
const inspector = (page: Page) =>
  page.getByRole("complementary", { name: "プロパティパネル", exact: true });
const viewport = (page: Page) =>
  page.getByRole("region", { name: "キャンバス操作領域", exact: true });
async function menu(page: Page, name: string) {
  await chooseMenuItem(page, "表示", name);
}
async function edit(page: Page) {
  await page.goto("/");
  await page.getByRole("button", { name: "編集", exact: true }).click();
}
async function center(page: Page) {
  return viewport(page).evaluate((el) => {
    const box = el.getBoundingClientRect();
    const point = new DOMPoint(
      box.left + el.clientLeft + el.clientWidth / 2,
      box.top + el.clientTop + el.clientHeight / 2,
    ).matrixTransform(el.querySelector("svg")!.getScreenCTM()!.inverse());
    return { x: point.x, y: point.y };
  });
}

test("restore returns the previous panel subset, search, tab, selection and unapplied fields", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await edit(page);
  await selectPanel(page, "部品");
  await page
    .getByRole("button", { name: "Rectangle を追加", exact: true })
    .click();
  await page.getByLabel(/^(?:色|塗りの色)$/, { exact: true }).fill("#aabbcc");
  await page.getByRole("searchbox", { name: "部品を検索" }).fill("rectangle");
  await page.getByRole("button", { name: "名称一覧", exact: true }).click();
  // 一部だけ隠した状態（レイヤー）を、全隠しのあとに元へ戻せるか見る。
  await menu(page, "レイヤーを隠す");
  const before = await page
    .locator("main")
    .getAttribute("data-project-revision");
  const width = (await viewport(page).boundingBox())!.width;
  await menu(page, "補助パネルをすべて隠す");
  await expect(sidebar(page)).toBeHidden();
  await expect(inspector(page)).toBeHidden();
  await expect
    .poll(async () => (await viewport(page).boundingBox())!.width)
    .toBeGreaterThan(width + 500);
  await expect(
    page
      .getByRole("menubar", { name: "Designer メニューバー" })
      .getByRole("menuitem", { name: "ファイル", exact: true }),
  ).toBeFocused();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await page.locator("main").getAttribute("data-project-revision")).toBe(
    before,
  );
  await menu(page, "メニューバーを隠す");
  await menu(page, "補助パネルを元の表示に戻す");
  await expect(sidebar(page)).toBeVisible();
  await expect(inspector(page)).toBeVisible();
  await expect(
    page.getByRole("tab", { name: "レイヤー", exact: true }),
  ).toHaveCount(0);
  await expect(page.locator("#designer-references-panel")).toBeHidden();
  await expect(
    page.getByRole("tab", { name: "部品", exact: true }),
  ).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("searchbox", { name: "部品を検索" })).toHaveValue(
    "rectangle",
  );
  await expect(
    page.getByRole("button", { name: "名称一覧", exact: true }),
  ).toHaveAttribute("aria-pressed", "true");
  await expect(
    page.getByLabel(/^(?:色|塗りの色)$/, { exact: true }),
  ).toHaveValue("#aabbcc");
  await page
    .getByRole("button", { name: "塗りと枠線を適用", exact: true })
    .click();
  await page.getByRole("button", { name: "元に戻す", exact: true }).click();
  await expect(
    page.getByLabel(/^(?:色|塗りの色)$/, { exact: true }),
  ).not.toHaveValue("#aabbcc");
});

test("hidden invalid screen settings reveal the inspector before validation focus", async ({
  page,
}) => {
  await edit(page);
  await page.getByLabel("画面の幅", { exact: true }).fill("0");
  await selectPanel(page, "部品");
  await menu(page, "補助パネルをすべて隠す");
  await page.keyboard.press("Control+s");
  // 離れたら確定: 確認なしで適用を試み、不正なら隠れた Inspector を開いて欄にフォーカスする
  await expect(
    page.getByRole("dialog", { name: "未適用の入力があります" }),
  ).toHaveCount(0);
  await expect(inspector(page)).toBeVisible();
  await expect(inspector(page).locator(".screen-settings")).toBeVisible();
  await expect(page.getByLabel("画面の幅", { exact: true })).toBeFocused();
  await expect(page.getByLabel("画面の幅", { exact: true })).toHaveValue("0");
});

test("tag reference visibility retains search and disclosure, individual changes leave the temporary hide mode", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByLabel("Project を開く", { exact: true }).setInputFiles({
    name: "binding.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(sample)),
  });
  await page.getByRole("button", { name: "編集", exact: true }).click();
  const details = page.locator("div.references");
  await page.locator(".references-toggle").click();
  await page
    .getByLabel("タグ参照を検索", { exact: true })
    .fill("存在しない参照");
  await page
    .getByRole("button", { name: "タグ参照を隠す", exact: true })
    .click();
  await expect(details).toBeHidden();
  await menu(page, "タグ参照を表示");
  await expect(details).toBeVisible();
  await expect(page.getByLabel("タグ参照を検索", { exact: true })).toHaveValue(
    "存在しない参照",
  );
  await expect(page.locator("#designer-references-panel")).toBeVisible();
  await menu(page, "補助パネルをすべて隠す");
  await menu(page, "左パネルを表示");
  await page
    .getByRole("menubar", { name: "Designer メニューバー" })
    .getByRole("menuitem", { name: "表示", exact: true })
    .click();
  await expect(
    page.getByRole("menuitem", {
      name: "補助パネルを元の表示に戻す",
      exact: true,
    }),
  ).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(inspector(page)).toBeHidden();
  await menu(page, "左パネルを隠す");
  await menu(page, "補助パネルをすべて表示");
  await expect(sidebar(page)).toBeVisible();
  await expect(inspector(page)).toBeVisible();
  await expect(page.getByLabel("タグ参照を検索", { exact: true })).toHaveValue(
    "存在しない参照",
  );
});

for (const zoom of [0.25, 1, 4])
  test(`all panel visibility retains the design center at ${zoom * 100}%`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await edit(page);
    await page
      .getByLabel("表示倍率", { exact: true })
      .selectOption(String(zoom));
    await viewport(page).evaluate((el) => {
      el.scrollLeft = 90;
      el.scrollTop = 50;
    });
    const before = await center(page);
    for (const action of [
      "補助パネルをすべて隠す",
      "補助パネルを元の表示に戻す",
    ]) {
      await menu(page, action);
      await expect
        .poll(async () => Math.abs((await center(page)).x - before.x))
        .toBeLessThan(1.1 / zoom);
      await expect
        .poll(async () => Math.abs((await center(page)).y - before.y))
        .toBeLessThan(1.1 / zoom);
      await expect(page.getByLabel("表示倍率", { exact: true })).toHaveValue(
        String(zoom),
      );
    }
    await expect(
      page.getByRole("button", { name: "元に戻す", exact: true }),
    ).toBeDisabled();
  });

for (const theme of ["light", "dark"])
  test(`panel combinations fit desktop and narrow layouts in ${theme}`, async ({
    page,
  }) => {
    await edit(page);
    await chooseTheme(page, theme);
    for (const [width, height] of [
      [1280, 720],
      [1440, 900],
      [900, 900],
      [650, 900],
    ]) {
      await page.setViewportSize({ width, height });
      await menu(page, "左パネルを隠す");
      await expect(sidebar(page)).toBeHidden();
      // 1100px 未満は dock の狭い表示: Inspector は右端の帯から引き出す。
      if (width >= 1100) await expect(inspector(page)).toBeVisible();
      else
        await expect(
          page.locator('[data-dock-band-tab="right"]'),
        ).toBeVisible();
      await expect
        .poll(
          async () =>
            (await page
              .getByRole("region", { name: "画面プレビュー", exact: true })
              .boundingBox())!.width,
        )
        // 幅は dock の比率（隠した左の分は残りの区画へ比率で配る。Inspector も広がる）。
        .toBeGreaterThan(width >= 1100 ? width * 0.7 : width - 60);
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= innerWidth,
        ),
      ).toBe(true);
      await menu(page, "左パネルを表示");
    }
    // 以降は広い表示で見る（狭い表示では左は端の帯に入る）。
    await page.setViewportSize({ width: 1280, height: 720 });
    await menu(page, "補助パネルをすべて隠す");
    await page
      .getByRole("button", { name: "表示プレビュー", exact: true })
      .click();
    await expect(sidebar(page)).toBeVisible();
    await page
      .getByRole("menubar", { name: "Designer メニューバー" })
      .getByRole("menuitem", { name: "表示", exact: true })
      .click();
    await expect(
      page.getByRole("menuitem", {
        name: "補助パネルを元の表示に戻す",
        exact: true,
      }),
    ).toHaveAttribute("aria-disabled", "true");
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await expect(sidebar(page)).toBeHidden();
    await menu(page, "補助パネルを元の表示に戻す");
    await expect(sidebar(page)).toBeVisible();
    await page.setViewportSize({ width: 1280, height: 720 });
    await page.reload();
    await page.getByRole("button", { name: "編集", exact: true }).click();
    await expect(sidebar(page)).toBeVisible();
    await expect(inspector(page)).toBeVisible();
  });

// #331 D3b: 「表示」メニューで左の 3 つを 1 つずつ出す・隠す。
test("view menu toggles each left pane on its own and restores one hidden by the dock close", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await edit(page);
  const layers = page.locator("#designer-layers-panel");
  const project = page.locator("#designer-project-panel");
  const layersTab = page.getByRole("tab", { name: "レイヤー", exact: true });
  await menu(page, "レイヤーを隠す");
  await expect(layersTab).toHaveCount(0);
  await expect(project).toBeVisible();
  await expect(
    page.getByRole("tab", { name: "部品", exact: true }),
  ).toBeVisible();
  // 個別に隠しても「左パネル」は表示中のまま。
  await menu(page, "レイヤーを表示");
  await expect(layers).toBeVisible();
  await expect(layersTab).toHaveAttribute("aria-selected", "true");
  await expect(layers).toBeFocused();

  // dock の ✕ で隠した部品も「表示」メニューから戻せる。
  await page.getByRole("tab", { name: "部品", exact: true }).click();
  await page.getByRole("button", { name: "部品を隠す", exact: true }).click();
  await expect(
    page.getByRole("tab", { name: "部品", exact: true }),
  ).toHaveCount(0);
  await menu(page, "部品を表示");
  await expect(page.locator("#designer-parts-panel")).toBeVisible();

  // 3 つとも隠すと「左パネル」も非表示になり、「左パネルを表示」で全部戻る。
  for (const name of ["プロジェクト", "レイヤー", "部品"])
    await menu(page, `${name}を隠す`);
  await expect(sidebar(page)).toBeHidden();
  await menu(page, "左パネルを表示");
  for (const name of ["プロジェクト", "レイヤー", "部品"])
    await expect(page.getByRole("tab", { name, exact: true })).toBeVisible();
});

test("view menu slides out a left pane from the edge band in the narrow layout", async ({
  page,
}) => {
  await page.setViewportSize({ width: 900, height: 900 });
  await edit(page);
  const parts = page.locator("#designer-parts-panel");
  await expect(page.locator('[data-dock-band-tab="parts"]')).toBeVisible();
  await expect(parts).toBeHidden();
  // 帯にあるだけ（表示中）なので項目は「隠す」。帯から出すには一度隠して表示する。
  await menu(page, "部品を隠す");
  await expect(page.locator('[data-dock-band-tab="parts"]')).toHaveCount(0);
  await menu(page, "部品を表示");
  await expect(parts).toBeVisible();
  await expect(parts).toBeFocused();
});

// #418 レビュー: 「元の表示に戻す」は個別に隠したパネルを隠したままにする。
test("restoring after hide-all keeps a left pane hidden on its own hidden", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await edit(page);
  await menu(page, "レイヤーを隠す");
  await menu(page, "補助パネルをすべて隠す");
  await expect(sidebar(page)).toBeHidden();
  await menu(page, "補助パネルを元の表示に戻す");
  await expect(
    page.getByRole("tab", { name: "プロジェクト", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("tab", { name: "部品", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("tab", { name: "レイヤー", exact: true }),
  ).toHaveCount(0);
  await expect(inspector(page)).toBeVisible();
});
