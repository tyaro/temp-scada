import type { Page } from "@playwright/test";

const PANES = {
  プロジェクト: { id: "left", content: "#designer-project-panel" },
  レイヤー: { id: "layers", content: "#designer-layers-panel" },
  部品: { id: "parts", content: "#designer-parts-panel" },
  タグ参照: { id: "references", content: "#designer-references-panel" },
} as const;

/**
 * Follow the same tab entry points as the editor user. #331 D2 から左は dock のパネル:
 * まとまっていれば dock のタブ、狭い表示では端の帯（引き出す）、1 枚だけならそのまま。
 */
export async function selectPanel(
  page: Page,
  name: "プロジェクト" | "レイヤー" | "部品" | "タグ参照",
) {
  const { id, content } = PANES[name];
  const tab = page.getByRole("tab", { name, exact: true });
  const band = page.locator(`[data-dock-band-tab="${id}"]`);
  const alone = page.locator(`${content}:visible`);
  await tab.or(band).or(alone).first().waitFor();
  if (await tab.count()) {
    if ((await tab.getAttribute("aria-selected")) !== "true") await tab.click();
  } else if (await band.count()) {
    if ((await band.getAttribute("aria-expanded")) !== "true")
      await band.click();
  }
}

/** Use the compact theme icon menu, retaining the explicit OS-following option. */
export async function chooseTheme(page: Page, value: string) {
  const labels: Record<string, string> = {
    light: "ライト",
    dark: "ダーク",
    system: "OS に合わせる",
  };
  const label = labels[value];
  if (!label) throw new Error(`Unknown theme: ${value}`);
  await page.getByRole("button", { name: "テーマを変更", exact: true }).click();
  await page
    .getByRole("menu", { name: "テーマ", exact: true })
    .getByRole("menuitem", { name: label, exact: true })
    .click();
}

/** Menubar group, or the header ☰ (shown only while the menubar is hidden). */
export async function chooseMenuItem(
  page: Page,
  group: "ファイル" | "表示" | "記録" | "ヘルプ",
  name: string,
) {
  const bar = page.getByRole("menubar", {
    name: "Designer メニューバー",
    exact: true,
  });
  const permanent = page.getByRole("button", { name: "メニュー", exact: true });
  // Either the menubar or, when it is hidden, the header ☰ is the entry point.
  await bar.or(permanent).waitFor();
  if (await bar.isVisible()) {
    await bar.getByRole("menuitem", { name: group, exact: true }).click();
    await page
      .getByRole("menu", { name: group, exact: true })
      .getByRole("menuitem", { name, exact: true })
      .click();
  } else {
    await permanent.click();
    await page
      .getByRole("menu", { name: "常設メニュー", exact: true })
      .getByRole("menuitem", { name, exact: true })
      .click();
  }
}

/**
 * 左の 3 つのパネル（Project・レイヤー・部品）をまとめて隠す。#331 D2 から左は dock の
 * 別々のパネルで、各パネルの ✕ はそのパネルだけを隠すので、まとめて隠すのは表示メニュー。
 */
export async function hideSidebar(page: Page) {
  await chooseMenuItem(page, "表示", "左パネルを隠す");
}

/** 作業タブ「プロジェクト設定」を表示メニューから開く（開いていれば選ぶ）。 */
export async function openProjectSettings(page: Page) {
  await chooseMenuItem(page, "表示", "プロジェクト設定");
}

/** 作業タブ「機器」を表示メニューから開く（開いていれば選ぶ）。 */
export async function openEquipmentLedger(page: Page) {
  await chooseMenuItem(page, "表示", "機器");
}

/** 作業タブ「警報の定義」を表示メニューから開く（開いていれば選ぶ）。 */
export async function openAlarmDefinitions(page: Page) {
  await chooseMenuItem(page, "表示", "警報の定義");
}

/** File operations remain available with the menubar or sidebar hidden. */
export async function fileCommand(page: Page, name: string) {
  await chooseMenuItem(page, "ファイル", name);
}

/** Main canvas root; minimap and Popup projections have separate roots. */
export const mainCanvas = (page: Page) => page.locator(".sheet > svg");

/** Mode changes resize the viewport before the app's ResizeObserver publishes fit. */
export async function settleCanvasLayout(page: Page) {
  await page
    .getByRole("region", { name: "キャンバス操作領域", exact: true })
    .evaluate(
      (element) =>
        new Promise<void>((resolve) => {
          const observer = new ResizeObserver(() => {
            observer.disconnect();
            // Finish resize callbacks, Svelte updates and the following render frames.
            requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
          });
          observer.observe(element);
        }),
    );
}

const screenTabs = (page: Page) =>
  page.getByRole("navigation", { name: "画面タブ", exact: true });

/** Screens are added from the screen tabs' ＋ (the sidebar screen buttons were removed in Issue #223 WT0). */
export async function addScreen(page: Page) {
  await page
    .getByRole("button", { name: "画面を追加（画面タブ）", exact: true })
    .click();
}

/** Open the active screen tab's context menu and return one of its items. */
export async function currentScreenMenuItem(page: Page, name: string) {
  await screenTabs(page)
    .locator('button[aria-current="page"]')
    .click({ button: "right" });
  return page
    .getByRole("menu", { name: /^画面タブ：.+ の操作$/ })
    .getByRole("menuitem", { name, exact: true });
}

/** Duplicate, reorder or delete the active screen through its context menu. */
export async function currentScreenAction(page: Page, name: string) {
  await (await currentScreenMenuItem(page, name)).click();
}

/** 作業タブから最初の画面タブへ戻り、キャンバス・Inspector・左パネルを使える状態にする。 */
export async function returnToCanvas(page: Page) {
  await page
    .getByRole("navigation", { name: "画面タブ", exact: true })
    .getByRole("button")
    .first()
    .click();
}
