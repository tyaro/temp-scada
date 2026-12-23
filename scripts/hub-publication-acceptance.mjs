// Windows / WebView2. Run from the repo root after `pnpm build`:
//   node scripts/hub-publication-acceptance.mjs <banto-hub.exe>
// An isolated local-admin Hub (loopback, empty folder), then Editor and
// Runtime as separate processes sharing a test key store in the same folder.
// The key values are never printed.
import { chromium, expect as base } from "@playwright/test";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { connect } from "./i8-acceptance/dual.mjs";

if (process.platform !== "win32") throw Error("Windows only");
const source = process.argv[2];
if (!source || !existsSync(source)) throw Error("give the Hub executable");
const expect = base.configure({ timeout: 20000 });
const A = "mem.pub_a.counter";
const B = "mem.hid_b.counter";
const ID = "0199f6aa-0000-7000-8000-00000000b00";
const button = (scope, name) =>
  scope.getByRole("button", { name, exact: true });
const sha = (file) =>
  createHash("sha256").update(readFileSync(file)).digest("hex");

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
    cwd: resolve("apps/banto-scada/src-tauri"),
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    stdio: ["ignore", "pipe", "ignore"],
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

const root = mkdtempSync(resolve("target/hub-publication-"));
const shots = join(root, "evidence");
mkdirSync(shots);
const lines = [];
function say(text) {
  const line = `${new Date().toISOString()} ${text}`;
  lines.push(line);
  console.log(line);
}
const pass = (item, text) => say(`PASS ${item} ${text}`);

const project = JSON.parse(
  readFileSync("examples/tag-binding.project.json", "utf8"),
);
project.manifest.name = "Hub publication acceptance";
const template = project.screens[0].objects.find(
  (o) => o.shape.type === "text",
);
const text = (n, y, tag) => ({
  ...structuredClone(template),
  id: ID + n,
  order: n,
  y,
  shape: { ...structuredClone(template.shape), binding: { externalName: tag } },
});
project.screens[0].objects = [text(1, 70, A), text(2, 170, B)];
writeFileSync(join(root, "hub.project.json"), JSON.stringify(project));

const port = await new Promise((done, fail) => {
  const s = createServer().once("error", fail);
  s.listen(0, "127.0.0.1", () => {
    const { port } = s.address();
    s.close(() => done(port));
  });
});
const url = `http://127.0.0.1:${port}`;
const exe = join(root, "banto-hub.exe");
copyFileSync(source, exe);
const profile = join(root, "hub/profiles/acceptance");
for (const name of ["config", "data"])
  mkdirSync(join(profile, name), { recursive: true });
const clean = Object.fromEntries(
  Object.entries(process.env).filter(
    ([k]) => !k.startsWith("BANTO_") && k !== "PORT",
  ),
);
const log = openSync(join(root, "hub.log"), "a");
const startHub = () =>
  spawn(exe, [], {
    env: {
      ...clean,
      BANTO_HUB_ROOT: join(root, "hub"),
      BANTO_HUB_PROFILE: "acceptance",
      BANTO_DB: join(profile, "config/hub.sqlite3"),
      BANTO_HUB_DATA: join(profile, "data"),
      BANTO_BIND: "127.0.0.1",
      PORT: String(port),
    },
    stdio: ["ignore", log, log],
    windowsHide: true,
  });
let hub = startHub();

