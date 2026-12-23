import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { openProject } from "./helpers/project-files";

// 運転表示の印刷（#314）。window.print は差し替え、刷る写しと PDF の枚数を見る。
const header = sample.operatorFrame.headerScreenId;
const main = sample.screens[0];
const button = (id: string, patch: object) => ({
  id,
  order: 90,
  x: 424,
  y: 10,
  width: 120,
  height: 40,
  rotation: 0,
  shape: {
    type: "navButton",
    target: { kind: "print" },
    label: "画面印刷",
    fontSize: 16,
    fill: "#334155",
    textColor: "#f8fafc",
  },
  ...patch,
});

async function open(page: Page) {
  const project = structuredClone(sample) as any;
  project.screens
    .find((s: any) => s.id === header)
    .objects.push(button("0199f200-0000-7000-8000-000000000391", {}));
  project.screens[0].objects.push(
    button("0199f200-0000-7000-8000-000000000392", { x: 10, y: 10 }),
  );
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.addInitScript(() => {
    (window as any).__prints = 0;
    window.print = () => {
      (window as any).__prints++;
      (window as any).__notice = document.querySelector(
        ".operator-bar .printing",
      )?.textContent;
    };
  });
  await page.goto("/");
  await openProject(page, {
    name: "operator-print.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project)),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
}
const view = (page: Page) => page.getByRole("region", { name: "運転表示" });
const sheet = (page: Page) => page.locator("[data-print-sheet]");
const prints = (page: Page) => page.evaluate(() => (window as any).__prints);
const enter = (page: Page) =>
  page.getByRole("button", { name: "運転表示", exact: true }).click();

test("a nav button prints the frame and main screen on one landscape page", async ({
  page,
}, testInfo) => {
  await open(page);
  // 編集画面の表示プレビューでは刷れない。
  await expect(
    page.locator(
      '[data-object-id="0199f200-0000-7000-8000-000000000392"] [data-nav-disabled]',
    ),
  ).toHaveCount(1);
  await enter(page);
  await view(page)
    .locator('[data-operator-region="header"]')
    .getByRole("button", { name: "画面印刷：画面を印刷する" })
    .click();
  await expect.poll(() => prints(page)).toBe(1);
  expect(await page.evaluate(() => (window as any).__notice)).toContain(
    "値と警報の表示は更新されません",
  );
  await expect(view(page).locator(".printing")).toHaveCount(0);

  // 画面には出ず、画面名と日時、ヘッダー・主画面・フッターを持つ。
  await expect(sheet(page)).toHaveCount(1);
  await expect(sheet(page)).toBeHidden();
  await expect(sheet(page).locator("header > span")).toHaveText(main.name);
  await expect(sheet(page).locator("header > time")).toHaveText(
    /^\d{4}\/\d\d\/\d\d \d\d:\d\d:\d\d$/,
  );
  await expect(sheet(page).locator("[data-operator-region]")).toHaveCount(3);
  // 写しの中の id は元と重ならず、参照は写しの中で解決する。
  const ids = await sheet(page).evaluate((root) => {
    const all = [...root.querySelectorAll("*")];
    const own = new Set(all.map((e) => e.id).filter(Boolean));
    const refs = all.flatMap((e) =>
      [...e.attributes].flatMap((a) =>
        [...a.value.matchAll(/url\(["']?#([^"')]+)/g)].map((m) => m[1]),
      ),
    );
    return {
      refs: refs.length,
      missing: refs.filter((id) => !own.has(id)),
      shared: [...own].filter(
        (id) =>
          document.querySelectorAll(`[id="${CSS.escape(id)}"]`).length > 1,
      ),
    };
  });
  expect(ids.refs).toBeGreaterThan(0);
  expect(ids.missing).toEqual([]);
  expect(ids.shared).toEqual([]);

  // 刷る写しだけが、用紙の印刷できる範囲に収まる。
  await page.emulateMedia({ media: "print" });
  await expect(sheet(page)).toBeVisible();
  await expect(view(page)).toBeHidden();
  const boxes = await sheet(page).evaluate((root) => {
    const box = (e: Element) => e.getBoundingClientRect();
    const page = box(root),
      frame = box(root.querySelector("[data-print-frame]")!),
      heading = box(root.querySelector("header")!);
    return {
      inside:
        frame.left >= page.left - 1 &&
        frame.right <= page.right + 1 &&
        frame.top >= heading.bottom &&
        frame.bottom <= page.bottom + 1,
      fills:
        Math.abs(frame.width - page.width) < 2 ||
        Math.abs(frame.height - (180 * 96) / 25.4) < 2,
    };
  });
  expect(boxes).toEqual({ inside: true, fills: true });
  await page.emulateMedia({ media: null });

  const pdf = await page.pdf({
    preferCSSPageSize: true,
    path: testInfo.outputPath("operator.pdf"),
  });
  const text = pdf.toString("latin1");
  expect(text.match(/\/Type\s*\/Page\b/g)).toHaveLength(1);
  const [, width, height] = text.match(
    /\/MediaBox\s*\[\s*0\s+0\s+([\d.]+)\s+([\d.]+)/,
  )!;
  expect(Number(width)).toBeCloseTo(842, -1);
  expect(Number(height)).toBeCloseTo(595, -1);
});

test("the bar prints a frozen copy that is discarded after printing", async ({
  page,
}) => {
  await open(page);
  await enter(page);
  const print = view(page).getByRole("button", { name: "印刷", exact: true });
  await print.click();
  await expect.poll(() => prints(page)).toBe(1);
  const time = sheet(page).locator("header > time");
  const stamp = await time.textContent();
  const frozen = await sheet(page).locator("[data-print-frame]").innerHTML();
  await page.waitForTimeout(1500);
  expect(await sheet(page).locator("[data-print-frame]").innerHTML()).toBe(
    frozen,
  );
  expect(await time.textContent()).toBe(stamp);
  // もう一度刷ると、写しは新しい 1 つに替わる。
  await print.click();
  await expect.poll(() => prints(page)).toBe(2);
  await expect(sheet(page)).toHaveCount(1);
  expect(await time.textContent()).not.toBe(stamp);
  await page.evaluate(() => window.dispatchEvent(new Event("afterprint")));
  await expect(sheet(page)).toHaveCount(0);
  expect(
    await page.evaluate(() =>
      document.documentElement.hasAttribute("data-printing-operator"),
    ),
  ).toBe(false);
  // 運転表示を閉じても写しを残さない。
  await print.click();
  await expect.poll(() => prints(page)).toBe(3);
  await page.keyboard.press("Escape");
  await expect(sheet(page)).toHaveCount(0);
});

test("a failed print reports it and leaves no copy", async ({ page }) => {
  await open(page);
  await enter(page);
  await page.evaluate(() => {
    window.print = () => {
      throw new Error("blocked");
    };
  });
  await view(page).getByRole("button", { name: "印刷", exact: true }).click();
  await expect(page.getByTestId("project-status")).toHaveText(
    "印刷の画面を開けませんでした。",
  );
  await expect(sheet(page)).toHaveCount(0);
});
