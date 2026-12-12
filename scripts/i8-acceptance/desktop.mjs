// Windows / WebView2. Run from the repo root after pnpm build.
import { chromium, expect } from "@playwright/test";
import { spawn, execFileSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
  rmSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

if (process.platform !== "win32") throw Error("Windows only");
const tauri = resolve("apps/banto-scada/src-tauri");
const artifacts = execFileSync(
  "cargo",
  [
    "test",
    "--release",
    "--locked",
    "--features",
    "tauri/custom-protocol",
    "--no-run",
    "--message-format=json",
  ],
  {
    cwd: tauri,
    encoding: "utf8",
    maxBuffer: 32 * 1024 * 1024,
    stdio: ["ignore", "pipe", "inherit"],
  },
);
const desktop = artifacts
  .trim()
  .split(/\r?\n/)
  .map((line) => JSON.parse(line))
  .find(
    (a) =>
      a.executable && a.profile.test && a.target.name === "banto-scada-desktop",
  )?.executable;
if (!desktop) throw Error("no desktop test binary");
const root = mkdtempSync(resolve("target/i8-webview-"));
// Use only a disposable copy. Keep the sample's project and bit alarm IDs.
const project = JSON.parse(
  readFileSync("examples/process.project.json", "utf8"),
);
const bit = project.alarms.definitions.find((d) => d.source.kind === "bit");
const alarmId = bit.id;
project.alarms.definitions = [
  {
    id: alarmId,
    name: "炉 1 異常",
    enabled: true,
    severity: "high",
    source: { kind: "bit", tag: "line1.fast.alarm", activeWhen: true },
  },
];
project.screens[0].objects.push({
  id: "0199f6aa-0000-7000-8000-00000000a903",
  order: 903,
  x: 860,
  y: 25,
  width: 72,
  height: 32,
  rotation: 0,
  shape: {
    type: "alarmBadge",
    alarmId,
    text: "ALM",
    style: { fontSize: 14, fontWeight: "bold" },
  },
});
writeFileSync(join(root, "process.project.json"), JSON.stringify(project));
const signal = (name) => writeFileSync(join(root, name), "", { flag: "wx" });
const env = { ...process.env, I8_DESKTOP: root };
const server = spawn(
  "pwsh",
  ["-NoProfile", "-File", "scripts/i8-acceptance/run.ps1", "-Desktop"],
  { env, stdio: "inherit", windowsHide: true },
);
let app, browser, page;
async function waitFile(name) {
  const file = join(root, name);
  for (let i = 0; i < 900; i++) {
    if (existsSync(file)) return file;
    if (server.exitCode !== null || (app && app.exitCode !== null))
      throw Error("process stopped before " + name);
    await delay(100);
  }
  throw Error("timeout: " + name);
}
async function exited(child) {
  for (let i = 0; i < 200 && child.exitCode === null; i++) await delay(100);
  if (child.exitCode !== 0) throw Error("child exit: " + child.exitCode);
}
async function exercise(p) {
  p.setDefaultTimeout(15000);
  const check = expect.configure({ timeout: 15000 });
  const openList = () =>
    p
      .getByRole("button", { name: "アラーム一覧", exact: true })
      .first()
      .click();
  await openList();
  const dialog = p.getByRole("dialog", { name: "アラーム一覧" });
  const row = dialog.locator(`[data-alarm-row="${alarmId}"]`);
  const all = dialog.getByRole("button", { name: "すべて ACK", exact: true });
  await check(dialog).toBeVisible();
  const banner = p.locator("[data-alarm-banner]");
  const badge = p.locator("[data-alarm-badge]");
  const state = async (value) =>
    check(badge).toHaveAttribute("data-alarm-state", value);
  await state("normal");
  await check(p.locator("[data-runtime-alarm]")).toHaveCount(0);
  await check(banner).toHaveAttribute("data-alarm-banner-kind", "none");
  signal("raise");
  await state("activeUnacked");
  await check(banner).toHaveAttribute("data-alarm-banner-kind", "alarm");
  await check(banner.locator("[data-alarm-banner-main]")).toContainText(
    "炉 1 異常",
  );
  await check(row).toHaveAttribute("data-alarm-state", "activeUnacked");
  const buzzer = dialog.locator("[data-alarm-buzzer]");
  await check(buzzer).toContainText("鳴っています");
  await dialog.getByRole("button", { name: "ブザー停止", exact: true }).click();
  await check(buzzer).toContainText("停止中");
  await check(row).toHaveAttribute("data-alarm-state", "activeUnacked");
  signal("return");
  await check(row).toHaveAttribute("data-alarm-state", "returnedUnacked");
  await state("returnedUnacked");
  console.log("PASS same-project banner, badge, occurrence and return");
  await all.click();
  const login = p.getByRole("dialog", { name: "SCADA の確認者" });
  await login.getByLabel("利用者名").fill("op1");
  await login.getByLabel("パスワード").fill("op1-password-1");
  await login.getByRole("button", { name: "ログイン", exact: true }).click();
  await check(dialog.locator("[data-alarm-session]")).toContainText("op1");
  await check(row).toHaveAttribute("data-alarm-state", "returnedUnacked");
  signal("signed-in");
  await waitFile("logged-out");
  signal("confirm");
  await all.click();
  await waitFile("acked");
  await check(row).toHaveCount(0);
  await state("normal");
  await check(banner).toHaveAttribute("data-alarm-banner-kind", "none");
  await dialog.getByRole("tab", { name: "履歴" }).click();
  const history = dialog.getByRole("table", { name: "警報の履歴" });
  await check(history).toContainText("op1");
  await check(history).toContainText("I8-WebView");
  await check(history).toContainText("SCADA 申告");
  await check(history).not.toContainText("個人 ID なし");
  console.log("PASS independent logout, personal ACK and terminal history");
  await dialog.getByRole("tab", { name: "現在" }).click();
  signal("cut");
  const reason = dialog.locator("[data-alarm-engine-row]");
  await check(reason).toContainText("scada-server に接続できません");
  await check(all).toBeDisabled();
  await state("unknown");
  signal("resume");
  await state("activeUnacked");
  await check(row).toHaveAttribute("data-alarm-state", "activeUnacked");
  await check(all).toBeEnabled();
  await check(dialog.locator("[data-alarm-session]")).toHaveCount(0);
  await check(buzzer).toContainText("鳴っています");
  await dialog.getByRole("button", { name: "ブザー停止", exact: true }).click();
  signal("verified");
  console.log("PASS disconnect and automatic resubscription");
  await dialog.getByRole("button", { name: "閉じる", exact: true }).click();
  await check(dialog).toBeHidden();
  signal("closed");
  await waitFile("cycle");
  await state("returnedUnacked");
  await openList();
  await dialog.getByRole("tab", { name: "履歴" }).click();
  const events = (kind) =>
    history.getByRole("cell", { name: kind, exact: true });
  await check(events("再発生")).toHaveCount(1);
  await check(events("復帰")).toHaveCount(3);
  await check(events("確認（ACK）")).toHaveCount(1);
  signal("history");
  console.log(
    "PASS history after list was closed during recurrence and return",
  );
}
try {
  await waitFile("port");
  app = spawn(
    desktop,
    [
      "--exact",
      "--ignored",
      "--nocapture",
      "server::desktop_acceptance::shared_runtime",
    ],
    {
      cwd: tauri,
      windowsHide: true,
      stdio: "inherit",
      env: {
        ...env,
        LOCALAPPDATA: root,
        APPDATA: join(root, "roaming"),
        WEBVIEW2_USER_DATA_FOLDER: join(root, "wv"),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
          "--remote-debugging-port=0 --remote-debugging-address=127.0.0.1",
      },
    },
  );
  const active = await waitFile("wv/EBWebView/DevToolsActivePort");
  const port = Number(readFileSync(active, "utf8").split(/\r?\n/)[0]);
  browser = await chromium.connectOverCDP("http://127.0.0.1:" + port, {
    timeout: 15000,
  });
  const context = browser.contexts()[0];
  page =
    context.pages()[0] ??
    (await context.waitForEvent("page", { timeout: 15000 }));
  await page.waitForURL(/^https?:\/\/tauri\.localhost\/runtime\.html/, {
    timeout: 15000,
  });
  await exercise(page);
  await exited(server);
} catch (error) {
  if (page)
    console.error(
      (
        await page
          .locator("body")
          .innerText({ timeout: 1500 })
          .catch(() => "")
      ).slice(0, 1100),
    );
  throw error;
} finally {
  if (browser) await browser.close();
  if (app && app.exitCode === null) {
    execFileSync(
      "pwsh",
      [
        "-NoProfile",
        "-Command",
        "$p=Get-Process -Id " +
          app.pid +
          " -ErrorAction SilentlyContinue; if ($p -and $p.Path -eq $env:I8_EXE) { $null=$p.CloseMainWindow() }",
      ],
      { windowsHide: true, env: { ...env, I8_EXE: desktop } },
    );
  }
  if (server.exitCode === null) signal("cancel");
  try {
    if (app) await exited(app);
    await exited(server).catch(() => {});
  } finally {
    if ((!app || app.exitCode !== null) && server.exitCode !== null)
      rmSync(root, { recursive: true, maxRetries: 5, retryDelay: 500 });
  }
}