let token;
async function api(method, path, body) {
  const response = await fetch(url + path, {
    method,
    headers: {
      "X-Banto-Client": "banto",
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await response.text();
  if (!response.ok)
    throw Error(`${method} ${path}: ${response.status} ${raw.slice(0, 300)}`);
  return raw ? JSON.parse(raw) : {};
}
const keys = async () =>
  (await api("GET", "/api/api-keys")).map((k) => ({
    id: k.id,
    name: k.name,
    mode: k.mode,
    scopes: k.scopes,
    revoked: !!k.revokedAt,
    prefix: k.keyPrefix ?? k.prefix,
  }));
const publish = (group, rest) =>
  api("PUT", `/api/collection-groups/${group}/publication`, {
    rest,
    grpc: true,
    mcp: true,
    mqtt: true,
    opcua: true,
  });

let app;
async function open(mode) {
  rmSync(join(root, "wv/EBWebView/DevToolsActivePort"), { force: true });
  const out = openSync(join(root, `${mode}.log`), "a");
  const child = spawn(
    desktop,
    [
      "server::desktop_acceptance::hub_publication",
      "--exact",
      "--ignored",
      "--nocapture",
    ],
    {
      cwd: root,
      env: {
        ...clean,
        HUB_ACCEPT: root,
        HUB_ACCEPT_MODE: mode,
        LOCALAPPDATA: root,
        APPDATA: join(root, "roaming"),
        WEBVIEW2_USER_DATA_FOLDER: join(root, "wv"),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=0",
      },
      stdio: ["ignore", out, out],
    },
  );
  app = { child };
  const { browser, p } = await connect(chromium, root, mode === "editor");
  p.setDefaultTimeout(20000);
  app = { child, browser, p };
  return p;
}
async function close() {
  if (!app) return;
  const { child, browser } = app;
  app = undefined;
  // The window's own close, so that the host shuts down as in use.
  if (child.exitCode === null)
    try {
      execFileSync("taskkill", ["/PID", String(child.pid)], {
        stdio: "ignore",
        windowsHide: true,
      });
    } catch {}
  for (let i = 0; i < 100 && child.exitCode === null; i++) await delay(100);
  if (child.exitCode === null) {
    say("note: the window did not close by itself; its process was ended");
    child.kill();
    for (let i = 0; i < 50 && child.exitCode === null; i++) await delay(100);
  }
  await browser?.close().catch(() => {});
}
const shot = (p, name) => p.screenshot({ path: join(shots, name + ".png") });
const value = (p, n) =>
  p.locator(`[data-object-id="${ID}${n}"]:visible`).first();
// The counters are 1000.. for A and 5000.. for B: never mixed up.
const shown = async (p, n) =>
  (await value(p, n).locator("text").last().textContent()).trim();
async function reads(p) {
  await expect(value(p, 1)).toHaveText(/1\d{3}/);
  const before = await shown(p, 1);
  // A Good value must move on, not stay as the last one shown.
  await expect
    .poll(async () => Number(await shown(p, 1)))
    .toBeGreaterThan(Number(before));
  await expect(value(p, 1)).toHaveText(/1\d{3}/);
  expect(await p.locator("body").innerText()).not.toMatch(/\b5\d{3}\b/);
  return `A=${before} -> ${await shown(p, 1)}, B=${await shown(p, 2)}`;
}
async function connectEditor(p, address) {
  const details = p.locator("details.hub-connection");
  if (!(await details.evaluate((d) => d.open)))
    await details.locator("summary").click();
  if (address) await p.locator("#hub-endpoint").fill(address);
  await button(details, "接続").click();
  await expect(
    details.locator('.hub-popover > p[role="status"]').first(),
  ).toHaveText(/Hub接続済み/);
  const status = await details
    .locator('.hub-popover > p[role="status"]')
    .first()
    .innerText();
  return status;
}
async function openProject(p) {
  await button(p, "編集").click();
  await p.keyboard.press("Control+o");
  await expect(p.getByTestId("project-status")).toContainText("読み込みました");
}

let stopping = false;
// The Hub is stopped on purpose: the writer waits.
let hubDown = false;
async function hubAnswers() {
  for (let i = 0; ; i++) {
    if (hub.exitCode !== null) throw Error("Hub exited");
    try {
      if ((await fetch(url + "/api/v1/openapi.json")).ok) return;
    } catch {}
    if (i > 300) throw Error("Hub did not start");
    await delay(200);
  }
}
/** Stops the Hub while `p` reads, then starts it again; `badge` shows both. */
async function hubOutage(p, badge, name) {
  await expect(badge).toHaveText(/\d 件/);
  hubDown = true;
  await delay(1000);
  hub.kill();
  await expect(badge).toContainText("再接続中");
  await expect(value(p, 1)).toContainText("未接続");
  // It must last through the retries, with no value left.
  for (let i = 0; i < 20; i++) {
    await expect(badge).toContainText("再接続中");
    await expect(value(p, 1)).not.toHaveText(/1\d{3}$/);
    await delay(400);
  }
  await shot(p, name);
  hub = startHub();
  await hubAnswers();
  token = undefined;
  token = (await api("POST", "/api/auth/grant/localAdmin", {})).token;
  await api("POST", "/api/collection/start", {});
  hubDown = false;
  await expect(badge).toHaveText(/\d 件/, { timeout: 60000 });
  return reads(p);
}
let writer;
try {
  await hubAnswers();
  say(`Hub ${sha(exe)} on ${url}`);
  say(
    `SCADA ${execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim()} test binary ${sha(desktop)}`,
  );
  token = (await api("POST", "/api/auth/grant/localAdmin", {})).token;
  const mem = (await api("GET", "/api/plc-connections")).find(
    (c) => c.name === "mem",
  );
  const groups = {};
  const tags = [];
  for (const [name, start] of [
    ["pub_a", 1000],
    ["hid_b", 5000],
  ]) {
    const g = await api("POST", "/api/collection-groups", {
      name,
      plcConnectionId: mem.id,
      periodMs: 500,
      enabled: true,
      defaultWritable: true,
    });
    groups[name] = g.id;
    const t = await api("POST", "/api/tags", {
      name: "counter",
      collectionGroupId: g.id,
      address: "",
      dataType: "f32",
      enabled: true,
      writable: true,
      tagKind: "internal",
      retain: false,
    });
    tags.push({ id: t.id, start });
  }
  await publish(groups.hid_b, false);
  await api("POST", "/api/collection/start", {});
  const writeErrors = [];
  // Values come from the Hub's own admin write: no extra API key.
  writer = (async () => {
    for (let n = 0; !stopping; n = (n + 1) % 900) {
      while (hubDown && !stopping) await delay(100);
      for (const t of tags)
        try {
          const target = await api("GET", `/api/tags/${t.id}/write-target`);
          await api("POST", `/api/tags/${t.id}/write`, {
            v: t.start + n,
            expectedTarget: target.expectedTarget ?? target.target,
          });
        } catch (e) {
          if (!stopping && !hubDown) writeErrors.push(String(e));
        }
      await delay(700);
    }
  })();
  await delay(2500);
  if (writeErrors.length) throw Error(writeErrors[0]);
  const all = await api("GET", "/api/values");
  say(
    "admin sees both groups: " +
      [A, B].every((t) => JSON.stringify(all).includes(t)),
  );
  expect(await keys()).toEqual([]);

  // 1, 2: Editor
  let p = await open("editor");
  await openProject(p);
  say("Editor: " + (await connectEditor(p, url)));
  const first = await keys();
  expect(first).toHaveLength(1);
  expect(first[0]).toMatchObject({ mode: "published", scopes: [] });
  await shot(p, "1-editor-connected");
  pass(1, `one key ${JSON.stringify(first[0])}`);

  await p.keyboard.press("Escape");
  await p.locator(`[data-object-id="${ID}1"]:visible`).first().click();
  await button(p, "タグを選択").first().click();
  const picker = p.getByRole("dialog", { name: "タグを選択", exact: true });
  await expect(picker).toBeVisible();
  const compatible = picker.getByLabel("互換タグのみ", { exact: true });
  if (await compatible.count()) await compatible.uncheck();
  await expect(picker.getByRole("treeitem", { name: /counter/ })).toHaveCount(
    1,
  );
  const tree = await picker.innerText();
  expect(tree).toContain("pub_a");
  expect(tree).not.toContain("hid_b");
  await shot(p, "2-editor-tag-list");
  await p.keyboard.press("Escape");
  await expect(picker).toBeHidden();
  await button(p, "表示プレビュー").click();
  const editorValues = await reads(p);
  await shot(p, "2-editor-values");
  pass(2, `list has pub_a only; ${editorValues}`);
  // 7: the Hub stops and comes back while Editor, then Runtime, reads
  const editorBack = await hubOutage(
    p,
    p.locator(".app-header .hub-summary-state"),
    "7-editor-hub-down",
  );
  await close();

  // 3: Runtime
  p = await open("runtime");
  const badge = p.locator("header [data-hub-status]");
  await expect(badge).toContainText("Hub 接続中（");
  const runtimeValues = await reads(p);
  expect(await keys()).toEqual(first);
  await shot(p, "3-runtime-values");
  pass(3, `${runtimeValues}; keys unchanged`);
  const runtimeBack = await hubOutage(p, badge, "7-runtime-hub-down");
  expect(await keys()).toEqual(first);
  pass(
    7,
    `warns while the Hub is down; Editor ${editorBack}; Runtime ${runtimeBack}; keys unchanged`,
  );

  // 6: unpublish and publish again while Runtime keeps reading
  await publish(groups.pub_a, false);
  await expect(value(p, 1)).not.toHaveText(/1\d{3}/);
  // The first change can be the reload itself: the state must last.
  await delay(5000);
  for (let i = 0; i < 10; i++) {
    await expect(value(p, 1)).toContainText("未解決");
    await expect(value(p, 1)).not.toHaveText(/1\d{3}/);
    await delay(300);
  }
  const gone = await shown(p, 1);
  await shot(p, "6-runtime-unpublished");
  await publish(groups.pub_a, true);
  const back = await reads(p);
  expect(await keys()).toEqual(first);
  await shot(p, "6-runtime-published-again");
  pass(6, `unpublished shows "${gone}", then ${back}; keys unchanged`);

  // 4: revoke; while running, then at the next start
  await api("POST", `/api/api-keys/${first[0].id}/revoke`, {});
  await expect(value(p, 1)).not.toHaveText(/1\d{3}/, { timeout: 60000 });
  await delay(10000);
  await expect(value(p, 1)).not.toHaveText(/1\d{3}/);
  say(
    `Runtime 10 s after the revocation shows "${await shown(p, 1)}": ` +
      (await p.locator("header.runtime-bar").innerText()).replace(/\s+/g, " "),
  );
  await shot(p, "4-runtime-revoked-running");
  const usable =
    /この窓を閉じ、Editor で Hub に接続してから Runtime を開き直してください/;
  // It must last through the server's retries.
  for (let i = 0; i < 10; i++) {
    await expect(p.locator("header [data-hub-status]")).toContainText(
      "Hub 未接続",
    );
    await expect(p.locator("[data-runtime-hub-message]")).toHaveText(usable);
    await expect(button(p.locator("header.runtime-bar"), "再接続")).toHaveCount(
      0,
    );
    await delay(500);
  }
  expect((await keys()).filter((k) => !k.revoked)).toEqual([]);
  say("the running window asks for Editor");
  await close();
  p = await open("runtime");
  await expect(p.locator("[data-runtime-hub-message]")).toHaveText(usable);
  await expect(value(p, 1)).not.toHaveText(/1\d{3}/);
  await delay(5000);
  await expect(p.locator("header [data-hub-status]")).toContainText(
    "Hub 未接続",
  );
  await expect(p.locator("[data-runtime-hub-message]")).toHaveText(usable);
  say("a window opened with the revoked key asks for Editor too");
  const revoked = await keys();
  expect(revoked).toHaveLength(1);
  expect(revoked[0]).toMatchObject({ id: first[0].id, revoked: true });
  await shot(p, "4-runtime-asks-editor");
  pass(4, `Runtime asks for Editor; keys ${JSON.stringify(revoked)}`);
  await close();

  // 5: the explicit reconnection in Editor
  p = await open("editor");
  await openProject(p);
  const details = p.locator("details.hub-connection");
  await expect(details.locator("summary")).toContainText("要確認");
  expect(await keys()).toHaveLength(1);
  say("Editor start with the revoked key issues nothing");
  say("Editor: " + (await connectEditor(p)));
  const second = (await keys()).filter((k) => !k.revoked);
  expect(second).toHaveLength(1);
  expect(second[0].id).not.toBe(first[0].id);
  expect(second[0]).toMatchObject({ mode: "published", scopes: [] });
  await p.keyboard.press("Escape");
  await button(p, "表示プレビュー").click();
  const editorAgain = await reads(p);
  await shot(p, "5-editor-reconnected");
  await close();
  p = await open("runtime");
  const runtimeAgain = await reads(p);
  expect((await keys()).filter((k) => !k.revoked)).toEqual(second);
  await shot(p, "5-runtime-again");
  pass(
    5,
    `new key ${JSON.stringify(second[0])}; Editor ${editorAgain}; Runtime opened anew ${runtimeAgain}`,
  );
  say(`keys at the end: ${JSON.stringify(await keys())}`);
  say(`write errors: ${writeErrors.length}`);
  say("PASS all");
} catch (error) {
  say("FAIL " + (error?.stack ?? error));
  if (app?.p) await shot(app.p, "failure").catch(() => {});
  process.exitCode = 1;
} finally {
  stopping = true;
  await close();
  await writer;
  hub.kill();
  for (let i = 0; i < 100 && hub.exitCode === null && !hub.signalCode; i++)
    await delay(100);
  // The key values and the Hub's data do not outlive the run.
  for (const name of ["keys.json", "hub", "wv", "temp-scada", "roaming"])
    try {
      rmSync(join(root, name), {
        recursive: true,
        force: true,
        maxRetries: 20,
        retryDelay: 250,
      });
    } catch (e) {
      say(`note: could not delete ${name}: ${e.code}`);
    }
  rmSync(exe, { force: true, maxRetries: 20, retryDelay: 250 });
  writeFileSync(join(root, "result.log"), lines.join("\n") + "\n");
  console.log("evidence", root);
}
