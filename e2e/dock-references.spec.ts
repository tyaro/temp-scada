import { test, expect, type Page } from "@playwright/test";
import { chooseMenuItem } from "./helpers/designer";

// #331 D5: タグ参照は左のタブの組の 4 つ目（docs/design/editor/reference-panel-dock-design.md）。
// 既定では隠し、状態行のボタン・表示メニュー・Project の入口で出す。隠しても検索の文字と
// 一括置換の未適用の入力は残る。作業画面・プレビューの間は隠し、戻ると元に出る。
const button = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
const pane = (page: Page) => page.locator("#designer-references-panel");
const toggle = (page: Page) => page.locator(".references-toggle");
const search = (page: Page) =>
  page.getByLabel("タグ参照を検索", { exact: true });
const leftTab = (page: Page, name: string) =>
  page.getByRole("tab", { name, exact: true });

async function start(page: Page, width = 1600) {
  await page.setViewportSize({ width, height: 1000 });
  await page.goto("/");
  await page
    .getByLabel("Project を開く", { exact: true })
    .setInputFiles("examples/tag-binding.project.json");
  await button(page, "編集").click();
}

test("the tag references open as a left tab, and hiding keeps the search and the unapplied replacement", async ({
  page,
}) => {
  await start(page);
  // 既定では隠す。左の組はタブ 3 つ。
  await expect(pane(page)).toBeHidden();
  await expect(leftTab(page, "タグ参照")).toHaveCount(0);
  await expect(toggle(page)).toHaveAttribute("aria-expanded", "false");

  // 状態行のボタンで出すと、左の組の表のタブになる。
  await toggle(page).click();
  await expect(pane(page)).toBeVisible();
  await expect(leftTab(page, "タグ参照")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(toggle(page)).toHaveAttribute("aria-expanded", "true");
  // 左の区画にある（キャンバスより左）。
  const paneBox = (await pane(page).boundingBox())!;
  const canvasBox = (await page
    .getByRole("region", { name: "キャンバス操作領域", exact: true })
    .boundingBox())!;
  expect(paneBox.x + paneBox.width).toBeLessThanOrEqual(canvasBox.x);

  await search(page).fill("Tank");
  await page
    .getByRole("button", { name: "PLC01.Fast.Tank01.Level を一括置換" })
    .click();
  const form = page.getByRole("form", { name: "タグ参照名の一括置換" });
  await form.getByLabel("置換先", { exact: true }).fill("PLC01.New.Level");

  // dock の ✕ で隠しても、表示メニューで戻すと入力は残る。
  await button(page, "タグ参照を隠す").click();
  await expect(pane(page)).toBeHidden();
  await expect(toggle(page)).toHaveAttribute("aria-expanded", "false");
  await chooseMenuItem(page, "表示", "タグ参照を表示");
  await expect(pane(page)).toBeVisible();
  await expect(search(page)).toHaveValue("Tank");
  await expect(form.getByLabel("置換先", { exact: true })).toHaveValue(
    "PLC01.New.Level",
  );

  // 状態行のボタンでも隠せる（メニューの項目は「表示」に戻る）。
  await toggle(page).click();
  await expect(pane(page)).toBeHidden();
  await page
    .getByRole("menubar", { name: "Designer メニューバー" })
    .getByRole("menuitem", { name: "表示", exact: true })
    .click();
  await expect(
    page
      .getByRole("menu", { name: "表示", exact: true })
      .getByRole("menuitem", { name: "タグ参照を表示", exact: true }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
});

test("a work screen and the preview hide the tag references for a while and bring them back", async ({
  page,
}) => {
  await start(page);
  await toggle(page).click();
  await expect(pane(page)).toBeVisible();

  await chooseMenuItem(page, "表示", "プロジェクト設定");
  await expect(
    page.getByRole("region", { name: "プロジェクト設定", exact: true }),
  ).toBeVisible();
  await expect(pane(page)).toBeHidden();
  await expect(toggle(page)).toHaveCount(0);
  // 画面タブへ戻ると元に出る。
  await page
    .getByRole("navigation", { name: "画面タブ", exact: true })
    .getByRole("button")
    .first()
    .click();
  await expect(pane(page)).toBeVisible();
  // 隠す前に表だったので、表のタブに戻る。
  await expect(leftTab(page, "タグ参照")).toHaveAttribute(
    "aria-selected",
    "true",
  );

  await button(page, "表示プレビュー").click();
  await expect(pane(page)).toBeHidden();
  await button(page, "編集").click();
  await expect(pane(page)).toBeVisible();
});

test("the narrow layout puts the shown tag references on the edge band", async ({
  page,
}) => {
  await start(page);
  await toggle(page).click();
  await expect(pane(page)).toBeVisible();
  await page.setViewportSize({ width: 900, height: 1000 });
  await expect(page.locator('[data-dock-band-tab="references"]')).toBeVisible();
  await page.locator('[data-dock-band-tab="references"]').click();
  await expect(pane(page)).toBeVisible();
  await expect(search(page)).toBeVisible();
});

// D3a の保存値（タグ参照の pane が無い）を読んだ利用者: 既存の配置・幅を残し、タグ参照を
// 初めて開くと左の組の表のタブとして出る（#422 レビュー）。
test("an older saved layout without the tag references keeps its arrangement and opens them in the left group", async ({
  page,
}) => {
  await start(page);
  const key = "banto.ui.scada.designer.dock-layout";
  // 利用者の組み替えで配置を保存させる（レイヤーを ✕ で隠して戻す）。
  await leftTab(page, "レイヤー").click();
  await button(page, "レイヤーを隠す").click();
  await expect
    .poll(() => page.evaluate((key) => localStorage.getItem(key), key))
    .not.toBeNull();
  await chooseMenuItem(page, "表示", "レイヤーを表示");
  // 左の区画を広げて保存させ、その保存値からタグ参照の pane を取り除く（D5 より前の形）。
  await page.evaluate((key) => {
    const raw = localStorage.getItem(key);
    if (!raw) throw new Error("no saved layout");
    const saved = JSON.parse(raw);
    const strip = (node: {
      type: string;
      id?: string;
      children?: unknown[];
      activeIndex?: number;
    }): unknown => {
      if (node.type === "panel") return node.id === "references" ? null : node;
      const children = (node.children ?? [])
        .map((child) => strip(child as never))
        .filter(Boolean);
      return {
        ...node,
        children,
        ...(node.type === "tabs" ? { activeIndex: 0 } : {}),
      };
    };
    saved.layout.docked = strip(saved.layout.docked);
    saved.panels = saved.panels.filter((id: string) => id !== "references");
    saved.layout.floating = (saved.layout.floating ?? []).filter(
      (window: { id: string }) => window.id !== "references",
    );
    localStorage.setItem(key, JSON.stringify(saved));
  }, key);
  await page.reload();
  await page
    .getByLabel("Project を開く", { exact: true })
    .setInputFiles("examples/tag-binding.project.json");
  await button(page, "編集").click();
  await expect(leftTab(page, "プロジェクト")).toBeVisible();
  await expect(pane(page)).toBeHidden();
  await toggle(page).click();
  await expect(pane(page)).toBeVisible();
  await expect(leftTab(page, "タグ参照")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(page.locator('[data-dock-window-id="references"]')).toHaveCount(
    0,
  );
});

// #423 レビュー: 状態行の「タグ参照」は、ほかのタブの裏にあれば表に出し、表のときだけ隠す。
test("the status row button brings the tag references to the front when another left tab is in front", async ({
  page,
}) => {
  await start(page);
  await toggle(page).click();
  await leftTab(page, "レイヤー").click();
  await expect(toggle(page)).toHaveAttribute("aria-expanded", "false");
  await toggle(page).click();
  await expect(leftTab(page, "タグ参照")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  await expect(toggle(page)).toHaveAttribute("aria-expanded", "true");
  await toggle(page).click();
  await expect(leftTab(page, "タグ参照")).toHaveCount(0);
  await expect(leftTab(page, "レイヤー")).toBeVisible();
});

// #423 レビュー: 作業画面の表示中に「左パネルを隠す／表示」をしても、タグ参照の表示の希望は
// 変わらない（隠していたものは隠したまま、出していたものは戻ると出る）。
test("hiding and showing the left panels on a work screen keeps the tag references' own choice", async ({
  page,
}) => {
  await start(page);
  const settings = () => chooseMenuItem(page, "表示", "プロジェクト設定");
  const back = () =>
    page
      .getByRole("navigation", { name: "画面タブ", exact: true })
      .getByRole("button")
      .first()
      .click();

  // 隠していたタグ参照は、作業画面で左パネルを隠す→表示しても開かない。
  await settings();
  await chooseMenuItem(page, "表示", "左パネルを隠す");
  await chooseMenuItem(page, "表示", "左パネルを表示");
  await back();
  await expect(leftTab(page, "プロジェクト")).toBeVisible();
  await expect(pane(page)).toBeHidden();
  await expect(leftTab(page, "タグ参照")).toHaveCount(0);

  // 出していたタグ参照は、作業画面で左パネルを隠しても、戻ってから表示すると出る。
  await toggle(page).click();
  await expect(pane(page)).toBeVisible();
  await settings();
  await chooseMenuItem(page, "表示", "左パネルを隠す");
  await chooseMenuItem(page, "表示", "左パネルを表示");
  await back();
  await expect(leftTab(page, "タグ参照")).toBeVisible();
});
