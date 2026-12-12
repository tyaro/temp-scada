// Same Runtime checks on the two local windows and on a separate Wi-Fi peer.
import { execFileSync, spawn } from "node:child_process";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { createRequire } from "node:module";

export function closeWindow(pid, exe) {
  if (!Number.isSafeInteger(pid) || pid < 1) throw Error("test PID");
  execFileSync(
    process.env.I8_PWSH || "pwsh",
    [
      "-NoProfile",
      "-Command",
      "$p=Get-Process -Id " +
        pid +
        " -ErrorAction SilentlyContinue; if ($p -and $p.Path -eq $env:I8_EXE) { $null=$p.CloseMainWindow() }",
    ],
    { windowsHide: true, env: { ...process.env, I8_EXE: exe } },
  );
}

async function wait(test, what, timeout = 90000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    if (await test()) return;
    await delay(150);
  }
  throw Error("timeout " + what);
}
export async function connect(chromium, dir, editor = false) {
  const file = join(dir, "wv/EBWebView/DevToolsActivePort");
  await wait(() => existsSync(file), "WebView2 port");
  const port = Number(readFileSync(file, "utf8").split(/\r?\n/)[0]);
  const browser = await chromium.connectOverCDP("http://127.0.0.1:" + port, {
    timeout: 15000,
  });
  try {
    const context = browser.contexts()[0];
    const p =
      context.pages()[0] ??
      (await context.waitForEvent("page", { timeout: 30000 }));
    await p.waitForURL(
      editor
        ? /^https?:\/\/tauri\.localhost\/(index\.html)?$/
        : /^https?:\/\/tauri\.localhost\/runtime\.html/,
      {
        timeout: 45000,
      },
    );
    return { browser, p };
  } catch (e) {
    await browser.close();
    throw e;
  }
}

async function view(p) {
  p.setDefaultTimeout(30000);
  await p
    .getByRole("button", { name: "アラーム一覧", exact: true })
    .first()
    .click();
  const dialog = p.getByRole("dialog", { name: "アラーム一覧" });
  const row = dialog.locator("[data-alarm-row]");
  const badge = p.locator("[data-alarm-badge]");
  const banner = p.locator("[data-alarm-banner]");
  const buzzer = dialog.locator("[data-alarm-buzzer]");
  const state = async (value) => {
    await wait(
      async () => (await badge.getAttribute("data-alarm-state")) === value,
      "badge " + value,
    );
    if (value === "normal") {
      await wait(
        async () =>
          (await row.count()) === 0 &&
          (await banner.getAttribute("data-alarm-banner-kind")) === "none",
        "normal",
      );
    } else {
      await wait(
        async () => (await row.getAttribute("data-alarm-state")) === value,
        "list " + value,
      );
    }
  };
  await dialog.waitFor();
  await state("normal");
  if (await p.locator("[data-runtime-alarm]").count())
    throw Error("local alarm notice");
  return { dialog, state, buzzer, banner };
}
async function active(v) {
  await v.state("activeUnacked");
  await v.banner
    .locator("[data-alarm-banner-main]")
    .filter({ hasText: "炉 1 異常" })
    .waitFor();
  await v.buzzer.filter({ hasText: "鳴っています" }).waitFor();
}
async function history(v) {
  await v.state("normal");
  await v.dialog.getByRole("tab", { name: "履歴" }).click();
  const table = v.dialog.getByRole("table", { name: "警報の履歴" });
  for (const label of ["op1", "I8-WebView", "SCADA 申告"])
    await table.filter({ hasText: label }).waitFor();
  if ((await table.innerText()).includes("個人 ID なし"))
    throw Error("missing subject");
}
export async function shared(p, mark) {
  const v = await view(p);
  mark("ready");
  await active(v);
  await v.dialog
    .getByRole("button", { name: "ブザー停止", exact: true })
    .click();
  await v.buzzer.filter({ hasText: "停止中" }).waitFor();
  mark("silent");
  await v.state("returnedUnacked");
  const all = v.dialog.getByRole("button", { name: "すべて ACK", exact: true });
  await p.getByRole("button", { name: "個人でログイン" }).click();
  const login = p.getByRole("dialog", { name: "SCADA の確認者" });
  await login.getByLabel("利用者名").fill("op1");
  await login.getByLabel("パスワード").fill("op1-password-1");
  await login.getByRole("button", { name: "ログイン", exact: true }).click();
  await v.dialog
    .locator("[data-alarm-session]")
    .filter({ hasText: "op1" })
    .waitFor();
  await all.click();
  await history(v);
  mark("history");
  console.log("PASS shared WebView2, alarm, silence, personal ACK and history");
}
export async function embedded(p, peerReady, signal, tray) {
  const v = await view(p);
  await peerReady("ready");
  if (tray) await tray.hide();
  // Do not sound the alarm while waiting for a person to find the tray icon.
  if (tray?.attended) await tray.restore();
  signal("raise");
  await peerReady("silent");
  if (tray && !tray.attended) await tray.restore();
  await active(v);
  await v.buzzer.filter({ hasText: "鳴っています" }).waitFor();
  if (tray?.attended) await delay(3000);
  await v.dialog
    .getByRole("button", { name: "ブザー停止", exact: true })
    .click();
  await v.buzzer.filter({ hasText: "停止中" }).waitFor();
  signal("return");
  await v.state("returnedUnacked");
  await peerReady("history");
  await history(v);
  console.log(
    "PASS embedded WebView2, independent buzzer and matching ACK history",
  );
}

