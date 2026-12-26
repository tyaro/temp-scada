// Windows / WebView2. Run from the repo root after pnpm build.
import {
  auditOutput,
  checkProfile,
  checkText,
  rejectedPassword,
  sessionShown,
} from "./privacy.mjs";
import { prepareEditors, editorConflict, releaseEditor } from "./editors.mjs";
import { closeWindow, connect, embedded, shared } from "./dual.mjs";
import { browserTerminal, labelScreens, prepareLabels } from "./labels.mjs";
import { chromium, expect } from "@playwright/test";
import { spawn, execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
  rmSync,
} from "node:fs";
import { join, resolve } from "node:path";
import { createHash } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";

if (process.platform !== "win32") throw Error("Windows only");
const tauri = resolve("apps/banto-scada/src-tauri");
const stock = process.argv.includes("--release-editor");
if (stock && (process.argv.length !== 3 || process.env.I8_WIFI_PAIR))
  throw Error("use --release-editor alone");
if (stock)
  execFileSync(
    "pwsh",
    [
      "-NoProfile",
      "-Command",
      "if (Get-Process -Name banto-scada-desktop -ErrorAction SilentlyContinue) { throw 'Close Editor and Runtime before testing' }",
    ],
    { windowsHide: true },
  );
const artifacts = stock
  ? null
  : execFileSync(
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
const desktop = stock
  ? join(tauri, "target/release/banto-scada-desktop.exe")
  : artifacts
      .trim()
      .split(/\r?\n/)
      .map((line) => JSON.parse(line))
      .find(
        (a) =>
          a.executable &&
          a.profile.test &&
          a.target.name === "banto-scada-desktop",
      )?.executable;
if (!desktop || !existsSync(desktop)) throw Error("no desktop test binary");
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
const labels = process.argv.includes("--labels");
if (labels && process.argv.length !== 3) throw Error("use --labels alone");
if (labels) prepareLabels(root, project, alarmId);
writeFileSync(join(root, "process.project.json"), JSON.stringify(project));
// Package only public test inputs and the test executable. Never copy a
// started profile or the embedded server's enrollment to the other PC.
if (process.argv.includes("--pack-peer")) {
  const bundle = root + ".zip";
  try {
    copyFileSync(desktop, join(root, "desktop.exe"));
    copyFileSync(
      new URL("./dual.mjs", import.meta.url),
      join(root, "dual.mjs"),
    );
    execFileSync(
      "pwsh",
      [
        "-NoProfile",
        "-Command",
        "Compress-Archive -LiteralPath 'desktop.exe','dual.mjs','process.project.json' -DestinationPath $env:I8_ZIP",
      ],
      { cwd: root, windowsHide: true, env: { ...process.env, I8_ZIP: bundle } },
    );
    console.log("Archive", bundle);
    for (const [label, path] of [
      ["ZIP", bundle],
      ["EXE", desktop],
    ])
      console.log(
        label,
        createHash("sha256").update(readFileSync(path)).digest("hex"),
      );
    console.log("Server executable", desktop);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
  process.exit(0);
}
const signal = (name) => writeFileSync(join(root, name), "", { flag: "wx" });
const env = { ...process.env, I8_DESKTOP: root };
delete env.I8_RELEASE_EDITOR;
if (stock) {
  env.I8_RELEASE_EDITOR = "1";
  env.LOCALAPPDATA = root;
  env.APPDATA = join(root, "roaming");
}
const attended = process.argv.includes("--attended");
delete env.I8_ATTENDED;
if (attended) {
  if (
    ["--wifi", "--editors", "--tray", "--pending"].some((arg) =>
      process.argv.includes(arg),
    )
  )
    throw Error("use --attended separately on loopback");
  env.I8_ATTENDED = "1";
}
const pending = process.argv.includes("--pending");
delete env.I8_PENDING;
if (pending) {
  if (process.argv.includes("--wifi"))
    throw Error("use --pending on loopback only");
  env.I8_PENDING = "1";
}
const editors = process.argv.includes("--editors");
delete env.I8_EDITORS;
if (editors) {
  if (
    ["--tray", "--dual", "--wifi", "--pending"].some((arg) =>
      process.argv.includes(arg),
    )
  )
    throw Error("use --editors separately");
  env.I8_EDITORS = "1";
  prepareEditors(root, project);
}
const tray = attended || process.argv.includes("--tray");
const dual = labels || pending || tray || process.argv.includes("--dual");
delete env.I8_LABELS;
if (labels) env.I8_LABELS = "1";
const wifi = process.argv.includes("--wifi");
delete env.I8_EMBEDDED_EXE;
delete env.I8_WIFI_PAIR;
delete env.I8_TRAY;
if (tray) env.I8_TRAY = "1";
if (dual || editors) env.I8_EMBEDDED_EXE = desktop;
if (wifi) {
  if (!dual || !process.env.I8_WIFI_PAIR || !process.env.I8_MARKERS)
    throw Error("missing Wi-Fi parameters");
  if (
    !existsSync(process.env.I8_MARKERS) ||
    ["ready", "silent", "history"].some((name) =>
      existsSync(join(process.env.I8_MARKERS, name)),
    )
  )
    throw Error("use a fresh marker directory");
  env.I8_WIFI_PAIR = process.env.I8_WIFI_PAIR;
}
const audit = dual ? null : auditOutput();
const stdio = audit ? ["ignore", "pipe", "pipe"] : "inherit";
const server = spawn(
  "pwsh",
  [
    "-NoProfile",
    "-File",
    "scripts/i8-acceptance/run.ps1",
    "-Desktop",
    ...(process.env.I8_INDUSTRIAL
      ? ["-Industrial", process.env.I8_INDUSTRIAL]
      : []),
  ],
  { env, stdio, windowsHide: true },
);
audit?.child(server);
let app, browser, page, local;
async function waitFile(name) {
  const file = join(root, name);
  for (let i = 0; i < (wifi ? 4800 : 900); i++) {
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
  const all = dialog.getByRole("button", { name: /^表示中の \d+ 件を ACK$/ });
  await check(dialog).toBeVisible();
  const banner = p.locator("[data-alarm-banner]");
  const badge = p.locator("[data-alarm-badge]");
  const state = async (value) =>
    check(badge).toHaveAttribute("data-alarm-state", value);
  await state("normal");
  await check(p.locator("[data-runtime-alarm]")).toHaveCount(0);
  await check(banner).toHaveAttribute("data-alarm-banner-kind", "none");
  signal("tag-unavailable");
  await state("unavailable");
  const unavailable = banner.locator("[data-alarm-banner-unavailable]");
  await check(unavailable).toContainText("評価不能 1 件");
  await check(dialog.locator("[data-alarm-engine-row]")).toHaveCount(0);
  await check(row).toContainText(/更新停止|不良/);
  await check(all).toBeDisabled();
  signal("raise");
  await state("activeUnacked");
  await check(unavailable).toHaveCount(0);
  await check(row.locator("[data-changed-while-unavailable]")).toBeVisible();
  console.log(
    "PASS condition unavailability and marked recovery while monitoring stayed active",
  );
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
  await check(banner.locator("[data-alarm-banner-main]")).toContainText("復帰");
  console.log("PASS same-project banner, badge, occurrence and return");
  await p.getByRole("button", { name: "個人でログイン" }).click();
  const login = p.getByRole("dialog", { name: "SCADA の確認者" });
  await login.getByLabel("利用者名").fill("op1");
  const password = login.getByLabel("パスワード");
  await password.fill(rejectedPassword);
  await login.getByRole("button", { name: "ログイン", exact: true }).click();
  await login.getByRole("alert").waitFor();
  checkText(await p.locator("body").innerText());
  await check(login.getByRole("alert")).toHaveText(
    "利用者名かパスワードが違います。",
  );
  if (await password.inputValue())
    throw Error("failed login retained password");
  await sessionShown(p, false);
  console.log("PASS failed login cleared input and exposed no credential");
  await password.fill("op1-password-1");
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
  await check(history).toContainText("評価不能の開始");
  await check(history).toContainText("評価不能の終了");
  await check(history).not.toContainText("個人 ID なし");
  console.log("PASS independent logout, personal ACK and terminal history");
  await dialog.getByRole("tab", { name: "現在" }).click();
  await sessionShown(p, true);
  checkText(await p.locator("body").innerText());
  signal("cut");
  const reason = dialog.locator("[data-alarm-engine-row]");
  await check(reason).toContainText("scada-server に接続できません");
  await check(all).toBeDisabled();
  await state("unknown");
  checkText(await p.locator("body").innerText());
  await sessionShown(p, false);
  await dialog.getByRole("button", { name: "閉じる", exact: true }).click();
  await check(dialog).toBeHidden();
  await openList();
  await check(reason).toContainText("scada-server に接続できません");
  await sessionShown(p, false);
  signal("resume");
  await state("activeUnacked");
  await check(row).toHaveAttribute("data-alarm-state", "activeUnacked");
  await check(all).toBeEnabled();
  await check(dialog.locator("[data-alarm-session]")).toHaveCount(0);
  await check(buzzer).toContainText("鳴っています");
  await dialog.getByRole("button", { name: "ブザー停止", exact: true }).click();
  await p.getByRole("button", { name: "個人でログイン" }).click();
  await check(login).toBeVisible();
  if (await password.inputValue())
    throw Error("reopened login retained password");
  await login.getByRole("button", { name: "キャンセル", exact: true }).click();
  await check(login).toBeHidden();
  signal("verified");
  console.log(
    "PASS disconnected close, automatic resubscription and fresh personal login",
  );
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

  await dialog.getByRole("tab", { name: "現在" }).click();
  await state("activeUnacked");
  await p.getByRole("button", { name: "個人でログイン" }).click();
  await login.getByLabel("利用者名").fill("op1");
  await password.fill("op1-password-1");
  await login.getByRole("button", { name: "ログイン", exact: true }).click();
  await check(dialog.locator("[data-alarm-session]")).toContainText("op1");
  await all.click();
  await state("activeAcked");
  await check(row).toHaveAttribute("data-alarm-state", "activeAcked");
  await check(banner).toHaveAttribute("data-alarm-banner-kind", "alarm");
  await check(banner.locator("[data-alarm-banner-count]")).toContainText(
    "未確認 0 件",
  );
  signal("active-ack-shown");
  await state("normal");
  await check(banner).toHaveAttribute("data-alarm-banner-kind", "none");
  await check(row).toHaveCount(0);
  signal("active-ack-verified");
  console.log(
    "PASS active ACK and return on the shared banner, badge and list",
  );
}
async function pendingSwitch(embeddedPage, sharedPage) {
  const check = expect.configure({ timeout: 30000 });
  const heading = "切替保留・判定状態未確認";
  const open = async (p, shared) => {
    const entry = p.locator("[data-runtime-alarm-entry]");
    await check(entry).toHaveText("警報: " + heading);
    await entry.click();
    const list = p.getByRole("dialog", { name: "アラーム一覧" });
    await check(list.locator("[data-provisional-gate-heading]")).toHaveText(
      heading,
    );
    await check(list.locator("[data-provisional-gate-detail]")).toContainText(
      shared ? "サーバー端末で" : "「確かめ直す」",
    );
    await check(list).not.toContainText("判定停止");
    await check(list.locator("[data-provisional-gate-recheck]")).toHaveCount(
      shared ? 0 : 1,
    );
    await check(p.locator("[data-alarm-source-revert]")).toHaveCount(0);
    return { entry, list };
  };
  const [host, peer] = await Promise.all([
    open(embeddedPage, false),
    open(sharedPage, true),
  ]);
  console.log(
    "PASS pending switch in both Runtime windows, recheck only on host",
  );
  const recheck = host.list.locator("[data-provisional-gate-recheck]");
  const answer = host.list.locator("[data-provisional-gate-answer]");
  await recheck.click();
  await check(answer).toContainText(heading);
  for (const { entry, list } of [host, peer]) {
    await check(entry).toHaveText("警報: " + heading);
    await check(list.locator("[data-provisional-gate-heading]")).toHaveText(
      heading,
    );
    await check(list).not.toContainText("判定停止");
    await check(list.locator("[data-alarm-row]")).toHaveCount(0);
  }
  console.log("PASS offline recheck kept both windows pending");
  signal("resume-alarm");
  await recheck.click();
  await check(answer).toContainText("警報の元は警報サーバーです");
  for (const { entry, list } of [host, peer]) {
    await check(list.locator("[data-provisional-gate-heading]")).toHaveCount(0);
    await check(entry).not.toContainText(heading);
    await list.getByRole("button", { name: "閉じる", exact: true }).click();
    await check(list).toBeHidden();
  }
  console.log("PASS recheck cleared both pending notices");
}
async function runtime() {
  await waitFile("port");
  if (wifi) {
    console.log(
      "PIN",
      readFileSync(join(root, "pin"), "utf8"),
      "COMPARE",
      root,
    );
    await waitFile("number");
  } else if (labels) {
    ({ browser, page } = await browserTerminal(chromium, root));
  } else {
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
        stdio,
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
    audit?.child(app);
    const peer = await connect(chromium, root);
    browser = peer.browser;
    page = peer.p;
    audit?.page(page);
  }
  if (dual) {
    local = await connect(chromium, join(root, "embedded"));
    if (pending) await pendingSwitch(local.p, page);
    const markerDir = wifi ? process.env.I8_MARKERS : root;
    const ready = async (name) => {
      for (let i = 0; i < 900; i++) {
        if (existsSync(join(markerDir, name))) return;
        if (server.exitCode !== null) throw Error("fixture stopped");
        await delay(100);
      }
      throw Error("peer marker " + name);
    };
    const pid = Number(readFileSync(join(root, "embedded/pid"), "utf8"));
    const prompt = local.p.getByRole("dialog", {
      name: "他の端末へ server を提供中",
    });
    const trayActions = {
      attended,
      async hide() {
        closeWindow(pid, desktop);
        await expect(prompt).toContainText("つながらなくなります", {
          timeout: 15000,
        });
        await prompt
          .getByRole("button", { name: "やめる", exact: true })
          .click();
        await expect(prompt).toBeHidden();
        closeWindow(pid, desktop);
        await prompt
          .getByRole("button", { name: "トレイに残す", exact: true })
          .click();
        await waitFile("hidden");
        console.log(
          "PASS cancelled close, then hid the window with a tray icon",
        );
      },
      async restore() {
        if (attended) {
          console.log(
            "WAIT 通知領域の「temp-scada: 他の端末へ server を提供中」を左クリックしてください。復元後に試験ブザーが鳴ります。",
          );
          await waitFile("restored");
          console.log(
            "PASS embedded window visible again without automatic restore",
          );
          return;
        }
        signal("restore");
        await waitFile("restored");
        console.log(
          "PASS shared alarm while hidden and restored embedded window",
        );
      },
    };
    if (labels) await labelScreens(root, local.p, page, process.env.I8_SHOTS);
    else
      await Promise.all([
        embedded(local.p, ready, signal, tray ? trayActions : undefined),
        wifi ? undefined : shared(page, signal),
      ]);
    if (!labels) {
      signal("verified");
      await waitFile("confirmed");
    }
    const peerList =
      tray && page ? page.getByRole("dialog", { name: "アラーム一覧" }) : null;
    if (peerList) {
      await peerList.getByRole("tab", { name: "現在" }).click();
      await expect(peerList.locator("[data-alarm-row]")).toHaveAttribute(
        "data-alarm-state",
        "activeUnacked",
        { timeout: 30000 },
      );
    }
    closeWindow(pid, desktop);
    // Stay attached until the embedded window has handled its close request.
    // A server that is still serving the LAN can ask whether to keep serving.
    let answered = false;
    for (
      let i = 0;
      i < 200 && !local.p.isClosed() && server.exitCode === null;
      i++
    ) {
      if (!answered && (await prompt.isVisible().catch(() => false))) {
        await prompt
          .getByRole("button", { name: "終了する", exact: true })
          .click();
        answered = true;
        console.log("PASS confirmed exit of the isolated server");
      }
      if (!answered && i === 60 && !local.p.isClosed())
        closeWindow(pid, desktop);
      await delay(100);
    }
    if (!answered) throw Error("missing LAN exit prompt");
    await local.browser.close();
    local = undefined;
    if (tray && page) {
      const banner = page.locator("[data-alarm-banner]");
      await expect(banner).toHaveAttribute(
        "data-alarm-banner-kind",
        "unmonitored",
        { timeout: 30000 },
      );
      await expect(banner).toContainText("scada-server に接続できません");
      await expect(peerList.locator("[data-alarm-engine-row]")).toContainText(
        "scada-server に接続できません",
      );
      const lastReceived = peerList.locator("[data-alarm-row]");
      await expect(lastReceived).toHaveAttribute(
        "data-alarm-state",
        "activeUnacked",
      );
      await expect(lastReceived.getByRole("checkbox")).toBeDisabled();
      await expect(
        peerList.getByRole("button", { name: /^表示中の \d+ 件を ACK$/ }),
      ).toBeDisabled();
      console.log(
        "PASS shared Runtime marks monitoring unavailable, keeps the last alarm and disables ACK after server shutdown",
      );
    }
  } else await exercise(page);
}
try {
  if (stock) await releaseEditor(root, desktop, signal, waitFile, audit);
  else if (editors)
    await editorConflict(root, desktop, signal, waitFile, audit);
  else await runtime();
  await exited(server);
} catch (error) {
  checkText(String(error));
  throw error;
} finally {
  if (browser) await browser.close();
  if (local) await local.browser.close();
  if (app && app.exitCode === null) closeWindow(app.pid, desktop);
  if (server.exitCode === null && !existsSync(join(root, "cancel")))
    signal("cancel");
  try {
    if (app) await exited(app);
    await exited(server).catch(() => {});
    if (audit && server.exitCode !== null && (!app || app.exitCode !== null)) {
      await audit.finish();
      for (const slot of editors ? ["editor-a", "editor-b"] : [""]) {
        checkProfile(join(root, slot, "temp-scada"));
      }
      console.log(
        "PASS host profiles, process output and WebView2 console credential checks",
      );
    }
  } finally {
    if ((!app || app.exitCode !== null) && server.exitCode !== null)
      rmSync(root, { recursive: true, maxRetries: 5, retryDelay: 500 });
  }
}
