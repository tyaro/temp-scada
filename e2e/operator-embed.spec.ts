import { test, expect, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";

test.beforeAll(() => {
  test.setTimeout(120_000);
  const generated = "apps/banto-scada/src/lib/paraglide/runtime.js";
  const before = readFileSync(generated, "utf8");
  execFileSync(
    process.execPath,
    [
      "node_modules/vite/bin/vite.js",
      "build",
      "--config",
      "vite.browser.config.ts",
    ],
    { cwd: resolve("apps/banto-scada") },
  );
  // The dev server reads the same generated file: rewritten here, it would
  // hot-update the pages of the tests that run beside these (vite.i18n.ts).
  expect(readFileSync(generated, "utf8") === before).toBe(true);
});
test("embedded diagrams isolate language, report the initial screen, and survive sibling teardown", async ({
  page,
}) => {
  const origin = "https://embed.test";
  const project = JSON.parse(
    readFileSync("examples/conveyor.project.json", "utf8"),
  );
  let cargoNumber = "101";
  let firstEmpty = true;
  const arrays = () =>
    Object.fromEntries(
      Object.entries({
        p: true,
        c: { date: "2026-12-21", number: cargoNumber },
        s: 1,
      }).map(([k, value]) => [
        k,
        {
          acquisition: cargoNumber,
          values: Array.from({ length: 150 }, (_, index) => ({
            quality: "good",
            value:
              index === 0 && firstEmpty
                ? k === "p"
                  ? false
                  : k === "c"
                    ? null
                    : value
                : value,
          })),
        },
      ]),
    );
  const files: Record<string, [string, string]> = {
    "/embed.js": ["application/javascript", "apps/scada-operator/index.js"],
    "/browser/embed/v1": [
      "text/html",
      "crates/scada-server/src/http/browser.html",
    ],
    "/browser/app.js": [
      "application/javascript",
      "crates/scada-server/src/http/browser.js",
    ],
    "/browser/delivery.js": [
      "application/javascript",
      "crates/scada-server/src/http/browser-delivery.js",
    ],
    "/browser/operator.js": [
      "application/javascript",
      "apps/banto-scada/dist/browser/operator.js",
    ],
    "/browser/operator.css": [
      "text/css",
      "apps/banto-scada/dist/browser/operator.css",
    ],
  };
  let registered = true;
  await page.route(origin + "/**", async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path === "/")
      return route.fulfill({
        contentType: "text/html",
        body: `<div id="a"></div><div id="b"></div><button id="close">close</button><output></output><span id="detail"></span><pre id="screens"></pre><script type="module">
      import {mountOperator,matchesSectionDetail} from "/embed.js";
      const first = mountOperator(a,{locale:"en",theme:"light",onScreens: list => {screens.textContent=JSON.stringify(list)},onEvent: e => {
        document.querySelector("output").textContent=e.screenId;
        if(e.type==="section-clear") detail.textContent="reselect";
        if(e.type==="section-select" && !e.cargo) detail.textContent="empty";
        if(e.type==="section-select" && e.cargo && matchesSectionDetail(e,e,{date:"2026-12-21",number:e.cargo.number})) detail.textContent=e.section+"/"+e.cargo.number;
      }});
      mountOperator(b,{locale:"ja",theme:"dark"});document.querySelector("#close").onclick=()=>first.destroy();
      </script>`,
      });
    if (files[path])
      return route.fulfill({
        contentType: files[path][0],
        body: readFileSync(files[path][1]),
      });
    const action = route.request().postDataJSON().action;
    if (action === "subscribe") return route.fulfill({ status: 503 });
    if (action === "project") return route.fulfill({ json: project });
    return route.fulfill({
      json: {
        state: "registered",
        terminalId: "panel",
        name: "panel",
        sample: Number(cargoNumber),
        sectionArrays: arrays(),
        binding: "session",
        instanceId: "test",
        hasProject: true,
        overview: { hub: "connected", alarms: { engine: "running", rows: [] } },
        access: registered
          ? { username: "tester", operate: false, ack: false }
          : null,
      },
    });
  });
  await page.goto(origin);
  const first = page.frameLocator("#a iframe"),
    second = page.frameLocator("#b iframe");
  await expect(first.locator(".operator-view")).toHaveAttribute("lang", "en");
  await expect(second.locator(".operator-view")).toHaveAttribute("lang", "ja");
  await expect(page.locator("output")).toHaveText(project.screens[0].id);
  expect(JSON.parse((await page.locator("#screens").textContent())!)).toEqual({
    projectId: project.manifest.projectId,
    projectRevision: project.manifest.projectRevision,
    screens: project.screens.map(({ id, name }: any) => ({
      id,
      name,
      templateId: null,
    })),
  });
  const sections = first.locator("[data-section]");
  await expect(sections).toHaveCount(150);
  await sections.first().press("Enter");
  await expect(page.locator("#detail")).toHaveText("empty");
  firstEmpty = false;
  await expect(page.locator("#detail")).toHaveText("reselect", {
    timeout: 15000,
  });
  await expect(sections.first()).toHaveAttribute("aria-pressed", "false");
  for (const index of [0, 74, 149]) {
    await sections.nth(index).focus();
    await page.keyboard.press("Enter");
    await expect(page.locator("#detail")).toHaveText(index + 1 + "/101");
  }
  cargoNumber = "102";
  await expect(page.locator("#detail")).toHaveText("reselect", {
    timeout: 15000,
  });
  await expect(sections.last()).toHaveText("102");
  await sections.last().press("Space");
  await expect(page.locator("#detail")).toHaveText("150/102");
  await page.locator("#close").click();
  await expect(page.locator("iframe")).toHaveCount(1);
  await expect(second.locator(".operator-view")).toBeVisible();
  registered = false;
  await expect(second.locator(".operator-view")).toHaveCount(0, {
    timeout: 15000,
  });
});

