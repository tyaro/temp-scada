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
  await page.reload();
  await page.getByText("接続を終了する").click();
  await expect(page.getByText(/接続は終了/)).toBeVisible();
  await page.reload();
  await page.getByText("接続する", { exact: true }).click();
  await expect(page.getByText(/端末登録済み/)).toBeVisible();
} finally {
  await browser.close();
}
