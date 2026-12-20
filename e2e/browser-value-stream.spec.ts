import { test, expect } from "@playwright/test";
import { createServer, type ServerResponse } from "node:http";
import { readFileSync } from "node:fs";
import type { AddressInfo } from "node:net";

test("browser receives changed values over SSE and keeps updating when only SSE goes down", async ({
  page,
}) => {
  const root = "crates/scada-server/src/http/";
  const files = new Map([
    ["/browser", ["text/html", readFileSync(root + "browser.html", "utf8")]],
    [
      "/browser/app.js",
      ["text/javascript", readFileSync(root + "browser.js", "utf8")],
    ],
    [
      "/browser/delivery.js",
      ["text/javascript", readFileSync(root + "browser-delivery.js", "utf8")],
    ],
    ["/browser/operator.css", ["text/css", ""]],
    [
      "/browser/operator.js",
      [
        "text/javascript",
        "export function open(node){ return {refresh(v){node.textContent=v?.value??''},close(){node.replaceChildren()}} }",
      ],
    ],
  ]);
  let sample = 1,
    value = "initial",
    rejectStream = false,
    offline = false;
  const access = { username: "operator", operate: false, ack: true };
  const target = { occurrence: "trip-1" };
  const ackRequests: unknown[] = [];
  const snapshot = () => ({
    instanceId: "instance",
    hasProject: true,
    overview: {
      hub: "connected",
      alarms: {
        engine: "running",
        rows: [{ name: "Trip", state: "active_unacked", target }],
      },
    },
    display: { value },
  });
  const streams = new Set<ServerResponse>();
  const server = createServer(async (req, res) => {
    const file = files.get(req.url ?? "");
    if (file) {
      res.writeHead(200, { "Content-Type": file[0] }).end(file[1]);
      return;
    }
    if (req.url !== "/api/v1/browser") {
      res.writeHead(404).end();
      return;
    }
    let body = "";
    for await (const chunk of req) body += chunk;
    const request = JSON.parse(body);
    const { action } = request;
    if (offline) {
      res.writeHead(503).end();
      return;
    }
    if (action === "subscribe") {
      if (rejectStream) {
        res.writeHead(503).end();
        return;
      }
      streams.add(res);
      res.on("close", () => streams.delete(res));
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      res.write(
        "data: " +
          JSON.stringify({
            sample,
            ackAvailable: true,
            full: snapshot(),
            binding: "session",
            access,
          }) +
          "\n\n",
      );
    } else if (action === "ack") {
      ackRequests.push(request);
      res
        .writeHead(200, { "Content-Type": "application/json" })
        .end(JSON.stringify({ result: "accepted" }));
    } else if (action === "project") {
      res.end("project");
    } else {
      res.writeHead(200, { "Content-Type": "application/json" }).end(
        JSON.stringify({
          ...snapshot(),
          sample,
          state: "registered",
          ackAvailable: true,
          terminalId: "panel",
          name: "panel",
          binding: "session",
          access,
        }),
      );
    }
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    await page.goto(
      "http://127.0.0.1:" + (server.address() as AddressInfo).port + "/browser",
    );
    await expect.poll(() => streams.size).toBe(1);
    const ack = page.getByRole("button", { name: "Trip を ACK" });
    await page.locator("#view").focus();
    await page.keyboard.press("Tab");
    await expect(ack).toBeFocused();
    for (const hub of ["disconnected", "connected"]) {
      sample++;
      for (const stream of streams)
        stream.write(
          "data: " +
            JSON.stringify({
              base: sample - 1,
              sample,
              changes: [
                [["display", "value"], hub],
                [["overview", "hub"], hub],
              ],
            }) +
            "\n\n",
        );
      await expect(page.locator("#hub")).toHaveText(
        hub === "connected" ? "Hub 接続中" : "Hub 接続を確認できません",
      );
      await expect(ack).toBeFocused();
    }
    await page.keyboard.press("Enter");
    await expect(page.locator("#result")).toContainText("ACK を受け付けました");
    expect(ackRequests).toEqual([
      { action: "ack", target, binding: "session" },
    ]);
    await page.locator("#view").click();
    const reading = page.locator("#canvas");
    await expect(reading).toHaveText("initial");
    // Wait for the diagram's own subscription to take over.
    await expect.poll(() => streams.size).toBe(1);
    value = "changed";
    sample++;
    for (const stream of streams)
      stream.write(
        "data: " +
          JSON.stringify({
            base: sample - 1,
            sample,
            changes: [[["display", "value"], value]],
          }) +
          "\n\n",
      );
    await expect(reading).toHaveText("changed", { timeout: 1000 });
    rejectStream = true;
    value = "fallback";
    sample++;
    for (const stream of streams) stream.end();
    await expect(reading).toHaveText("fallback");
    value = "poll again";
    sample++;
    await expect(reading).toHaveText("poll again", { timeout: 8000 });
    rejectStream = false;
    await expect.poll(() => streams.size, { timeout: 8000 }).toBe(1);
    value = "stream resumed";
    sample++;
    for (const stream of streams)
      stream.write(
        "data: " +
          JSON.stringify({
            base: sample - 1,
            sample,
            changes: [[["display", "value"], value]],
          }) +
          "\n\n",
      );
    await expect(reading).toHaveText("stream resumed", { timeout: 1000 });
    offline = true;
    for (const stream of streams) stream.end();
    await expect(page.locator("#message")).toContainText("通信断", {
      timeout: 8000,
    });
    await expect(page.locator("#diagram")).toBeHidden();
    await expect(page.locator("#overview")).toBeHidden();
  } finally {
    server.closeAllConnections();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

test("a delayed poll and an older fallback snapshot cannot replace a newer stream value", async ({
  page,
}) => {
  const script = readFileSync(
    "crates/scada-server/src/http/browser-delivery.js",
    "utf8",
  );
  const values = await page.evaluate(async (source) => {
    const moduleUrl = URL.createObjectURL(
      new Blob([source], { type: "text/javascript" }),
    );
    const { subscribeDisplay } = await import(moduleUrl);
    const polls: Array<(value: unknown) => void> = [];
    let receive!: (value: unknown) => void, end!: () => void;
    const rendered: number[] = [];
    const auth = { binding: "s", access: { operate: false }, instanceId: "a" };
    const stop = subscribeDisplay({
      initial: { ...auth, sample: 1 },
      poll: () => new Promise((resolve) => polls.push(resolve)),
      stream: (_: AbortController, callback: typeof receive) =>
        new Promise<void>((resolve) => {
          receive = callback;
          end = resolve;
        }),
      render: (data: { sample: number }) => rendered.push(data.sample),
      offline: () => {
        throw Error("unexpected offline");
      },
      denied: () => {
        throw Error("unexpected denial");
      },
    });
    try {
      receive({ ...auth, full: { instanceId: "a" }, sample: 10 });
      const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
      polls.shift()!({ ...auth, sample: 2 });
      await settle();
      end();
      await settle();
      receive({ ...auth, full: { instanceId: "a" }, sample: 12 });
      polls.shift()!({ ...auth, sample: 5 });
      await settle();
      return rendered;
    } finally {
      stop();
      URL.revokeObjectURL(moduleUrl);
    }
  }, script);
  expect(values).toEqual([10]);
});
