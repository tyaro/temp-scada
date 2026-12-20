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
          values: Array.from({ length: 150 }, () => ({
            quality: "good",
            value,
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
        if(e.type==="section-select" && matchesSectionDetail(e,e,{date:"2026-12-21",number:e.cargo.number})) detail.textContent=e.section+"/"+e.cargo.number;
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
