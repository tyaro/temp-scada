import { test, expect, type Page } from "@playwright/test";
import { chooseMenuItem } from "./helpers/designer";

// #331 D4b: 左右・レイヤー・部品は dock で浮かせる・ピンを外して自動で隠すことができる。
// 別ウィンドウは出さない。浮かせた配置は自動保存され、プレビューの往復・再読込でも保つ。
const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
const inspector = (page: Page) => page.locator("#designer-inspector-panel");
const floatingWindow = (page: Page, id: string) =>
  page.locator(`[data-dock-window-id="${id}"]`);
const bands = (page: Page) =>
  page
    .locator("[data-dock-band-tab]")
    .evaluateAll((els) =>
      els.map((el) => el.getAttribute("data-dock-band-tab")).sort(),
    );

async function start(page: Page) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  await button(page, "編集").click();
}

test("the Inspector floats from its panel menu, keeps its fields and stays floating across preview, reload and hide", async ({
  page,
}) => {
  await start(page);
  await expect(
    page.getByRole("button", { name: /別ウィンドウで開く$/ }),
  ).toHaveCount(0);
  await button(page, "プロパティのパネルの操作").click();
  await page.getByRole("menuitem", { name: "浮かせる", exact: true }).click();
  await expect(floatingWindow(page, "right")).toBeVisible();
  await expect(
    floatingWindow(page, "right").locator(inspector(page)),
  ).toBeVisible();
  // 浮かせた直後は浮かせる前の場所を覚えている。
  await floatingWindow(page, "right")
    .getByRole("button", { name: "プロパティのパネルの操作", exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "元の場所に戻す", exact: true })
    .click();
  await expect(floatingWindow(page, "right")).toHaveCount(0);
  await expect(inspector(page)).toBeVisible();
  await button(page, "プロパティのパネルの操作").click();
  await page.getByRole("menuitem", { name: "浮かせる", exact: true }).click();
  await expect(floatingWindow(page, "right")).toBeVisible();

  await button(page, "表示プレビュー").click();
  await expect(inspector(page)).toBeHidden();
  await button(page, "編集").click();
  await expect(
    floatingWindow(page, "right").locator(inspector(page)),
  ).toBeVisible();

  // 未適用の入力は浮いたまま隠して戻しても保つ。
  const name = page.getByLabel("画面名", { exact: true });
  await name.fill("浮動の未適用");
  // メニューで隠して戻しても浮いたまま。
  await chooseMenuItem(page, "表示", "プロパティを隠す");
  await expect(inspector(page)).toBeHidden();
  await chooseMenuItem(page, "表示", "プロパティを表示");
  await expect(
    floatingWindow(page, "right").locator(inspector(page)),
  ).toBeVisible();
  await expect(inspector(page)).toBeFocused();
  await expect(name).toHaveValue("浮動の未適用");
  await name.press("Enter");

  await page.reload();
  await button(page, "編集").click();
  await expect(
    floatingWindow(page, "right").locator(inspector(page)),
  ).toBeVisible();

  // 保存した配置を入れ直した後（プレビューの往復・再読込）は浮かせる前の場所を覚えていない
  // （上流の forgetHomes）。端へドッキングして戻す。
  await floatingWindow(page, "right")
    .getByRole("button", { name: "プロパティのパネルの操作", exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "右端にドッキング", exact: true })
    .click();
  await expect(floatingWindow(page, "right")).toHaveCount(0);
  await expect(inspector(page)).toBeVisible();
});

test("unpinned left panes stay in their band when the window narrows and widens", async ({
  page,
}) => {
  await start(page);
  await button(page, "プロジェクトを自動で隠す（ピンを外す）").click();
  await expect.poll(() => bands(page)).toEqual(["layers", "left", "parts"]);
  await expect(page.locator("#designer-project-panel")).toBeHidden();

  // 狭い表示でも左の 3 つは帯に並ぶ（ピンの帯は利用者の非表示ではない）。
  await page.setViewportSize({ width: 900, height: 1000 });
  await expect
    .poll(() => bands(page))
    .toEqual(["layers", "left", "parts", "right"]);
  await page.setViewportSize({ width: 1600, height: 1000 });
  await expect.poll(() => bands(page)).toEqual(["layers", "left", "parts"]);
  await page
    .getByRole("menubar", { name: "Designer メニューバー" })
    .getByRole("menuitem", { name: "表示", exact: true })
    .click();
  for (const label of ["プロジェクトを隠す", "レイヤーを隠す", "部品を隠す"])
    await expect(
      page.getByRole("menuitem", { name: label, exact: true }),
    ).toBeVisible();
  await page.keyboard.press("Escape");

  // 帯のタブで引き出す。
  await page.locator('[data-dock-band-tab="layers"]').click();
  await expect(page.locator("#designer-layers-panel")).toBeVisible();
});

// IME の変換中に組み替えて変換中の文字を失わないこと（#331 D1 の開発用ページ dock-probe から移した確認。dock-probe は消した）。
// 変換中は dock がタイトルバーのドラッグを始めないので配置は変わらない。確定した後は
// ドラッグで左の外周へ移せて、確定前の入力（未適用）とフォーカスはそのまま残る。
test("an IME composition holds off the title-bar drag and keeps the composing text, the drag works after it ends", async ({
  page,
}) => {
  await start(page);
  const undo = button(page, "元に戻す");
  await expect(undo).toBeDisabled();
  const name = page.getByLabel("画面名", { exact: true });
  await name.fill("ポンプ");
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Input.imeSetComposition", {
    text: "てんけん",
    selectionStart: 4,
    selectionEnd: 4,
  });
  await expect(name).toHaveValue("ポンプてんけん");

  const title = page.getByRole("toolbar", { name: "プロパティ", exact: true });
  const edge = page.locator('[data-dock-edge="left"]');
  const drag = async (toEdge: boolean) => {
    const box = (await title.boundingBox())!;
    await page.mouse.move(box.x + 40, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + 10, box.y + 60, { steps: 6 });
    if (toEdge) {
      await expect(edge).toBeAttached();
      const target = (await edge.boundingBox())!;
      await page.mouse.move(
        target.x + target.width / 2,
        target.y + target.height / 2,
        { steps: 10 },
      );
    } else {
      await expect(edge).toHaveCount(0);
      await page.mouse.move(10, 500, { steps: 10 });
    }
    await page.mouse.up();
    return box.x;
  };

  const before = await drag(false);
  await expect(floatingWindow(page, "right")).toHaveCount(0);
  expect((await inspector(page).boundingBox())!.x).toBe(before);
  await expect(name).toHaveValue("ポンプてんけん");
  await expect(name).toBeFocused();

  await cdp.send("Input.insertText", { text: "点検" });
  await expect(name).toHaveValue("ポンプ点検");
  await drag(true);
  await expect
    .poll(async () => (await inspector(page).boundingBox())!.x)
    .toBeLessThan(before - 200);
  await expect(name).toHaveValue("ポンプ点検");
  await expect(name).toBeFocused();
  await expect(undo).toBeDisabled();
});
