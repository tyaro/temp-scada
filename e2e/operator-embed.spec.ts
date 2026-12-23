import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";

test.beforeAll(() => {
  test.setTimeout(120_000);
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
        body: `<div id="a"></div><div id="b"></div><button id="close">close</button><output></output><span id="detail"></span><script type="module">
      import {mountOperator,matchesSectionDetail} from "/embed.js";
      const first = mountOperator(a,{locale:"en",theme:"light",onEvent: e => {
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

test("a browser terminal shows the applied alarm translations in its language, the history stays original (#607)", async ({
  page,
}) => {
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
  let texts: Record<string, object> | undefined = {
    en: { name: "Pump 1", message: "Pump has failed" },
  };
  const acks: unknown[] = [];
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
    if (action === "project") return route.fulfill({ json: project });
    if (action === "language") return route.fulfill({ json: { locale: null } });
    if (action === "ack") {
      acks.push(request.target);
      return route.fulfill({ json: { result: "accepted" } });
    }
    if (action === "history")
      return route.fulfill({
        json: { events: [{ time: 1, alarm: "ポンプ 1", actor: "tester" }] },
      });
    const original = { name: "ポンプ 1", message: "故障しています" };
    return route.fulfill({
      json: {
        state: "registered",
        terminalId: "panel",
        name: "panel",
        sample: 1,
        binding: "session",
        hasProject: true,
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
          state: "live",
          lastReceivedMs: 1,
          provisionalGate: null,
          mirror: {
            session: { id: "s", generation: 1 },
            seq: 1,
            hubId: "hub",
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
              },
            ],
          },
        },
        access: { username: "tester", operate: false, ack: true },
      },
    });
  });
  const row = page.locator("#rows li");
  const note = page.locator("#history-original");
  const banner = page.locator("[data-alarm-banner]").first();
  await page.goto(origin + "/browser");
  await expect(row).toContainText("ポンプ 1");
  await expect(note).toBeHidden();

  await page.locator("#view").click();
  await expect(banner).toHaveAttribute("aria-label", /ポンプ 1/);
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  await expect(banner).toHaveAttribute("aria-label", /Pump 1 Pump has failed/);

  // The list follows the language chosen in the diagram at once.
  await page.locator("#back").click();
  await expect(row.locator("strong span")).toHaveText("Pump 1");
  await expect(row.locator("strong span")).toHaveAttribute("lang", "en");
  await expect(row).toContainText("Pump has failed");
  await expect(note).toBeVisible();

  // The ACK names the same occurrence, and the history keeps the original.
  await page.getByRole("button", { name: "Pump 1 を ACK" }).click();
  await expect(page.locator("#result")).toContainText("ACK を受け付けました");
  expect(acks).toEqual([target]);
  await page.locator("#history").click();
  await expect(page.locator("#events")).toContainText("ポンプ 1");

  // Opened again, the list needs no diagram to know the language. A field
  // without a translation shows its original.
  texts = { en: { name: "Feed pump" } };
  await page.reload();
  await expect(row.locator("strong span")).toHaveText("Feed pump");
  await expect(row).toContainText("故障しています");

  // Every translation taken out.
  texts = undefined;
  await expect(row.locator("strong span")).toHaveText("ポンプ 1", {
    timeout: 10_000,
  });
  await expect(note).toBeHidden();
});