// Peer entry point. Use a fresh, verified local copy, never the network share.
export async function remote(dir, ip, pin, markers, playwright) {
  const { chromium } = createRequire(import.meta.url)(playwright);
  const desktop = join(dir, "desktop.exe");
  for (const [name, value] of Object.entries({
    address: ip,
    pin,
    port: "18735",
  }))
    writeFileSync(join(dir, name), value, { flag: "wx" });
  const app = spawn(
    desktop,
    [
      "--exact",
      "--ignored",
      "--nocapture",
      "server::desktop_acceptance::shared_runtime",
    ],
    {
      cwd: dir,
      windowsHide: true,
      stdio: "inherit",
      env: {
        ...process.env,
        I8_DESKTOP: dir,
        LOCALAPPDATA: dir,
        APPDATA: join(dir, "roaming"),
        WEBVIEW2_USER_DATA_FOLDER: join(dir, "wv"),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
          "--remote-debugging-port=0 --remote-debugging-address=127.0.0.1",
      },
    },
  );
  let browser;
  try {
    const number = join(dir, "number");
    await wait(() => {
      if (app.exitCode !== null) throw Error("desktop stopped before pairing");
      return existsSync(number);
    }, "pairing");
    console.log("PAIR " + readFileSync(number, "utf8").trim());
    await wait(
      () => {
        if (app.exitCode !== null)
          throw Error("desktop stopped before approval");
        return existsSync(join(dir, "wv/EBWebView/DevToolsActivePort"));
      },
      "approval",
      170000,
    );
    const connected = await connect(chromium, dir);
    browser = connected.browser;
    await shared(connected.p, (name) =>
      writeFileSync(join(markers, name), "", { flag: "wx" }),
    );
  } finally {
    if (browser) await browser.close();
    if (app.exitCode === null) closeWindow(app.pid, desktop);
    await wait(() => app.exitCode !== null, "window exit", 20000);
    if (app.exitCode !== 0) throw Error("peer exit " + app.exitCode);
  }
}

if (process.argv[2] === "--peer") {
  const [, , , ip, pin, markers, playwright] = process.argv;
  if (!ip || !pin || !markers || !playwright)
    throw Error(
      "expected address, pin, marker directory and Playwright module",
    );
  await remote(process.cwd(), ip, pin, markers, playwright);
}