for (const scenario of ["initial failure", "permission change"] as const) {
  test(
    "embed recovers without another display update: " + scenario,
    async ({ page }) => {
      const origin = "https://embed.test";
      const initial = {
        state: "registered",
        terminalId: "panel",
        name: "panel",
        binding: "session",
        hasProject: true,
        access: { username: "user", ack: false, operate: false },
        overview: { hub: "connected", alarms: { rows: [] } },
      };
      let attempts = 0;
      const release = Promise.withResolvers<void>();
      await page.route(origin + "/**", async (route) => {
        const path = new URL(route.request().url()).pathname;
        if (path === "/browser/embed/v1" || path === "/browser/app.js") {
          const html = path.endsWith("v1");
          return route.fulfill({
            contentType: html ? "text/html" : "application/javascript",
            body: readFileSync(
              "crates/scada-server/src/http/browser." + (html ? "html" : "js"),
            ),
          });
        }
        if (path === "/browser/delivery.js")
          return route.fulfill({
            contentType: "application/javascript",
            body: "export function readEvents(){};export function subscribeDisplay({render,initial}){window.change=()=>render({...initial,access:{...initial.access,ack:true}});return ()=>{}}",
          });
        if (path === "/browser/operator.js")
          return route.fulfill({
            contentType: "application/javascript",
            body: "export function open(node){node.textContent='ready';return {refresh(){},close(){node.replaceChildren()}}}",
          });
        if (path === "/browser/operator.css")
          return route.fulfill({ contentType: "text/css", body: "" });
        if (route.request().postDataJSON().action === "project") {
          attempts++;
          if (attempts === 1) {
            if (scenario === "initial failure")
              return route.fulfill({ status: 503 });
            await release.promise;
          }
          return route.fulfill({ body: "project" });
        }
        return route.fulfill({ json: initial });
      });
      await page.goto(origin + "/browser/embed/v1");
      await expect.poll(() => attempts).toBe(1);
      if (scenario === "permission change") {
        await page.evaluate("window.change()");
        release.resolve();
      }
      await expect(page.locator("#canvas")).toHaveText("ready", {
        timeout: 10000,
      });
      expect(attempts).toBe(2);
    },
  );
}

