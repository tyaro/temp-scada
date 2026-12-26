// The classes on the screens (#480 L6): the embedded Runtime window and a
// browser terminal, both on the real alarm server.
import { expect } from "@playwright/test";
import { existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

const id = (n) => `0199f6ab-0000-7000-8000-00000000${n}`;
const TABLES = { fault: id("a001"), record: id("a002"), process: id("a003") };
const check = expect.configure({ timeout: 20000 });

/** The Project, and the list of its definitions as the alarm server takes it. */
export function prepareLabels(root, project, alarmId) {
  for (const key of ["schemaVersion", "minRuntimeVersion"])
    project.manifest[key] = "0.38.0";
  // The applied definitions are the second version.
  project.manifest.projectRevision = 2;
  const named = (name, en, rest) => ({
    ...rest,
    name,
    nameTranslations: { en },
  });
  const alarm = (alarm, name, severity, ackMode, labels, tag = "alarm") => ({
    id: alarm,
    name,
    enabled: true,
    severity,
    source: { kind: "bit", tag: "line1.fast." + tag, activeWhen: true },
    ackMode,
    ...(labels ? { labels } : {}),
  });
  project.localization = { defaultLocale: "ja", locales: ["ja", "en"] };
  project.alarms = {
    classes: [
      named("重故障", "Major fault", {
        key: "major",
        severity: "high",
        ackMode: "manual",
      }),
      named("工程", "Process", {
        key: "process",
        severity: "low",
        ackMode: "none",
        banner: false,
      }),
    ],
    labelKeys: [named("エリア", "Area", { key: "area" })],
    tables: [
      named("故障", "Faults of the whole plant", {
        id: TABLES.fault,
        classes: ["major"],
        view: "current",
      }),
      named("運転の記録", "Operation records", {
        id: TABLES.record,
        classes: ["process"],
        view: "events",
      }),
      named("工程の警報", "Process alarms", {
        id: TABLES.process,
        classes: ["process"],
        view: "current",
      }),
    ],
    definitions: [
      // Not acknowledged; acknowledged and silent; hidden from the banner;
      // hidden class but to be acknowledged; no class; cannot be evaluated.
      alarm(alarmId, "炉 1 異常", "high", "manual", {
        class: "major",
        area: "A棟",
      }),
      alarm(id("d002"), "搬送 停止", "medium", "none", {
        class: "major",
        area: "B棟",
      }),
      alarm(id("d003"), "工程 開始", "low", "none", { class: "process" }),
      alarm(id("d004"), "工程 確認待ち", "low", "manual", {
        class: "process",
      }),
      alarm(id("d005"), "種別なし", "low", "noneWithSound"),
      alarm(
        id("d006"),
        "点検 信号なし",
        "low",
        "none",
        { class: "process" },
        "absent",
      ),
    ],
  };
  const list = (n, source, table, x, y, width, height, columns) => ({
    id: id("e00" + n),
    order: 900 + n,
    x,
    y,
    width,
    height,
    rotation: 0,
    shape: {
      type: "eventList",
      source,
      ...(table ? { table } : {}),
      columns,
      style: { fontSize: 12 },
    },
  });
  const now = ["state", "name"];
  const past = ["time", "kind", "name"];
  // As many lists as a screen takes, each history with a query of its own.
  project.screens[0].objects = [
    list(1, "alarmCurrent", TABLES.fault, 10, 10, 300, 160, now),
    list(2, "alarmCurrent", TABLES.process, 320, 10, 160, 80, now),
    list(3, "alarmCurrent", undefined, 490, 10, 460, 160, now),
    list(4, "alarmHistory", TABLES.fault, 10, 180, 310, 170, past),
    list(5, "alarmHistory", TABLES.record, 330, 180, 310, 170, past),
    list(6, "alarmHistory", undefined, 650, 180, 300, 170, past),
    list(7, "alarmHistory", TABLES.process, 10, 360, 310, 170, past),
    list(8, "alarmHistory", TABLES.fault, 330, 360, 310, 170, past),
  ];
  writeFileSync(
    join(root, "definitions.json"),
    JSON.stringify(project.alarms.definitions),
  );
}

/** Numbered steps to the simulated PLC and the alarm server. */
function stepper(root) {
  let step = 0;
  return async (what) => {
    step += 1;
    const file = join(root, "step-" + step);
    writeFileSync(file + ".part", what);
    renameSync(file + ".part", file);
    if (what === "end") return;
    for (let i = 0; i < 1500; i++) {
      if (existsSync(join(root, "did-" + step))) return;
      await delay(20);
    }
    throw Error("step " + what);
  };
}

/** Pairs a headless browser; the fixture approves the matching number. */
export async function browserTerminal(chromium, root) {
  const port = Number(readFileSync(join(root, "port"), "utf8"));
  const browser = await chromium.launch({
    executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH,
  });
  try {
    // The certificate is the fixture's own, on the loopback.
    const context = await browser.newContext({
      ignoreHTTPSErrors: true,
      viewport: { width: 1280, height: 860 },
    });
    const page = await context.newPage();
    await page.goto(`https://127.0.0.1:${port}/browser`);
    await page.getByLabel("端末名").fill("I8-Browser");
    await page.getByText("登録を申し込む").click();
    const code = page.locator("output");
    await check(code).toHaveText(/^\d{3} ?\d{3}$/);
    const number = (await code.innerText()).replace(/\D/g, "");
    writeFileSync(join(root, "number"), number, { flag: "wx" });
    await page.getByText("番号が一致しました").click();
    return { browser, page };
  } catch (error) {
    await browser.close();
    throw error;
  }
}

const part = (p, n) => p.locator(`[data-object-id="${id("e00" + n)}"]`);
const FAULT = ["炉 1 異常", "搬送 停止", "種別なし"];
const PROCESS = ["工程 開始", "工程 確認待ち", "点検 信号なし"];

/** The names in a list, sorted: the column is found by its heading. */
const names = (root, row) =>
  root.locator(`[${row}]`).evaluateAll((rows) =>
    rows
      .map((r) => {
        const heads = [...r.closest("table").querySelectorAll("thead th")];
        const at = heads.findIndex((h) => /^(名前|Name)$/.test(h.innerText));
        return r.children[at].innerText.trim();
      })
      .sort(),
  );
const sorted = (list) => [...list].sort();

async function counts(p, text, unavailable = "評価不能 1 件") {
  const banner = p.locator("[data-alarm-banner]");
  if (text)
    await check(banner.locator("[data-alarm-banner-count]")).toHaveText(text);
  else await check(banner).toHaveAttribute("data-alarm-banner-kind", "none");
  await check(banner.locator("[data-alarm-banner-unavailable]")).toContainText(
    unavailable,
  );
}

/** Each history list has only its table, and no event twice. */
async function histories(p) {
  for (const [n, allowed] of [
    [4, FAULT],
    [5, PROCESS],
    [7, PROCESS],
    [8, FAULT],
  ]) {
    await check
      .poll(async () => new Set(await names(part(p, n), "data-alarm-event")))
      .toEqual(new Set(allowed));
    const seqs = await part(p, n)
      .locator("[data-alarm-event]")
      .evaluateAll((rows) => rows.map((r) => Number(r.dataset.alarmEvent)));
    if (new Set(seqs).size !== seqs.length) throw Error("an event twice");
    if (seqs.some((seq, i) => i && seq >= seqs[i - 1]))
      throw Error("events out of order");
  }
}

export async function labelScreens(root, window, web, shots) {
  const step = stepper(root);
  const both = [window, web];
  const shot = async (p, name) => {
    if (shots) await p.screenshot({ path: join(shots, name + ".png") });
  };
  const reads = [];
  web.on("request", (r) => {
    if (r.postData()?.includes('"alarmHistory"')) reads.push(Date.now());
  });
  for (const p of both) p.setDefaultTimeout(20000);
  await web.getByLabel("利用者名").fill("op1");
  await web.getByLabel("パスワード").fill("op1-password-1");
  await web.getByRole("button", { name: "ログイン", exact: true }).click();
  await web.locator("#view").click();
  for (const p of both) {
    await check(p.locator("[data-event-list]")).toHaveCount(8);
    await counts(p, null);
  }

  await step("on");
  for (const p of both) {
    // One alarm of a class kept out of the banner is in the lists only; the
    // one of the same class that has to be acknowledged is in both.
    await counts(p, "警報 4 件（未確認 2 件）");
    const all = part(p, 3);
    await check
      .poll(() => names(all, "data-alarm-row"))
      .toEqual(sorted([...FAULT, ...PROCESS]));
    await check(all.locator("[data-event-list-count]")).toHaveText(
      "警報 5 件（未確認 2 件）",
    );
    await check(all.locator("[data-event-list-unevaluated]")).toHaveText(
      "評価不能 1 件",
    );
    const fault = part(p, 1);
    await check
      .poll(() => names(fault, "data-alarm-row"))
      .toEqual(sorted(FAULT));
    await check(fault.locator("[data-event-list-elsewhere]")).toHaveText(
      "ほかの表に未確認 1 件",
    );
    await histories(p);
  }
  await shot(window, "window-on");
  await shot(web, "web-on");
  console.log("PASS banner, lists and tables agree in the window and browser");

  await window
    .getByRole("button", { name: "アラーム一覧", exact: true })
    .first()
    .click();
  const dialog = window.getByRole("dialog", {
    name: /^(アラーム一覧|Alarm list)$/,
  });
  const tab = (name) => dialog.getByRole("tab", { name, exact: true });
  await tab("故障").click();
  await check
    .poll(() => names(dialog, "data-alarm-row"))
    .toEqual(sorted(FAULT));
  const hidden = dialog.locator("[data-alarm-hidden-unacked]");
  await check(hidden).toHaveAttribute("data-alarm-hidden-unacked", "1");
  await hidden.click();
  await check(tab("現在（すべて）")).toHaveAttribute("aria-selected", "true");
  await check
    .poll(() => names(dialog, "data-alarm-row"))
    .toEqual(sorted([...FAULT, ...PROCESS]));

  // Tables changed faster than their answers: only the last one is shown.
  for (let i = 0; i < 6; i++) {
    await tab("履歴（すべて）").click();
    await tab("運転の記録").click();
  }
  const event = "data-alarm-event";
  await check
    .poll(async () => new Set(await names(dialog, event)))
    .toEqual(new Set(PROCESS));
  for (let i = 0; i < 20; i++) {
    const shown = await names(dialog, event);
    if (shown.some((name) => !PROCESS.includes(name)))
      throw Error("a late answer of another table");
    await delay(100);
  }
  // Another language keeps the rows of the open history.
  const rows = () =>
    dialog
      .locator(`[${event}]`)
      .evaluateAll((r) => r.map((row) => row.dataset.alarmEvent));
  const before = await rows();
  const language = window.getByLabel(/^(表示言語|Display language)$/);
  await language.selectOption("en");
  await check(tab("Operation records")).toHaveAttribute(
    "aria-selected",
    "true",
  );
  expect(await rows()).toEqual(before);
  await shot(window, "window-history-en");
  await dialog.getByRole("button", { name: "Close", exact: true }).click();
  // The small list still tells of the alarms not acknowledged.
  const brief = part(window, 2).locator("[data-event-list-brief]");
  await check(brief).toBeVisible();
  const cut = await part(window, 2)
    .locator("[data-event-list]")
    .evaluate((frame) => {
      const text = frame.querySelector("[data-event-list-brief]");
      const [a, b] = [frame, text].map((e) => e.getBoundingClientRect());
      return (
        text.scrollWidth > text.clientWidth + 1 ||
        b.right > a.right + 1 ||
        b.bottom > a.bottom + 1
      );
    });
  console.log("small list in English:", await brief.innerText());
  if (cut) throw Error("the small list is cut");
  await shot(window, "window-en");
  await language.selectOption("ja");
  console.log("PASS tables, late answers, language and the small list");

  // Acknowledged in the browser by a person, then in the window. It stays in
  // the banner while it is active: only alarms without an ACK are kept out.
  const since = async (start, text) => {
    for (const p of both) await counts(p, text);
    return Date.now() - start;
  };
  await web.locator("#back").click();
  let start = Date.now();
  await web.getByRole("button", { name: "工程 確認待ち を ACK" }).click();
  await check(web.locator("#result")).toContainText("ACK を受け付けました");
  await web.locator("#view").click();
  await since(start, "警報 4 件（未確認 1 件）");
  await window
    .getByRole("button", { name: "アラーム一覧", exact: true })
    .first()
    .click();
  await tab("現在（すべて）").click();
  start = Date.now();
  await dialog.getByRole("button", { name: /^表示中の \d+ 件を ACK$/ }).click();
  console.log(
    "ACK shown on both after",
    await since(start, "警報 4 件（未確認 0 件）"),
    "ms",
  );
  await dialog.getByRole("button", { name: "閉じる", exact: true }).click();
  console.log("PASS ACK from the browser and from the window on both");

  // The alarm server restarts at the same address under the open screens.
  await step("restart");
  await step("off");
  for (const p of both) {
    await counts(p, null);
    await histories(p);
  }
  // A burst: eight lists must not multiply the reads of the history.
  const from = reads.length;
  start = Date.now();
  // Every round is seen: raised and returned, not only switched at the PLC.
  const turn = async (name, active) => {
    const pace = delay(500);
    await step(name);
    await check
      .poll(
        async () =>
          (await names(part(web, 3), "data-alarm-row")).includes("搬送 停止"),
        { intervals: [50] },
      )
      .toBe(active);
    await pace;
  };
  for (let i = 0; i < 8; i++) {
    await turn("on", true);
    await turn("off", false);
  }
  await step("on");
  const shown = Date.now();
  const text = "警報 4 件（未確認 2 件）";
  console.log("raise shown on both after", await since(shown, text), "ms");
  for (const p of both) await histories(p);
  const seconds = (Date.now() - start) / 1000;
  const read = reads.length - from;
  console.log(
    `history reads of the browser: ${read} in ${seconds.toFixed(0)} s`,
  );
  // Five history lists, each read at most every five seconds.
  expect(read).toBeGreaterThan(0);
  expect(read).toBeLessThanOrEqual(5 * (seconds / 5 + 2));
  const newest = (p) =>
    part(p, 6)
      .locator("[data-alarm-event]")
      .first()
      .getAttribute("data-alarm-event");
  await check
    .poll(async () => (await newest(web)) === (await newest(window)))
    .toBe(true);
  await shot(window, "window-end");
  await shot(web, "web-end");
  console.log("PASS restart, burst and the same history on both");
  await step("off");
  await step("end");
}
