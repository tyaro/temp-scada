import { chromium, expect } from "@playwright/test";
import { X509Certificate, createHash } from "node:crypto";
const [base, der] = process.argv.slice(2);
if (!/^https:\/\/127\.0\.0\.1:\d+$/.test(base))
  throw Error("Expected local fixture");
const cert = new X509Certificate(Buffer.from(der, "hex"));
const pin = createHash("sha256")
  .update(cert.publicKey.export({ type: "spki", format: "der" }))
  .digest("base64");
const browser = await chromium.launch({
  executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
  args: ["--ignore-certificate-errors-spki-list=" + pin],
});
try {
  const page = await browser.newPage({ viewport: { width: 390, height: 760 } });
  await page.goto(base + "/browser");
  await page.getByLabel("端末名").fill("Panel 1");
  await page.getByText("登録を申し込む").click();
  const code = page.locator("output");
  await expect(code).toHaveText(/^\d{3} \d{3}$/);
  const number = (await code.innerText()).replace(" ", "");
  await page.getByText("番号が一致しました").click();
  await expect(page.getByText("本体の承認を待っています。")).toBeVisible();
  console.log(number);
  await expect(
    page.getByText(/端末登録済み.*Panel 1.*個人ログイン必須/),
  ).toBeVisible({
    timeout: 12000,
  });
  expect(await page.evaluate(() => document.cookie)).toBe("");
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
  await expect(page.locator("#overview")).toBeHidden();
  await page.getByLabel("利用者名").fill("reader");
  await page.getByLabel("パスワード").fill("invalid");
  await page.getByRole("button", { name: "ログイン", exact: true }).click();
  await expect(page.getByText(/個人認証を確認できません/)).toBeVisible();
  await expect(page.locator("#overview")).toBeHidden();
  await page.getByLabel("パスワード").fill("fixture");
  await page.getByRole("button", { name: "ログイン", exact: true }).click();
  await expect(page.getByText(/reader.*ReadOnly/)).toBeVisible();
  await expect(page.locator("#alarms")).toContainText("監視中");
  await expect(page.locator("#rows")).toContainText("a1　未確認（発生中）");
  for (const action of ["write", "ack", "silence"]) {
    const status = await page.evaluate(
      async (action) =>
        (
          await fetch("/api/v1/browser", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ action }),
          })
        ).status,
      action,
    );
    expect(status).toBe(400);
  }
  await page.reload();
  await expect(page.getByText(/reader.*ReadOnly/)).toBeVisible();
  await page.getByText("接続を終了する").click();
  await expect(page.getByText(/接続は終了/)).toBeVisible();
  await page.reload();
  await page.getByText("接続する", { exact: true }).click();
  await expect(page.getByText(/端末登録済み/)).toBeVisible();
  await expect(page.getByLabel("利用者名")).toBeVisible();
  await expect(page.locator("#overview")).toBeHidden();
  await page.getByLabel("利用者名").fill("temporary");
  await page.getByLabel("パスワード").fill("fixture");
  await page.getByRole("button", { name: "ログイン", exact: true }).click();
  await expect(page.locator("#overview")).toBeVisible();
  await expect(page.getByText(/個人認証を確認できません/)).toBeVisible({
    timeout: 12000,
  });
  await expect(page.locator("#overview")).toBeHidden();
  await expect(page.locator("#rows")).toBeEmpty();
} finally {
  await browser.close();
}