test("a browser terminal restores its own language, not another registration's", async ({
  page,
}) => {
  const origin = "https://terminal.test";
  const root = "crates/scada-server/src/http/";
  const dist = "apps/banto-scada/dist/browser/";
  const files: Record<string, [string, string]> = {
    "/browser": ["text/html", root + "browser.html"],
    "/browser/embed/v1": ["text/html", root + "browser.html"],
    "/browser/app.js": ["application/javascript", root + "browser.js"],
    "/browser/delivery.js": [
      "application/javascript",
      root + "browser-delivery.js",
    ],
    "/browser/operator.js": ["application/javascript", dist + "operator.js"],
    "/browser/operator.css": ["text/css", dist + "operator.css"],
  };
  const project = JSON.parse(
    readFileSync("examples/conveyor.project.json", "utf8"),
  );
  let terminalId = "terminal-1";
  let username = "tester";
  const own: Record<string, string | null> = {};
  await page.route(origin + "/**", async (route) => {
    const file = files[new URL(route.request().url()).pathname];
    if (file)
      return route.fulfill({
        contentType: file[0],
        body: readFileSync(file[1]),
      });
    const { action, binding, locale } = route.request().postDataJSON();
    if (action === "subscribe") return route.fulfill({ status: 503 });
    if (action === "project") return route.fulfill({ json: project });
    if (action === "language" || action === "setLanguage") {
      if (binding !== "session-" + username)
        return route.fulfill({ status: 403 });
      if (action === "setLanguage") own[username] = locale;
      return route.fulfill({ json: { locale: own[username] ?? null } });
    }
    return route.fulfill({
      json: {
        state: "registered",
        terminalId,
        name: "panel",
        sample: 1,
        binding: "session-" + username,
        hasProject: true,
        overview: { hub: "connected", alarms: { engine: "running", rows: [] } },
        access: { username, operate: false, ack: false },
      },
    });
  });
  const view = page.locator(".operator-view");
  const language = page.getByLabel(/^(表示言語|Display language)$/);
  const openView = async () => {
    await page.goto(origin + "/browser");
    await page.locator("#view").click();
  };
  await openView();
  await expect(view).toHaveAttribute("lang", "ja");
  await language.selectOption("en");
  await expect(view).toHaveAttribute("lang", "en");
  await openView();
  await expect(view).toHaveAttribute("lang", "en");

  // The host page chooses an embedded diagram's language; nothing is saved.
  await page.goto(origin + "/browser/embed/v1?locale=en");
  await expect(view).toHaveAttribute("lang", "en");
  await expect(page.getByLabel("Save display language for")).toHaveCount(0);
  await language.selectOption("ja");
  await expect(view).toHaveAttribute("lang", "ja");
  await openView();
  await expect(view).toHaveAttribute("lang", "en");

  // A person's own choice wins on this terminal and leaves its default alone.
  const target = page.getByLabel(
    /^(表示言語の保存先|Save display language for)$/,
  );
  await expect(target).toHaveValue("terminal");
  await target.selectOption("personal");
  await language.selectOption("ja");
  await expect.poll(() => own.tester).toBe("ja");
  username = "other";
  await openView();
  await expect(view).toHaveAttribute("lang", "en");
  await expect(target).toHaveValue("terminal");
  username = "tester";
  await openView();
  await expect(view).toHaveAttribute("lang", "ja");
  await expect(target).toHaveValue("personal");
  await target.selectOption("terminal");
  await expect(view).toHaveAttribute("lang", "en");
  await expect.poll(() => own.tester).toBeNull();

  // Registered again: the earlier terminal's choice does not carry over.
  terminalId = "terminal-2";
  await openView();
  await expect(view).toHaveAttribute("lang", "ja");
});

interface AlarmTerminal {
  url: string;
  target: object;
  texts: Record<string, object> | undefined;
  /** The person's own language, answered once `language` is resolved. */
  personal: string | null;
  hasProject: boolean;
  acks: unknown[];
  language?: Promise<void>;
  ack?: Promise<void>;
  /** Changes the Project before the terminal reads it. */
  edit?: (project: any) => void;
  /** The position of the delivered mirror. */
  seq: number;
  /** The position in the history, of an alarm server that keeps the labels. */
  position?: { id: string; seq: number };
  /** The class and labels of the alarm. */
  labels?: Record<string, string>;
  /** The connection of the delivered mirror, and of the history. */
  connection: string;
  historyConnection?: string;
  /** Holds the next answer of `alarmHistory`. */
  historyHeld?: Promise<void>;
  /** The answer of `alarmHistory`: rows, or the status and code of a refusal. */
  history: object[] | { status: number; code?: string };
  historyReads: unknown[];
  /** Permission to operate, with the answers of `operation`. */
  operation?: (command: string, request: any) => { status?: number; json: any };
}

