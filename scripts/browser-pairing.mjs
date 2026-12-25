import { writeFileSync } from "node:fs";
import { join } from "node:path";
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
  page.setDefaultTimeout(6500);
  page.on("pageerror", (e) => console.error(e.message));

  await page.goto(base + "/browser");
  await page.getByLabel("端末名").fill("Panel 1");
  await page.getByText("登録を申し込む").click();
  const code = page.locator("output");
  await expect(code).toHaveText(/^\d{3} \d{3}$/);
  const number = (await code.innerText()).replace(" ", "");
  await page.getByText("番号が一致しました").click();
  await expect(page.getByText("本体の承認を待っています。")).toBeVisible();
  console.log(number);
  const ack = page.getByRole("button", { name: "I8 Trip を ACK" });
  const tic = page.locator(
    'g[data-object-id="0199f900-0000-7000-8000-000000000501"]',
  );
  const popup = page.locator('[data-popup-kind="equipment"]');
  const banner = page.locator("[data-alarm-banner]");
  const anonymous = process.argv[4] === "anonymous";
  if (anonymous) {
    await expect(page.locator("#permissions")).toContainText(
      "ログインなし・全操作可",
      { timeout: 12000 },
    );
    await expect(page.getByLabel("利用者名")).toBeHidden();
    await page.setViewportSize({ width: 1280, height: 820 });
  } else {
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
    expect(
      await page.evaluate(
        async () =>
          (
            await fetch("/api/v1/browser", {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify({ action: "project" }),
            })
          ).status,
      ),
    ).toBe(403);
    await page.getByLabel("利用者名").fill("reader");
    await page.getByLabel("パスワード").fill("invalid");
    await page.getByRole("button", { name: "ログイン", exact: true }).click();
    await expect(page.getByText(/個人認証を確認できません/)).toBeVisible();
    await expect(page.locator("#overview")).toBeHidden();
    await page.getByLabel("パスワード").fill("fixture");
    await page.getByRole("button", { name: "ログイン", exact: true }).click();
    await expect(page.getByText(/reader.*ReadOnly/)).toBeVisible();
    await expect(page.locator("#alarms")).toContainText("監視中");
    await expect(page.locator("#rows")).toContainText(
      "I8 Trip　未確認（発生中）",
    );

    await expect(ack).toHaveCount(0);
    const attempt = () =>
      page.evaluate(async () => {
        async function send(body) {
          return fetch("/api/v1/browser", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify(body),
          });
        }
        const { binding, overview } = await (
          await send({ action: "status" })
        ).json();
        const target = overview.alarms.rows[0].target;
        return [
          (await send({ action: "ack", binding, target })).status,
          (
            await send({
              action: "operation",
              binding,
              command: "write",
              request: {},
            })
          ).status,
        ];
      });
    expect(await attempt()).toEqual([403, 403]);
    await page.getByText("ACK 履歴を照会").click();
    await expect(page.locator("#events")).toContainText("op1");
    await page.setViewportSize({ width: 1280, height: 820 });
    await page.getByText("工程図を開く").click();

    await expect(tic).toContainText("72.4");
    await expect(banner).toHaveAttribute("data-alarm-banner-kind", "alarm");
    await expect(banner).toContainText("I8 Trip");
    await expect(banner).toContainText("警報 1 件（未確認 1 件）");
    await tic.click();

    await expect(popup).toContainText("TIC-01");
    await expect(
      popup.locator('[data-faceplate-bar="pv"] [data-faceplate-value]'),
    ).toHaveText("72.4 ℃");
    await expect(popup.locator('[data-faceplate-marker="sv"]')).toHaveAttribute(
      "data-marker-state",
      "good",
    );
    await expect(
      popup.locator("input:enabled,select:enabled,textarea:enabled"),
    ).toHaveCount(0);
    await expect(popup.locator('[data-faceplate-number="sv"]')).toContainText(
      "80",
    );
    await expect(
      popup.locator('[data-faceplate-number="sv"] button'),
    ).toHaveCount(0);
    writeFileSync(join(process.argv[5], "change-reading"), "");
    await expect(
      popup.locator('[data-faceplate-bar="pv"] [data-faceplate-value]'),
    ).toHaveText("73.1 ℃", { timeout: 1000 });
    await page.keyboard.press("Escape");
    await page.getByText("監視一覧へ戻る").click();
    await expect(tic).toHaveCount(0);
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
    await page.getByText("工程図を開く").click();
    await expect(tic).toContainText("73.1");
    await tic.click();
    await expect(popup).toBeVisible();
    writeFileSync(join(process.argv[5], "expire-reader"), "");
    await expect(page.getByText(/個人認証を確認できません/)).toBeVisible({
      timeout: 12000,
    });
    await expect(page.locator("#overview")).toBeHidden();
    await expect(page.locator("#rows")).toBeEmpty();
    await expect(popup).toHaveCount(0);
    await expect(tic).toHaveCount(0);
    await page.getByLabel("利用者名").fill("editor");
    await page.getByLabel("パスワード").fill("fixture");
    await page.getByRole("button", { name: "ログイン", exact: true }).click();
  }
  await ack.click();
  await expect(page.locator("#result")).toContainText("ACK を受け付けました");
  await page.getByText("工程図を開く").click();
  await tic.click();
  await popup
    .locator('[data-faceplate-number="sv"]')
    .getByRole("button", { expanded: false })
    .click();
  const sv = popup.locator("[data-operation-slot='sv']");
  await expect(sv.getByRole("textbox")).toBeEnabled();
  await expect(popup).not.toContainText("ログインなしで書込みできます");
  await expect(banner).toContainText("警報 1 件（未確認 1 件）");
  await sv.getByRole("textbox").fill("81");
  await sv.getByRole("button", { name: "設定", exact: true }).click();
  const sent = page.waitForResponse(
    (r) => r.request().postData()?.includes('"command":"write"'),
    { timeout: 5000 },
  );
  await page
    .getByRole("dialog", { name: "操作の確認" })
    .getByRole("button", { name: "実行" })
    .click();
  const write = await sent;
  expect(write.status()).toBe(200);
  expect(await write.json()).toMatchObject({ outcome: "ok", auditId: 7 });
  // The history part on the diagram takes the write up without being asked.
  const operator = (anonymous ? "未ログイン" : "editor") + "（[Web] Panel 1）";
  const written = page.locator('[data-event-list="operationHistory"]');
  await expect(written).toContainText("最新 1 件（札の記録を除く）");
  await expect(written).toContainText(operator);
  await expect(written).toContainText("TIC-01");
  // A direct out-of-range request must still be refused by the Runtime.
  const bad = write.request().postDataJSON();
  bad.request.expectedValue = 201;
  bad.request.input = "201";
  const denied = await page.evaluate(
    async (body) =>
      (
        await fetch("/api/v1/browser", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(body),
        })
      ).json(),
    bad,
  );
  expect(denied).toMatchObject({ outcome: "refused", reason: "out_of_range" });
  await page.keyboard.press("Escape");
  await page.getByText("監視一覧へ戻る").click();
  await page.locator("#operations").click();
  await expect(page.locator("#events")).toContainText(
    (anonymous ? "未ログイン" : "editor") +
      "（[Web] Panel 1） ／ TIC-01 ／ sv ／ 81 ／ 書込みました",
  );
} finally {
  await browser.close();
}
