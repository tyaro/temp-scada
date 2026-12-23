import { test, expect, type Page } from "@playwright/test";
import sample from "../examples/process.project.json" with { type: "json" };
import { readFile } from "node:fs/promises";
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

async function stubPrint(page: Page) {
  await page.addInitScript(() => {
    (window as any).__prints = 0;
    window.print = () => {
      (window as any).__prints++;
      (window as any).__notice = document.querySelector(
        ".operator-bar .printing",
      )?.textContent;
    };
  });
}

async function open(page: Page) {
  const project = structuredClone(sample) as any;
  project.screens
    .find((s: any) => s.id === header)
    .objects.push(button("0199f200-0000-7000-8000-000000000391", {}));
  project.screens[0].objects.push(
    button("0199f200-0000-7000-8000-000000000392", { x: 10, y: 10 }),
  );
  await page.setViewportSize({ width: 1600, height: 1000 });
  await stubPrint(page);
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
const flagged = (page: Page) =>
  page.evaluate(() =>
    document.documentElement.hasAttribute("data-printing-operator"),
  );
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

test("an asynchronous print keeps one frozen copy until it ends", async ({
  page,
}) => {
  // window.print がすぐ返り、afterprint が遅れて来る（または来ない）環境。
  await open(page);
  await enter(page);
  const print = view(page).getByRole("button", { name: "印刷", exact: true });
  const end = view(page).getByRole("button", { name: "印刷を終了" });
  const navButton = view(page)
    .locator('[data-operator-region="header"]')
    .getByRole("button", { name: "画面印刷：画面を印刷する" });
  const finish = () =>
    page.evaluate(() => window.dispatchEvent(new Event("afterprint")));
  const time = sheet(page).locator("header > time");

  await print.click();
  await expect.poll(() => prints(page)).toBe(1);
  const stamp = await time.textContent();
  const frozen = await sheet(page).locator("[data-print-frame]").innerHTML();
  // 終わるまでは、バーからも画面切替ボタンからも次を始めない。
  await expect(print).toBeDisabled();
  await expect(view(page).locator(".printing")).toHaveText(
    /印刷の窓が閉じていることを確かめてから/,
  );
  await navButton.click();
  await page.waitForTimeout(1500);
  expect(await prints(page)).toBe(1);
  await expect(sheet(page)).toHaveCount(1);
  expect(await time.textContent()).toBe(stamp);
  expect(await sheet(page).locator("[data-print-frame]").innerHTML()).toBe(
    frozen,
  );
  await finish();
  await expect(sheet(page)).toHaveCount(0);
  await expect(end).toHaveCount(0);
  expect(await flagged(page)).toBe(false);

  // 知らせが来なければ手で終え、通常の印刷へ戻る。
  await print.click();
  await expect.poll(() => prints(page)).toBe(2);
  expect(await flagged(page)).toBe(true);
  await end.click();
  await expect(sheet(page)).toHaveCount(0);
  expect(await flagged(page)).toBe(false);

  // 手で終えた印刷の遅れた知らせは、次の写しの準備中に届いても消さない。
  await page.evaluate(() => {
    new MutationObserver((_, observer) => {
      if (!document.querySelector("[data-print-sheet]")) return;
      observer.disconnect();
      window.dispatchEvent(new Event("afterprint"));
      (window as any).__late = true;
    }).observe(document.body, { childList: true });
  });
  await print.click();
  await expect.poll(() => prints(page)).toBe(3);
  expect(await page.evaluate(() => (window as any).__late)).toBe(true);
  await expect(sheet(page)).toHaveCount(1);

  // 運転表示を閉じても写しを残さない。
  await page.keyboard.press("Escape");
  await expect(sheet(page)).toHaveCount(0);
  expect(await flagged(page)).toBe(false);
});

// 左が赤、右が緑の画像を、背景いっぱいと、右半分だけの切抜きの両方に使う。
async function openImages(page: Page) {
  await stubPrint(page);
  await page.setViewportSize({ width: 1600, height: 1000 });
  await page.goto("/");
  const source = [...(await readFile("examples/symbol-image.bantoscada"))];
  const bytes = await page.evaluate(async (raw) => {
    const path = "/src/lib/project-package.ts";
    const { readProjectFile, writeProjectPackage } = await import(path);
    const { project, store } = await readProjectFile(
      new Blob([new Uint8Array(raw)]),
    );
    const canvas = document.createElement("canvas");
    canvas.width = 200;
    canvas.height = 100;
    const context = canvas.getContext("2d")!;
    context.fillStyle = "#ff0000";
    context.fillRect(0, 0, 100, 100);
    context.fillStyle = "#00ff00";
    context.fillRect(100, 0, 100, 100);
    const png = await new Promise<Blob>((resolve) =>
      canvas.toBlob((blob) => resolve(blob!), "image/png"),
    );
    const asset = {
      ...(await store.put(png, "print.png")),
      id: "0199f200-0000-7000-8000-000000000394",
    };
    project.assets.push(asset);
    const screen = project.screens[0];
    screen.backgroundImage = { assetId: asset.id, fit: "stretch", opacity: 1 };
    screen.objects = [
      {
        id: "0199f200-0000-7000-8000-000000000393",
        order: 0,
        x: 0,
        y: 0,
        width: screen.width / 4,
        height: screen.height / 2,
        rotation: 0,
        fill: "#000000",
        shape: {
          type: "image",
          assetId: asset.id,
          fit: "stretch",
          crop: { x: 0.5, y: 0, width: 0.5, height: 1 },
        },
      },
    ];
    const blob = await writeProjectPackage(project, store);
    return [...new Uint8Array(await blob.arrayBuffer())];
  }, source);
  await openProject(page, {
    name: "print-images.bantoscada",
    mimeType: "application/octet-stream",
    buffer: Buffer.from(bytes),
  });
  await page
    .getByRole("button", { name: "表示プレビュー", exact: true })
    .click();
  await enter(page);
}

test("background and cropped images are in the first print", async ({
  page,
}) => {
  const left = [255, 0, 0],
    right = [0, 255, 0];
  await openImages(page);
  await view(page).getByRole("button", { name: "印刷", exact: true }).click();
  await expect.poll(() => prints(page)).toBe(1);
  await expect(sheet(page).locator("image")).toHaveCount(2);
  await expect(sheet(page).locator("header > strong")).toHaveCount(0);
  await page.emulateMedia({ media: "print" });
  const shot = await sheet(page).locator("[data-print-frame]").screenshot();
  const pixels = await page.evaluate(async (encoded) => {
    const image = new Image();
    image.src = `data:image/png;base64,${encoded}`;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext("2d")!;
    context.drawImage(image, 0, 0);
    // 切抜き（左上）の中と、背景の左下・右下。
    return [
      [0.2, 0.2],
      [0.02, 0.8],
      [0.98, 0.8],
    ].map(([x, y]) => [
      ...context
        .getImageData(
          Math.floor(image.width * x),
          Math.floor(image.height * y),
          1,
          1,
        )
        .data.slice(0, 3),
    ]);
  }, shot.toString("base64"));
  const near = (actual: number[], expected: number[]) =>
    actual.every((value, i) => Math.abs(value - expected[i]) <= 12);
  expect(
    [near(pixels[0], right), near(pixels[1], left), near(pixels[2], right)],
    JSON.stringify({ pixels, left, right }),
  ).toEqual([true, true, true]);
});

for (const failure of ["rejects", "never settles"])
  test(`an image whose decoding ${failure} is reported on the page`, async ({
    page,
  }) => {
    await openImages(page);
    await page.evaluate((failure) => {
      (SVGImageElement.prototype as any).decode = () =>
        failure === "rejects"
          ? Promise.reject(new Error("broken"))
          : new Promise(() => {});
    }, failure);
    await view(page).getByRole("button", { name: "印刷", exact: true }).click();
    await expect.poll(() => prints(page)).toBe(1);
    const note = "読み込めない画像があります。図が欠けています。";
    await expect(sheet(page).locator("header > strong")).toHaveText(note);
    await expect(page.getByTestId("project-status")).toHaveText(note);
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