/** A logged-in browser terminal with one unacknowledged alarm. */
async function alarmTerminal(page: Page): Promise<AlarmTerminal> {
  const origin = "https://alarms.test";
  const root = "crates/scada-server/src/http/";
  const dist = "apps/banto-scada/dist/browser/";
  const files: Record<string, [string, string]> = {
    "/browser": ["text/html", root + "browser.html"],
    "/browser/app.js": ["application/javascript", root + "browser.js"],
    "/browser/delivery.js": [
      "application/javascript",
      root + "browser-delivery.js",
    ],
    "/browser/operator.js": ["application/javascript", dist + "operator.js"],
    "/browser/operator.css": ["text/css", dist + "operator.css"],
  };
  const project = JSON.parse(
    readFileSync("examples/process.project.json", "utf8"),
  );
  const projectId = project.manifest.projectId;
  const target = {
    connection: "c",
    generation: 1,
    item: { id: "a", occurrence: "o", recurrence: 0 },
  };
  const state: AlarmTerminal = {
    url: origin + "/browser",
    target,
    texts: { en: { name: "Pump 1", message: "Pump has failed" } },
    personal: null,
    hasProject: true,
    acks: [],
    seq: 1,
    connection: "c",
    history: [],
    historyReads: [],
  };
  await page.route(origin + "/**", async (route) => {
    const file = files[new URL(route.request().url()).pathname];
    if (file)
      return route.fulfill({
        contentType: file[0],
        body: readFileSync(file[1]),
      });
    const request = route.request().postDataJSON();
    const { action } = request;
    if (action === "subscribe") return route.fulfill({ status: 503 });
    if (action === "project") {
      state.edit?.(project);
      return route.fulfill({ json: project });
    }
    if (action === "operation") {
      const { status, json } = state.operation!(
        request.command,
        request.request,
      );
      return route.fulfill({ status: status ?? 200, json });
    }
    if (action === "alarmHistory") {
      state.historyReads.push(request);
      const { history, historyHeld } = state;
      const connectionId = state.historyConnection ?? request.connection;
      state.historyHeld = undefined;
      await historyHeld;
      if (!Array.isArray(history))
        return route.fulfill({
          status: history.status,
          json: history.code ? { error: { code: history.code } } : {},
        });
      return route.fulfill({
        json: {
          connectionId,
          historyId: "h",
          nextBefore: null,
          events: history,
        },
      });
    }
    if (action === "language") {
      await state.language;
      return route.fulfill({ json: { locale: state.personal } });
    }
    if (action === "ack") {
      state.acks.push(request.target);
      await state.ack;
      return route.fulfill({ json: { result: "accepted" } });
    }
    if (action === "history")
      return route.fulfill({
        json: { events: [{ time: 1, alarm: "ポンプ 1", actor: "tester" }] },
      });
    const { texts } = state;
    const original = { name: "ポンプ 1", message: "故障しています" };
    return route.fulfill({
      json: {
        state: "registered",
        terminalId: "panel",
        name: "panel",
        sample: 1,
        binding: "session",
        hasProject: state.hasProject,
        ackAvailable: true,
        overview: {
          hub: "connected",
          alarms: {
            engine: "running",
            languages: Object.keys(texts ?? {}),
            rows: [{ ...original, state: "active_unacked", target, texts }],
          },
        },
        alarmDisplay: {
          source: "alarmServer",
          connectionId: state.connection,
          state: "live",
          lastReceivedMs: 1,
          provisionalGate: null,
          mirror: {
            session: { id: "s", generation: 1 },
            seq: state.seq,
            hubId: "hub",
            history: state.position,
            engine: { state: "running" },
            applied: {
              project_id: projectId,
              revision: 1,
              hash: "h",
              applied_at_ms: 1,
              alarms: 1,
            },
            conditions: [
              {
                ...original,
                id: "a",
                display: "active_unacked",
                active: true,
                acked: false,
                occurrence: "o",
                recurrence: 0,
                severity: "high",
                ackMode: "manual",
                texts,
                labels: state.labels,
              },
            ],
          },
        },
        access: {
          username: "tester",
          operate: !!state.operation,
          ack: true,
        },
        operationDigest: state.operation && "digest",
      },
    });
  });
  return state;
}

function held() {
  let release = () => {};
  const promise = new Promise<void>((resolve) => (release = resolve));
  return { promise, release };
}

