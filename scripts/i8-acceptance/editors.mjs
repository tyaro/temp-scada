import { spawn, execFileSync } from "node:child_process";
import { setTimeout as delay } from "node:timers/promises";
import { chromium, expect as base } from "@playwright/test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { sessionShown, checkText } from "./privacy.mjs";
import { closeWindow, connect } from "./dual.mjs";

const expect = base.configure({ timeout: 15000 });
const slots = ["editor-a", "editor-b"];
const button = (scope, name) =>
  scope.getByRole("button", { name, exact: true });
const file = (dir) => join(dir, "process.project.json");

export function prepareEditors(root, project) {
  for (const slot of slots) {
    const dir = join(root, slot);
    mkdirSync(dir);
    writeFileSync(file(dir), JSON.stringify(project), { flag: "wx" });
  }
}

async function loginAs(p, user) {
  const login = p.getByRole("dialog", {
    name: "警報サーバーへのログイン",
    exact: true,
  });
  await login.getByLabel("利用者名").fill(user);
  await login.getByLabel("パスワード").fill(user + "-password-1");
  await button(login, "ログイン").click();
}

async function prepare(p, dir, user, name, nativePid, provisional = false) {
  p.setDefaultTimeout(15000);
  await button(p, "編集").click();
  await p.keyboard.press("Control+o");
  if (nativePid)
    execFileSync(
      "pwsh",
      [
        "-NoProfile",
        "-File",
        "scripts/i8-acceptance/pick-project.ps1",
        String(nativePid),
        file(dir),
      ],
      { windowsHide: true, timeout: 25000 },
    );
  await expect(p.getByTestId("project-status")).toContainText("読み込みました");
  const bar = p.getByRole("menubar", { name: "Designer メニューバー" });
  if (await bar.isVisible())
    await bar.getByRole("menuitem", { name: "表示", exact: true }).click();
  else await button(p, "メニュー").click();
  await p.getByRole("menuitem", { name: "警報の定義", exact: true }).click();
  const panel = p.getByRole("region", { name: "警報サーバー", exact: true });
  if (provisional) {
    await expect(panel.locator("[data-alarm-apply-provisional]")).toBeVisible();
    await expect(button(panel, "警報サーバーへ適用")).toBeDisabled();
    return;
  }
  const revision = panel.locator("[data-alarm-apply-applied]");
  await expect(revision).toContainText("revision 1");
  await button(p, "炉 1 異常 を選ぶ").click();
  const form = p.getByRole("form", { name: "警報の定義の詳細" });
  await form.getByLabel("名前", { exact: true }).fill(name);
  await button(form, "警報の定義を適用").click();
  await p.keyboard.press("Control+s");
  await expect
    .poll(
      () =>
        JSON.parse(readFileSync(file(dir), "utf8")).alarms.definitions[0].name,
    )
    .toBe(name);
  const comparison = panel.locator("[data-alarm-apply-comparison]");
  await expect(comparison).toContainText("未適用の変更あり");
  const apply = button(panel, "警報サーバーへ適用");
  await apply.click();
  await loginAs(p, user);
  await expect(panel.locator("[data-alarm-session]")).toContainText(user);
  await apply.click();
  const confirm = p.getByRole("dialog", { name: /警報サーバーへ適用しますか/ });
  await expect(confirm).toBeVisible();
  return {
    send: button(confirm, "適用"),
    revision,
    comparison,
    panel,
    apply,
    message: panel.locator("[data-alarm-apply-message]"),
  };
}