test("a browser terminal shows the applied alarm translations in its language, the history stays original (#607)", async ({
  page,
}) => {
  const terminal = await alarmTerminal(page);
  const row = page.locator("#rows li");
  const note = page.locator("#history-original");
  const banner = page.locator("[data-alarm-banner]").first();
  await page.goto(terminal.url);
  await expect(row).toContainText("ポンプ 1");
  await expect(note).toBeHidden();

  await page.locator("#view").click();
  await expect(banner).toHaveAttribute("aria-label", /ポンプ 1/);
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  await expect(banner).toHaveAttribute(
    "aria-label",
    /^Latest alarm: .+ Pump 1 Pump has failed \/ Alarms: 1 \(unacked: 1\)$/,
  );

  // The list follows the language chosen in the diagram at once.
  await page.locator("#back").click();
  await expect(row.locator("strong span")).toHaveText("Pump 1");
  await expect(row.locator("strong span")).toHaveAttribute("lang", "en");
  await expect(row).toContainText("Pump has failed");
  await expect(note).toBeVisible();

  // The ACK names the same occurrence, and the history keeps the original.
  await page.getByRole("button", { name: "Pump 1 を ACK" }).click();
  await expect(page.locator("#result")).toContainText("ACK を受け付けました");
  expect(terminal.acks).toEqual([terminal.target]);
  await page.locator("#history").click();
  await expect(page.locator("#events")).toContainText("ポンプ 1");

  // Opened again, the list needs no diagram to know the language. A field
  // without a translation shows its original.
  terminal.texts = { en: { name: "Feed pump" } };
  await page.reload();
  await expect(row.locator("strong span")).toHaveText("Feed pump");
  await expect(row).toContainText("故障しています");

  // Every translation taken out.
  terminal.texts = undefined;
  await expect(row.locator("strong span")).toHaveText("ポンプ 1", {
    timeout: 10_000,
  });
  await expect(note).toBeHidden();
});

/** A browser terminal whose first screen has the history part of `source`. */
async function historyTerminal(
  page: Page,
  source = "alarmHistory",
  columns = ["time", "kind", "name", "note"],
) {
  const terminal = await alarmTerminal(page);
  const { projectId } = JSON.parse(
    readFileSync("examples/process.project.json", "utf8"),
  ).manifest;
  terminal.edit = (project) => {
    project.manifest.schemaVersion = "0.38.0";
    project.manifest.minRuntimeVersion = "0.38.0";
    project.screens[0].objects.push({
      id: "0199f6aa-0000-7000-8000-00000000c0a1",
      order: 9000,
      x: 20,
      y: 20,
      width: 700,
      height: 240,
      rotation: 0,
      shape: {
        type: "eventList",
        source,
        columns,
        style: { fontSize: 14 },
      },
    });
  };
  const event = (seq: number, kind: string, patch: object = {}) => ({
    seq,
    event_id: "e" + seq,
    wall_time_ms: 1_000 * seq,
    kind,
    alarm_id: "a",
    project_id: projectId,
    project_revision: 1,
    detail: {},
    ...patch,
  });
  const part = page.locator(`[data-event-list="${source}"]`);
  const rows = part.locator("[data-event-list-count]");
  const open = async () => {
    await page.goto(terminal.url);
    await page.locator("#view").click();
  };
  return { terminal, projectId, event, part, rows, open };
}

test("a browser terminal draws the alarm history of a screen part (event-list S6)", async ({
  page,
}) => {
  const { terminal, event, part, rows, open } = await historyTerminal(page);
  await open();
  await expect(part).toContainText("該当する警報イベントはありません");
  expect(terminal.historyReads[0]).toEqual({
    action: "alarmHistory",
    binding: "session",
    connection: "c",
  });
  // The windows of the desktop are not here.
  await expect(part.getByRole("button", { name: "一覧を開く" })).toHaveCount(0);

  // A moved mirror is the signal to read again.
  terminal.history = [
    event(3, "acked", {
      actor: "tester",
      actor_source: "scada",
      actor_scada_id: "7",
      actor_terminal: "panel",
    }),
    event(2, "occurred"),
  ];
  terminal.seq = 3;
  await expect(rows).toHaveText("最新 2 件", { timeout: 15_000 });
  await expect(part).toContainText("ポンプ 1");
  await expect(part).toContainText("tester");

  // A read that fails keeps the rows and says since when.
  terminal.history = { status: 503, code: "alarm_unreachable" };
  terminal.seq = 4;
  await expect(part).toContainText("更新が止まっています", { timeout: 15_000 });
  await expect(part).toContainText("alarm_unreachable");
  await expect(part).toContainText("tester");

  // A lost permission takes them away.
  terminal.history = { status: 403 };
  terminal.seq = 5;
  await expect(part).not.toContainText("tester", { timeout: 15_000 });
  await expect(part).toContainText("forbidden");
});

test("a browser terminal reads the alarm history of the table of a screen part (#480 L5b)", async ({
  page,
}) => {
  const { terminal, part, open } = await historyTerminal(page);
  terminal.position = { id: "h", seq: 1 };
  const { edit } = terminal;
  terminal.edit = (project) => {
    edit!(project);
    project.alarms.classes = [
      { key: "major", name: "重故障", severity: "high", ackMode: "manual" },
    ];
    project.alarms.tables = [
      {
        id: "0199f6ab-0000-7000-8000-00000000a001",
        name: "故障",
        classes: ["major"],
        view: "current",
      },
    ];
    project.screens[0].objects.at(-1).shape.table = project.alarms.tables[0].id;
  };
  await open();
  await expect(part.locator("[data-event-list-title]")).toHaveText("故障");
  await expect(part).toContainText("該当する警報イベントはありません");
  expect(terminal.historyReads[0]).toEqual({
    action: "alarmHistory",
    binding: "session",
    connection: "c",
    labels: { class: ["major"] },
    missing: ["class"],
  });
});

test("a browser terminal splits the current alarms into the table of a screen part (#480 L5a)", async ({
  page,
}) => {
  const { terminal, part, open } = await historyTerminal(page, "alarmCurrent", [
    "state",
    "name",
  ]);
  const put = terminal.edit!;
  terminal.edit = (project) => {
    put(project);
    const table = (id: string, name: string, classes: string[]) => ({
      id: `0199f6ab-0000-7000-8000-00000000a00${id}`,
      name,
      classes,
      view: "current",
    });
    project.alarms.classes = [
      { key: "major", name: "重故障", severity: "high", ackMode: "manual" },
    ];
    project.alarms.tables = [
      table("1", "工程", []),
      table("2", "故障", ["major"]),
    ];
    project.screens[0].objects.at(-1).shape.table = project.alarms.tables[0].id;
  };
  terminal.position = { id: "h", seq: 1 };
  terminal.labels = { class: "major" };
  await open();
  await expect(part.locator("[data-event-list-title]")).toHaveText("工程");
  await expect(part.locator("[data-alarm-row]")).toHaveCount(0);
  await expect(part.locator("[data-event-list-elsewhere]")).toHaveText(
    "ほかの表に未確認 1 件",
  );
});

test("a browser terminal draws the operation history of a screen part (event-list S6b)", async ({
  page,
}) => {
  const { terminal, projectId, part, rows, open } = await historyTerminal(
    page,
    "operationHistory",
    ["time", "user", "equipment", "operation", "value", "outcome"],
  );
  const row = (seq: number) => ({
    seq,
    id: "r" + seq,
    state: "finished",
    outcome: "ok",
    reason: null,
    requestedAtMs: 1_000 * seq,
    finishedAtMs: 1_000 * seq + 1,
    tag: "T",
    value: true,
    auditId: seq,
    user: "tester（[Web] panel）",
    equipmentId: "e",
    equipmentCode: "P-01",
    slot: "running",
    input: null,
    repeatCount: 1,
  });
  // Without permission to operate nothing is asked.
  await open();
  await expect(part).toContainText("操作権限のある人のログインが必要です");

  const asked: unknown[] = [];
  let answer: { status?: number; json: any } = {
    json: { projectId, rows: [row(2), row(1)], nextBeforeSeq: null },
  };
  terminal.operation = (command, request) => {
    asked.push([command, request]);
    return answer;
  };
  await expect(part).toHaveCount(0, { timeout: 15_000 });
  terminal.edit = undefined;
  await page.locator("#view").click();
  await expect(rows).toHaveText("最新 2 件（札の記録を除く）");
  await expect(part).toContainText("tester（[Web] panel）");
  expect(asked[0]).toEqual(["history", { limit: 100 }]);

  // A lost permission takes the rows away.
  answer = { status: 403, json: {} };
  await page.evaluate(() =>
    document.dispatchEvent(new Event("visibilitychange")),
  );
  await expect(part).toContainText("操作履歴を読めません", { timeout: 15_000 });
  await expect(rows).toHaveCount(0);
});