export async function editorConflict(root, desktop, signal, waitFile, audit) {
  const windows = [];
  try {
    for (const slot of slots) {
      const dir = join(root, slot);
      await waitFile(slot + "/pid");
      windows.push({ ...(await connect(chromium, dir, true)), dir });
      audit.page(windows.at(-1).p);
    }
    const [first, second] = windows;
    const a = await prepare(first.p, first.dir, "eng", "炉 1 変更 A");
    const b = await prepare(second.p, second.dir, "eng2", "炉 1 変更 B");
    console.log(
      "PASS two saved Projects and independent confirmations from revision 1",
    );
    await a.send.click();
    await expect(a.message).toContainText("revision 2 を適用しました");
    await expect(a.comparison).toHaveText("同じ");
    await b.send.click();
    await expect(b.message).toContainText("ほかで適用されました");
    await expect(b.revision).toContainText("revision 2");
    await expect(b.comparison).toContainText("未適用の変更あり");
    const session = (panel) => panel.locator("[data-alarm-session]");
    await expect(session(a.panel)).toContainText("eng");
    await expect(session(b.panel)).toContainText("eng2");
    await button(session(b.panel), "ログアウト").click();
    await sessionShown(second.p, false);
    await sessionShown(first.p, true);
    await expect(session(a.panel)).toContainText("eng");
    await b.apply.click();
    await loginAs(second.p, "eng2");
    await expect(session(b.panel)).toContainText("eng2");
    console.log(
      "PASS logging out the second Editor kept the first user's session",
    );
    signal("verified");
    await waitFile("confirmed");
    console.log(
      "PASS stale revision rejected, winner persisted, second Editor reread revision 2",
    );
    for (const { p } of windows) {
      await sessionShown(p, true);
      checkText(await p.locator("body").innerText());
      await button(p, "警報の定義を閉じる").click();
      await sessionShown(p, false);
    }
    console.log(
      "PASS both Editors dropped the session on last tab close with the alarm server offline",
    );
  } finally {
    for (const { browser, dir } of windows) {
      await browser.close();
      closeWindow(Number(readFileSync(join(dir, "pid"), "utf8")), desktop);
    }
  }
}

export async function releaseEditor(root, desktop, signal, waitFile, audit) {
  await waitFile("prepared");
  for (const provisional of [false, true]) {
    const dir = join(root, provisional ? "local" : "server");
    mkdirSync(dir);
    const app = spawn(desktop, [], {
      env: {
        ...process.env,
        LOCALAPPDATA: root,
        APPDATA: join(root, "roaming"),
        WEBVIEW2_USER_DATA_FOLDER: join(dir, "wv"),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
          "--remote-debugging-port=0 --remote-debugging-address=127.0.0.1",
      },
      stdio: ["ignore", "pipe", "pipe"],
    });
    audit.child(app);
    let browser;
    try {
      const result = await connect(chromium, dir, true);
      browser = result.browser;
      const p = result.p;
      audit.page(p);
      const b = await prepare(
        p,
        root,
        "eng2",
        "炉 1 変更 B",
        app.pid,
        provisional,
      );
      if (!provisional) {
        signal("pending");
        await waitFile("winner");
        await b.send.click();
        await expect(b.message).toContainText("ほかで適用されました");
        await expect(b.revision).toContainText("revision 2");
        await expect(b.comparison).toContainText("未適用の変更あり");
        expect(
          JSON.parse(readFileSync(file(root), "utf8")).alarms.definitions[0]
            .name,
        ).toBe("炉 1 変更 B");
        console.log(
          "PASS stock Editor rejected stale apply and reread revision 2, local B retained",
        );
      } else
        console.log(
          "PASS stock Editor disabled apply under provisional Engine",
        );
      checkText(await p.locator("body").innerText());
      await button(p, "警報の定義を閉じる").click();
    } catch (error) {
      checkText(String(error));
      throw error;
    } finally {
      await browser?.close();
      if (app.exitCode === null) closeWindow(app.pid, desktop);
      for (let i = 0; i < 100 && app.exitCode === null; i++) await delay(100);
      if (app.exitCode === null) {
        await new Promise((resolve) => {
          app.once("exit", resolve);
          app.kill();
        });
        throw Error("Editor did not close");
      }
    }
    if (app.exitCode !== 0) throw Error("Editor failed");
    signal(provisional ? "verified" : "closed");
    await waitFile(provisional ? "confirmed" : "provisional");
  }
  console.log(
    "PASS server retained A, generation 2 and temporary keys removed",
  );
}