test("the alarm history of another alarm server connection is not drawn (#699 review)", async ({
  page,
}) => {
  const { terminal, event, part, rows, open } = await historyTerminal(page);
  terminal.history = [event(3, "acked", { actor: "tester" })];
  await open();
  await expect(part).toContainText("tester");

  // The server reads the next alarm server before its mirror comes: its rows
  // are not drawn under the names of the shown one, and the earlier ones go.
  terminal.history = [event(9, "returned", { alarm_id: "a" })];
  terminal.historyConnection = "next";
  terminal.seq = 2;
  await expect(part).toContainText("alarm_connection_changed", {
    timeout: 15_000,
  });
  await expect(part).not.toContainText("tester");
  await expect(rows).toHaveCount(0);

  // An answer of the earlier connection that comes late is not taken either.
  const late = held();
  const before = terminal.historyReads.length;
  terminal.historyConnection = undefined;
  terminal.historyHeld = late.promise;
  terminal.seq = 3;
  await expect
    .poll(() => terminal.historyReads.length, { timeout: 15_000 })
    .toBeGreaterThan(before);
  terminal.history = [event(3, "acked", { actor: "tester" })];
  terminal.connection = "next";
  await expect(part).toContainText("tester", { timeout: 15_000 });
  const answered = page.waitForResponse(
    (response) => !!response.request().postData()?.includes("alarmHistory"),
  );
  late.release();
  await answered;
  await expect(rows).toHaveText("最新 1 件");
  await expect(part).not.toContainText("復帰");
});

test("a language restored during an ACK does not enable the buttons again (#650)", async ({
  page,
}) => {
  const terminal = await alarmTerminal(page);
  terminal.personal = "en";
  const language = held();
  const ack = held();
  terminal.language = language.promise;
  terminal.ack = ack.promise;
  const row = page.locator("#rows li");
  const button = row.getByRole("button");
  const asked = page.waitForRequest(
    (request) => request.postDataJSON()?.action === "language",
  );
  await page.goto(terminal.url);
  await asked;
  await expect(row).toContainText("ポンプ 1");
  await button.click();
  await expect.poll(() => terminal.acks.length).toBe(1);
  await expect(button).toBeDisabled();

  // The language is known now; the list waits for the ACK.
  const answered = page.waitForResponse(
    (response) => response.request().postDataJSON()?.action === "language",
  );
  language.release();
  await answered;
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
  await expect(button).toBeDisabled();
  await expect(row).toContainText("ポンプ 1");
  ack.release();
  await expect(row.locator("strong span")).toHaveText("Pump 1");
  await expect(button).toBeEnabled();
  await expect(page.locator("#result")).toContainText("ACK を受け付けました");
  expect(terminal.acks).toEqual([terminal.target]);
});

test("the list shows the originals while no diagram is delivered (#650)", async ({
  page,
}) => {
  // Each change is seen at the next read, 5 seconds apart.
  test.setTimeout(60_000);
  const terminal = await alarmTerminal(page);
  terminal.personal = "en";
  const name = page.locator("#rows li strong span");
  const note = page.locator("#history-original");
  const slow = { timeout: 10_000 };
  await page.goto(terminal.url);
  await expect(name).toHaveText("Pump 1");
  await expect(note).toBeVisible();
  terminal.hasProject = false;
  await expect(name).toHaveText("ポンプ 1", slow);
  await expect(note).toBeHidden();
  // Delivered again to the same login.
  terminal.hasProject = true;
  await expect(name).toHaveText("Pump 1", slow);

  // The language comes after the delivery stopped.
  const language = held();
  terminal.language = language.promise;
  const asked = page.waitForRequest(
    (request) => request.postDataJSON()?.action === "language",
  );
  await page.reload();
  await asked;
  terminal.hasProject = false;
  await expect(page.locator("#view")).toBeHidden(slow);
  language.release();
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
  await expect(name).toHaveText("ポンプ 1");
  terminal.hasProject = true;
  await expect(name).toHaveText("Pump 1", slow);
});

/** 埋め込みに要るファイルと、登録済みの端末の答えを返す。 */
async function serveEmbed(
  page: Page,
  origin: string,
  project: object,
  more: Record<string, [string, string]>,
) {
  const http = "crates/scada-server/src/http/";
  const dist = "apps/banto-scada/dist/browser/";
  const js = "application/javascript";
  const read = (path: string) => readFileSync(path, "utf8");
  const files: Record<string, [string, string]> = {
    "/embed.js": [js, read("apps/scada-operator/index.js")],
    "/browser/embed/v1": ["text/html", read(http + "browser.html")],
    "/browser/app.js": [js, read(http + "browser.js")],
    "/browser/delivery.js": [js, read(http + "browser-delivery.js")],
    "/browser/operator.js": [js, read(dist + "operator.js")],
    "/browser/operator.css": ["text/css", read(dist + "operator.css")],
    ...more,
  };
  await page.route(origin + "/**", async (route) => {
    const file = files[new URL(route.request().url()).pathname];
    if (file) return route.fulfill({ contentType: file[0], body: file[1] });
    const { action } = route.request().postDataJSON();
    if (action === "subscribe") return route.fulfill({ status: 503 });
    if (action === "project") return route.fulfill({ json: project });
    return route.fulfill({
      json: {
        state: "registered",
        terminalId: "panel",
        name: "panel",
        binding: "session",
        instanceId: "test",
        hasProject: true,
        overview: { hub: "connected", alarms: { engine: "running", rows: [] } },
        access: { username: "tester", operate: false, ack: false },
      },
    });
  });
}

test("the host page picks a page from the list when its screen is gone (#536 T3)", async ({
  page,
}) => {
  const origin = "https://embed.test";
  const project = JSON.parse(
    readFileSync("examples/screen-template.project.json", "utf8"),
  );
  const { screens } = JSON.parse(
    readFileSync("examples/screen-template.screens.json", "utf8"),
  );
  await serveEmbed(page, origin, project, {
    "/": [
      "text/html",
      `<div id="a" style="height:600px"></div><output></output><script type="module">
      import {mountOperator} from "/embed.js";
      let view;
      window.lists = [];
      window.show = (screenId) => {
        view?.destroy();
        view = mountOperator(a, {screenId,
          onScreens: list => lists.push(list),
          onEvent: e => {document.querySelector("output").textContent = e.screenId}});
      };
      show("deleted");
      </script>`,
    ],
  });
  await page.goto(origin);
  const lists = () => page.evaluate(() => (window as any).lists);
  await expect.poll(async () => (await lists()).length).toBeGreaterThan(0);
  expect((await lists())[0]).toEqual({
    projectId: project.manifest.projectId,
    projectRevision: project.manifest.projectRevision,
    screens,
  });
  await expect(page.locator("output")).toHaveText("");
  const { id, name } = screens[2];
  await page.evaluate((next) => (window as any).show(next), id);
  await expect(page.locator("output")).toHaveText(id);
  await expect(page.frameLocator("#a iframe").locator("body")).toContainText(
    name,
  );
});

test("an overtaken opening does not report its list (#672 review)", async ({
  page,
}) => {
  const origin = "https://embed.test";
  const js = "application/javascript";
  await serveEmbed(
    page,
    origin,
    {},
    {
      "/browser/delivery.js": [
        js,
        "export function readEvents(){};export function subscribeDisplay({render,initial}){window.change=()=>render({...initial,access:{...initial.access,ack:true}});return ()=>{}}",
      ],
      // 1 回目は Project の読込みを止めておき、権限の変化で追い越された後に終わらせる。
      "/browser/operator.js": [
        js,
        `let count = 0;
      window.reports = [];
      window.addEventListener("message", ({data}) => reports.push(data.event));
      export async function open(node, file, message, access, embed) {
        const own = ++count;
        window.started = own;
        if (own === 1) await new Promise((done) => (window.release = done));
        embed.notify({type: "screens", from: own});
        node.textContent = "ready " + own;
        return {refresh() {}, close() {embed.notify({type: "closed", from: own})}};
      }`,
      ],
    },
  );
  await page.goto(origin + "/browser/embed/v1");
  const value = (name: string) =>
    page.evaluate((key) => (window as any)[key], name);
  await expect.poll(() => value("started")).toBe(1);
  await page.evaluate("window.change()");
  await page.evaluate("window.release()");
  await expect.poll(() => value("started")).toBe(2);
  await expect(page.locator("#canvas")).toHaveText("ready 2");
  await expect
    .poll(() => value("reports"))
    .toEqual([{ type: "screens", from: 2 }]);
});
