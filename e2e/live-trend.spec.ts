import { readFile } from "node:fs/promises";
import { expect, test, type Locator, type Page } from "@playwright/test";
import base from "../examples/trend.project.json" with { type: "json" };
import instrument from "../examples/instrument-faceplate.project.json" with { type: "json" };

/**
 * The always-on trend of the Runtime window (historian-live-trend §3.5, §4 L4,
 * #359 L4c) against a mock host: `runtime_history_context`, `history_query` /
 * `history_cancel` and the live feed (`runtime_history_live_start`,
 * `history_live_stop`, `scada:live-trend` events). The page's clock is paused
 * and moved with `page.clock.runFor`, so the controller's timers (1 s view,
 * 5 s / 10 s refetch and boundary retries) run only when a test says so.
 *
 * CPU and GC near the limits (§2.2) are measured on real hardware later.
 */

const NAMESPACE = "archive:a";
const WINDOW_MS = 60_000;

interface Placement {
  definitionId: string;
  x: number;
  y: number;
}
interface Definition {
  id: string;
  name: string;
  seriesIds: string[];
  mode?: "raw" | "minmax";
  namespace?: string;
}

function project(definitions: Definition[], placements: Placement[]) {
  const out = structuredClone(base) as any;
  out.trends = definitions.map((d) => ({
    id: d.id,
    name: d.name,
    historianNamespace: d.namespace ?? NAMESPACE,
    pens: d.seriesIds.map((seriesId, i) => ({
      id: `pen:${i + 1}`,
      seriesId,
      color: ["#1f77b4", "#d62728", "#2ca02c"][i % 3],
    })),
    windowMs: WINDOW_MS,
    mode: d.mode ?? "minmax",
    maxPointsPerSeries: 600,
  }));
  out.screens[0].objects = placements.map((p, i) => ({
    id: `0199f000-0000-7000-8000-${String(100 + i).padStart(12, "0")}`,
    order: i + 1,
    rotation: 0,
    x: p.x,
    y: p.y,
    width: 300,
    height: 150,
    shape: { type: "trend", trendId: p.definitionId },
  }));
  return out;
}

type ContextSeries =
  | {
      seriesId: string;
      label: string;
      live: {
        segmentId: string;
        valueType: "number" | "bool";
        unit: string | null;
        periodMs: number;
      };
    }
  | { seriesId: string; label: string; liveUnavailable: "recorderStopped" };

const temp: ContextSeries = {
  seriesId: "s:1",
  label: "温度",
  live: { segmentId: "seg:1", valueType: "number", unit: "℃", periodMs: 1000 },
};
const run: ContextSeries = {
  seriesId: "s:2",
  label: "運転",
  live: { segmentId: "seg:2", valueType: "bool", unit: null, periodMs: 1000 },
};
const stopped: ContextSeries = {
  seriesId: "s:3",
  label: "圧力",
  liveUnavailable: "recorderStopped",
};

async function mockHost(
  page: Page,
  projectJson: unknown,
  series: ContextSeries[],
  projectId = base.manifest.projectId,
) {
  await page.addInitScript(
    ({ projectText, projectId, namespace, series }) => {
      const callbacks = new Map<number, (event: unknown) => void>();
      const listeners = new Map<number, { event: string; handler: number }>();
      let nextId = 0;
      type Reply = {
        watermark?: { sessionId: string; committedThrough: number } | null;
        /** Bins from here on are gaps with this coverage reason. */
        gapFrom?: number;
        reason?: "unknownCoverage" | "pendingFlush";
        value?: number;
        segmentId?: string;
      };
      const host = {
        calls: [] as string[],
        contextId: "ctx:1",
        contextCalls: 0,
        /** The first context waits for `releaseContext()` (after the clock paused). */
        contextHeld: [] as (() => void)[],
        releaseContext() {
          for (const release of host.contextHeld.splice(0)) release();
        },
        series,
        starts: [] as any[],
        stops: [] as string[],
        subscriptionId: null as string | null,
        queries: [] as {
          callId: string;
          query: any;
          settled: boolean;
          resolve: (value: unknown) => void;
          reject: (error: unknown) => void;
        }[],
        cancels: [] as string[],
        result(query: any, o: Reply) {
          const n = query.maxPointsPerSeries;
          const width = query.toMs - query.fromMs;
          const edges = Array.from({ length: n + 1 }, (_, i) =>
            i === n ? query.toMs : query.fromMs + Math.floor((i * width) / n),
          );
          return {
            version: 1,
            kind: "result",
            query,
            status: "ready",
            snapshotId: "snap",
            series: query.seriesIds.map((seriesId: string) => {
              const row = host.series.find((s) => s.seriesId === seriesId)!;
              const bool = row.live?.valueType === "bool";
              const segmentId =
                o.segmentId ?? row.live?.segmentId ?? `seg:${seriesId}`;
              const gapFrom = o.gapFrom ?? Infinity;
              return {
                seriesId,
                status: "ready",
                segments: [
                  {
                    seriesId,
                    hubInstanceId: "hub",
                    incarnationId: `life-${seriesId}`,
                    externalName: "Plant.Value",
                    segmentId,
                    valueType: bool ? "bool" : "number",
                    unit: bool ? null : "℃",
                    periodMs: 1000,
                    source: "real",
                  },
                ],
                // 生の読み（mode: "raw"）は昇順の 3 点（最後の点は品質 bad）。
                raw:
                  query.mode === "raw"
                    ? [1, 2, 3].map((k) => ({
                        seriesId,
                        segmentId,
                        recordId: { sessionId: "sess", sequence: k },
                        clockEpoch: "epoch",
                        sampleTimeMs: query.toMs - (4 - k) * 1000,
                        sourceTimeMs:
                          k === 3 ? null : query.toMs - (4 - k) * 1000,
                        ingestedAtMs: query.toMs - (4 - k) * 1000,
                        quality: k === 3 ? "bad" : "good",
                        source: "real",
                        value:
                          k === 3 ? null : bool ? true : (o.value ?? 1) + k,
                        reason: k === 3 ? "bad" : null,
                      }))
                    : [],
                bins:
                  query.mode === "raw"
                    ? []
                    : edges.slice(0, n).map((fromMs, i) => {
                        const gap = fromMs >= gapFrom;
                        // bool: 0 / 1 in runs of 10 s; number: the given value.
                        const v = bool
                          ? Math.floor(fromMs / 10_000) % 2
                          : (o.value ?? 1);
                        return {
                          fromMs,
                          toMs: edges[i + 1],
                          min: gap ? null : v,
                          max: gap ? null : v,
                          validCount: gap ? 0 : 2,
                          invalidCount: 0,
                          state: gap ? "gap" : "complete",
                          segmentId,
                          source: "real",
                        };
                      }),
                coverage:
                  gapFrom < query.toMs
                    ? [
                        {
                          fromMs: Math.max(gapFrom, query.fromMs),
                          toMs: query.toMs,
                          reason: o.reason ?? "unknownCoverage",
                        },
                      ]
                    : [],
                watermark: o.watermark ?? null,
              };
            }),
          };
        },
        /** Answers every open query (normal and boundary) with `o`. */
        replyAll(o: Reply) {
          let count = 0;
          for (const call of host.queries) {
            if (call.settled) continue;
            call.settled = true;
            call.resolve(host.result(structuredClone(call.query), o));
            count++;
          }
          return count;
        },
        open() {
          return host.queries
            .filter((call) => !call.settled)
            .map((call) => call.query);
        },
        emit(event: string, payload: unknown) {
          for (const listener of listeners.values())
            if (listener.event === event)
              callbacks.get(listener.handler)?.({ event, id: 1, payload });
        },
        live(payload: Record<string, unknown>) {
          host.emit("scada:live-trend", {
            subscriptionId: host.subscriptionId,
            contextId: host.contextId,
            ...payload,
          });
        },
      };
      Object.assign(window, { __liveHost: host });
      Object.assign(window, {
        __TAURI_EVENT_PLUGIN_INTERNALS__: {
          unregisterListener(_event: string, eventId: number) {
            listeners.delete(eventId);
          },
        },
      });
      const encoder = new TextEncoder();
      function frame(header: unknown, body: Uint8Array): ArrayBuffer {
        const json = encoder.encode(JSON.stringify(header));
        const out = new Uint8Array(4 + json.length + body.length);
        new DataView(out.buffer).setUint32(0, json.length, true);
        out.set(json, 4);
        out.set(body, 4 + json.length);
        return out.buffer;
      }
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          transformCallback(callback: (event: unknown) => void) {
            const id = ++nextId;
            callbacks.set(id, callback);
            return id;
          },
          async invoke(command: string, args?: Record<string, any>) {
            host.calls.push(command);
            switch (command) {
              case "plugin:event|listen": {
                const id = ++nextId;
                listeners.set(id, {
                  event: args!.event,
                  handler: args!.handler,
                });
                return id;
              }
              case "plugin:event|unlisten":
              case "plugin:window|set_title":
                return null;
              case "app_mode":
                return "runtime";
              case "runtime_project":
                return frame(
                  {
                    status: "opened",
                    fileName: "plant.json",
                    projectDigest: "00",
                  },
                  encoder.encode(projectText),
                );
              case "runtime_hub_connect":
                return { state: "connected", tagCount: 3 };
              case "runtime_read_start":
              case "hub_read_stop":
                return null;
              case "runtime_alarm_status":
                return "notApplied";
              case "auth_phase":
                return {
                  phase: "operational",
                  authDisabled: true,
                  hasAdmin: true,
                };
              case "auth_resolve":
                return {
                  identity: { id: "local", name: "ローカル", role: "viewer" },
                  kind: "local",
                  checked: 1,
                  current: 1,
                  stale: false,
                };
              case "runtime_history_context": {
                host.contextCalls++;
                const context = {
                  version: 3,
                  kind: "historyContext",
                  contextId: host.contextId,
                  historianNamespace: namespace,
                  projectId,
                  projectRevision: 1,
                  series: host.series,
                };
                if (host.contextCalls > 1) return context;
                return new Promise((resolve) =>
                  host.contextHeld.push(() => resolve(context)),
                );
              }
              case "runtime_history_live_start": {
                host.starts.push(structuredClone(args!.request));
                host.subscriptionId = `sub-${host.starts.length}`;
                return { subscriptionId: host.subscriptionId };
              }
              case "history_live_stop":
                host.stops.push(args!.subscriptionId);
                return null;
              case "history_query":
                return new Promise((resolve, reject) =>
                  host.queries.push({
                    callId: args!.callId,
                    query: args!.query,
                    settled: false,
                    resolve,
                    reject,
                  }),
                );
              case "history_cancel": {
                host.cancels.push(args!.callId);
                const call = host.queries.find(
                  (c) => c.callId === args!.callId && !c.settled,
                );
                if (call) {
                  call.settled = true;
                  call.reject("failed");
                }
                return null;
              }
            }
            throw "unavailable";
          },
        },
      });
    },
    {
      projectText: JSON.stringify(projectJson),
      projectId,
      namespace: NAMESPACE,
      series,
    },
  );
}

const T0 = Date.UTC(2026, 11, 2, 0, 0, 0);
/** The fake time once paused (well after the page settled). */
const NOW = T0 + 120_000;

async function open(
  page: Page,
  projectJson: unknown,
  series: ContextSeries[],
  projectId?: string,
) {
  await mockHost(page, projectJson, series, projectId);
  await page.clock.install({ time: T0 });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible({
    timeout: 30_000,
  });
  await page.clock.pauseAt(NOW);
  // The context (and so the subscription and the first read) after the pause.
  await expect
    .poll(() => hostValue<number>(page, "contextCalls"))
    .toBeGreaterThan(0);
  await liveHost(page, "releaseContext");
  await advance(page, 0);
}

/** Moves the paused clock and lets the views rebuild. */
async function advance(page: Page, ms: number) {
  for (let left = ms + 1000; left > 0; left -= 1000) {
    if (feed.length) {
      const t = await page.evaluate(() => Date.now());
      await batch(page, t, feed);
    }
    await page.clock.runFor(Math.min(1000, left));
  }
}
/** What the recorder delivers on each second of `advance` (empty: nothing). */
let feed: { seriesId: string; segmentId: string; value: number }[] = [];

const liveHost = <T>(page: Page, fn: string, ...args: unknown[]) =>
  page.evaluate(
    ({ fn, args }) => (window as any).__liveHost[fn](...args) as T,
    { fn, args },
  );
const openQueries = (page: Page) => liveHost<any[]>(page, "open");
const hostValue = <T>(page: Page, key: string) =>
  page.evaluate((key) => (window as any).__liveHost[key] as T, key);

let sequence = 0;
/** One live tick at `tMs` for each item. */
async function batch(
  page: Page,
  tMs: number,
  items: { seriesId: string; segmentId: string; value: number }[],
) {
  sequence++;
  await liveHost(page, "live", {
    kind: "batch",
    sessionId: "rec",
    sequence,
    firstSequence: 1,
    items: items.map((item) => ({ ...item, tMs })),
  });
}
const tempItem = (value: number, segmentId = "seg:1") => ({
  seriesId: "s:1",
  segmentId,
  value,
});
const committed = () => ({
  watermark: { sessionId: "rec", committedThrough: sequence },
});

/** Answers the reads (window, refill and boundary) as committed until none is left. */
async function settle(page: Page, reply: () => unknown = committed) {
  for (let i = 0; i < 6; i++) {
    const count = await liveHost<number>(page, "replyAll", reply());
    await advance(page, 0);
    if (!count && !(await openQueries(page)).length) return;
  }
}

function placementAt(page: Page, index: number): Locator {
  return page
    .locator('[data-operator-region="main"] [data-trend-card]')
    .nth(index);
}
const chartOf = (placement: Locator) => placement.locator(".live-trend");

/** Geometry of the drawn lines of one placement, in plot px (0 = left edge). */
async function lines(placement: Locator) {
  return placement.evaluate((root) => {
    const clip = root.querySelector('clipPath[id$="-analog-clip"] rect');
    const width = Number(clip?.getAttribute("width") ?? 0);
    return [...root.querySelectorAll("path.bi-trend__line")].map((path) => {
      const d = path.getAttribute("d") ?? "";
      const points = [...d.matchAll(/[ML]\s*(-?[\d.]+)[ ,](-?[\d.]+)/g)].map(
        (m) => [Number(m[1]), Number(m[2])],
      );
      const xs = points.map(([x]) => x);
      let diagonal = 0;
      for (let i = 1; i < points.length; i++) {
        const [x0, y0] = points[i - 1];
        const [x1, y1] = points[i];
        if (Math.abs(x1 - x0) > 0.5 && Math.abs(y1 - y0) > 0.5) diagonal++;
      }
      // The span drawn at the highest value (the live value in these tests).
      const top = Math.min(...points.map(([, y]) => y));
      const high = points.filter(([, y]) => y <= top + 0.5).map(([x]) => x);
      return {
        subpaths: (d.match(/M/g) ?? []).length,
        highSpan: Math.max(...high) - Math.min(...high),
        left: Math.min(...xs),
        rightGap: width - Math.max(...xs),
        width,
        points: points.length,
        diagonal,
        stroke: getComputedStyle(path).stroke,
      };
    });
  });
}

const one = [{ id: "trend:1", name: "工程温度", seriesIds: ["s:1"] }];
const at0 = [{ definitionId: "trend:1", x: 20, y: 20 }];

test.beforeEach(() => {
  // The recorder session started earlier: the first tick seen is not its first.
  sequence = 10;
  feed = [];
});

test("the line extends right as batches arrive and joins the history", async ({
  page,
}) => {
  await open(page, project(one, at0), [temp]);
  const placement = placementAt(page, 0);
  await expect(chartOf(placement)).toHaveAttribute(
    "data-live-trend-status",
    "running",
  );
  expect((await hostValue<any[]>(page, "starts"))[0]).toEqual({
    contextId: "ctx:1",
    historianNamespace: NAMESPACE,
    seriesIds: ["s:1"],
  });
  const now = await page.evaluate(() => Date.now());
  await batch(page, now - 500, [tempItem(5)]);
  feed = [tempItem(5)];
  const [read] = await openQueries(page);
  expect(read.toMs - read.fromMs).toBe(WINDOW_MS);
  await settle(page);
  const before = (await lines(placement))[0];
  expect(before.subpaths).toBe(1);
  // From the left edge (history) to the newest sample at the right edge.
  expect(before.left).toBeLessThan(5);
  expect(before.rightGap).toBeLessThan(before.width / 10);

  await advance(page, 5000);
  const after = (await lines(placement))[0];
  // One line still; the live part grew by the 5 s of batches.
  expect(after.subpaths).toBe(1);
  expect(after.rightGap).toBeLessThan(after.width / 30);
  expect(after.highSpan).toBeGreaterThan(
    before.highSpan + (after.width * 4) / 60,
  );
  expect(await openQueries(page)).toHaveLength(0);

  // The placement still opens the history window over the live chart.
  await page
    .getByRole("button", { name: "工程温度の履歴を開く", exact: true })
    .click();
  await expect(
    page.getByRole("dialog", { name: "履歴トレンド", exact: true }),
  ).toBeVisible();
});

/** Opens one placement of `definitions[0]` with the recorder feeding `feed`
 * (default: `s:1`) from 5 s before the end of the window read, which is left
 * open. */
async function running(
  page: Page,
  options: {
    definitions?: Definition[];
    series?: ContextSeries[];
    feed?: typeof feed;
  } = {},
) {
  await open(page, project(options.definitions ?? one, at0), [
    ...(options.series ?? [temp]),
  ]);
  const placement = placementAt(page, 0);
  await expect(chartOf(placement)).toHaveAttribute(
    "data-live-trend-status",
    "running",
  );
  // Live from about 5 s before the end of the first read (off the bin edges,
  // so the boundary bin is read), one tick a second.
  const [read] = await openQueries(page);
  const now = await page.evaluate(() => Date.now());
  feed = options.feed ?? [tempItem(5)];
  for (let t = read.toMs - 5050; t <= now; t += 1000)
    await batch(page, t, feed);
  return placement;
}

for (const reason of ["unknownCoverage", "pendingFlush"] as const) {
  test(`an initial read before the commit (${reason}, no watermark) is read again and filled after the commit`, async ({
    page,
  }) => {
    const placement = await running(page);
    const [read] = await openQueries(page);
    // The last 20 s of the window are not committed yet.
    await liveHost(page, "replyAll", {
      watermark: null,
      gapFrom: read.toMs - 20_000,
      reason,
    });
    await page.clock.runFor(300);
    const hole = await lines(placement);
    expect(hole[0].subpaths).toBeGreaterThan(1);
    await advance(page, 0);
    // The re-read of the whole window, now committed.
    const again = (await openQueries(page)).filter(
      (q) => q.maxPointsPerSeries > 1,
    );
    expect(again).toHaveLength(1);
    expect(again[0].seriesIds).toEqual(read.seriesIds);
    await settle(page);
    const filled = (await lines(placement))[0];
    expect(filled.subpaths).toBe(1);
    expect(filled.left).toBeLessThan(5);
  });

  test(`a boundary read before the commit (${reason}) keeps the cut until a committed retry joins the line`, async ({
    page,
  }) => {
    const placement = await running(page);
    await liveHost(page, "replyAll", committed());
    await advance(page, 0);
    const [boundary] = await openQueries(page);
    expect(boundary.maxPointsPerSeries).toBe(1);
    expect((await lines(placement))[0].subpaths).toBe(2);
    await liveHost(page, "replyAll", {
      watermark: null,
      gapFrom: boundary.fromMs,
      reason,
    });
    await advance(page, 0);
    expect((await lines(placement))[0].subpaths).toBe(2);
    // The retry comes 10 s later and is answered after the commit.
    await advance(page, 10_000);
    const [retry] = await openQueries(page);
    expect([retry.fromMs, retry.toMs, retry.maxPointsPerSeries]).toEqual([
      boundary.fromMs,
      boundary.toMs,
      1,
    ]);
    await settle(page);
    expect((await lines(placement))[0].subpaths).toBe(1);
  });
}

test("a break cuts the line and the refill fills it", async ({ page }) => {
  const placement = await running(page);
  await settle(page);
  await advance(page, 3000);
  expect((await lines(placement))[0].subpaths).toBe(1);
  await liveHost(page, "live", {
    kind: "break",
    seriesIds: ["s:1"],
    reason: "overflow",
  });
  // Nothing arrives for 3 s, then the recorder delivers again.
  feed = [];
  await advance(page, 3000);
  feed = [tempItem(5)];
  await advance(page, 2000);
  const cut = (await lines(placement))[0];
  expect(cut.subpaths).toBe(2);
  // The refill re-reads the window; once committed the hole is history.
  expect(
    (await openQueries(page)).filter((q) => q.maxPointsPerSeries > 1),
  ).toHaveLength(1);
  await settle(page);
  expect((await lines(placement))[0].subpaths).toBe(1);
});

test("a new segment that is not in the history yet gets its own pen", async ({
  page,
}) => {
  const placement = await running(page);
  await settle(page);
  await expect(chartOf(placement)).toHaveAttribute("data-live-trend-pens", "1");
  feed = [tempItem(7, "seg:9")];
  await advance(page, 2000);
  await expect(chartOf(placement)).toHaveAttribute("data-live-trend-pens", "2");
  expect(await lines(placement)).toHaveLength(2);
  await expect(placement.locator(".bi-trend")).toContainText("温度（2/2・℃）");
});

test("history-only and unresolvable placements say why", async ({ page }) => {
  const definitions: Definition[] = [
    { id: "trend:1", name: "温度と圧力", seriesIds: ["s:1", "s:3"] },
    { id: "trend:2", name: "未登録", seriesIds: ["s:404"] },
    { id: "trend:3", name: "別の記録先", seriesIds: ["s:1"], namespace: "x" },
    { id: "trend:4", name: "raw の温度", seriesIds: ["s:1"], mode: "raw" },
  ];
  await open(
    page,
    project(definitions, [
      { definitionId: "trend:1", x: 20, y: 20 },
      { definitionId: "trend:2", x: 330, y: 20 },
      { definitionId: "trend:3", x: 640, y: 20 },
      { definitionId: "trend:4", x: 20, y: 190 },
    ]),
    [temp, stopped],
  );
  const first = chartOf(placementAt(page, 0));
  await expect(first).toHaveAttribute("data-live-trend-status", "running");
  await expect(first.locator('[data-live-note="recorderStopped"]')).toHaveText(
    "圧力: 記録が止まっています（履歴のみ）",
  );
  // The stopped series is read from the history but not subscribed.
  expect((await hostValue<any[]>(page, "starts")).at(-1).seriesIds).toEqual([
    "s:1",
  ]);
  expect((await openQueries(page))[0].seriesIds).toEqual(["s:1", "s:3"]);
  await expect(
    placementAt(page, 1).locator('[data-live-trend-reason="issue"]'),
  ).toHaveText("保存トレンドの全系列が接続先の一覧にありません");
  await expect(
    placementAt(page, 2).locator('[data-live-trend-reason="issue"]'),
  ).toHaveText("保存トレンドと接続先のnamespaceが一致しません");
  await expect(placementAt(page, 1).locator(".live-trend")).toHaveCount(0);
  await expect(
    chartOf(placementAt(page, 3)).locator('[data-live-note="raw"]'),
  ).toBeVisible();
});

test("two stopped series each get their own note", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const stoppedFlow: ContextSeries = {
    seriesId: "s:4",
    label: "流量",
    liveUnavailable: "recorderStopped",
  };
  await open(
    page,
    project(
      [{ id: "trend:1", name: "圧力と流量", seriesIds: ["s:1", "s:3", "s:4"] }],
      [{ definitionId: "trend:1", x: 20, y: 20 }],
    ),
    [temp, stopped, stoppedFlow],
  );
  const chart = chartOf(placementAt(page, 0));
  await expect(chart).toHaveAttribute("data-live-trend-status", "running");
  await expect(chart.locator('[data-live-note="recorderStopped"]')).toHaveText([
    "圧力: 記録が止まっています（履歴のみ）",
    "流量: 記録が止まっています（履歴のみ）",
  ]);
  expect(errors).toEqual([]);
});

test("the fifth placement waits with its reason and the first four run", async ({
  page,
}) => {
  const spots = [
    [20, 20],
    [330, 20],
    [640, 20],
    [20, 190],
    [330, 190],
  ];
  await open(
    page,
    project(
      one,
      spots.map(([x, y]) => ({ definitionId: "trend:1", x, y })),
    ),
    [temp],
  );
  for (let i = 0; i < 4; i++)
    await expect(chartOf(placementAt(page, i))).toHaveAttribute(
      "data-live-trend-status",
      "running",
    );
  await expect(
    placementAt(page, 4).locator('[data-live-trend-reason="waiting"]'),
  ).toHaveText("同時に表示できるトレンドは 4 つまで");
  // One subscription for the shared series.
  expect(await hostValue<any[]>(page, "starts")).toHaveLength(1);
});

test("a bool pen draws steps, in both themes", async ({ page }) => {
  const placement = await running(page, {
    definitions: [
      { id: "trend:1", name: "温度と運転", seriesIds: ["s:1", "s:2"] },
    ],
    series: [temp, run],
    feed: [tempItem(5), { seriesId: "s:2", segmentId: "seg:2", value: 1 }],
  });
  await settle(page);
  const theme = async (name: "light" | "dark") => {
    await page.evaluate(
      (name) => (document.documentElement.dataset.theme = name),
      name,
    );
    await advance(page, 0);
    const drawn = await lines(placement);
    expect(drawn).toHaveLength(2);
    // The bool pen (second) only moves straight across or straight up/down.
    expect(drawn[1].diagonal).toBe(0);
    expect(drawn[1].points).toBeGreaterThan(4);
    return {
      strokes: drawn.map((line) => line.stroke),
      background: await chartOf(placement).evaluate(
        (el) => getComputedStyle(el).backgroundColor,
      ),
    };
  };
  const light = await theme("light");
  const dark = await theme("dark");
  expect(dark.background).not.toBe(light.background);
  expect(dark.strokes).not.toEqual(light.strokes);
});

test("contextChanged of the current subscription reads the context again and subscribes anew", async ({
  page,
}) => {
  const placement = await running(page);
  await settle(page);
  const before = await hostValue<number>(page, "contextCalls");
  // The host applied a new plan: its context is ctx:2 from now on.
  await page.evaluate(() => ((window as any).__liveHost.contextId = "ctx:2"));
  await liveHost(page, "live", { kind: "contextChanged", contextId: "ctx:1" });
  feed = [];
  await expect
    .poll(() => hostValue<number>(page, "contextCalls"))
    .toBe(before + 1);
  await advance(page, 0);
  await expect
    .poll(async () => (await hostValue<any[]>(page, "starts")).at(-1).contextId)
    .toBe("ctx:2");
  await expect(chartOf(placement)).toHaveAttribute(
    "data-live-trend-status",
    "running",
  );
});

// ---- L5: frames, embedded screens, the frame/main priority ----

const sid = (n: number) =>
  `0199f000-0000-7000-8000-${String(2000 + n).padStart(12, "0")}`;
const oid = (n: number) =>
  `0199f000-0000-7000-8000-${String(5000 + n).padStart(12, "0")}`;

type Obj = Record<string, unknown>;
const trendObj = (n: number, trendId: string, x = 10, y = 10): Obj => ({
  id: oid(n),
  order: n,
  rotation: 0,
  x,
  y,
  width: 260,
  height: 130,
  shape: { type: "trend", trendId },
});
const embedObj = (n: number, screenId: string, x = 10, y = 10): Obj => ({
  id: oid(n),
  order: n,
  rotation: 0,
  x,
  y,
  width: 300,
  height: 150,
  shape: { type: "screenView", screenId, fit: "contain" },
});
const navObj = (n: number, screenId: string, label: string): Obj => ({
  id: oid(n),
  order: n,
  rotation: 0,
  x: 700,
  y: 400,
  width: 120,
  height: 40,
  shape: {
    type: "navButton",
    target: { kind: "screen", screenId },
    label,
    fontSize: 16,
    fill: "#334155",
    textColor: "#f8fafc",
  },
});

/** Screens with their objects (the first is the start screen). */
function framed(
  definitions: Definition[],
  screens: { n: number; objects: Obj[]; w?: number; h?: number }[],
  frame: { header?: number; footer?: number } = {},
) {
  const out = project(definitions, []);
  out.screens = screens.map((s) => ({
    ...structuredClone({ ...out.screens[0], objects: [] }),
    id: sid(s.n),
    name: `画面${s.n}`,
    width: s.w ?? 960,
    height: s.h ?? 540,
    objects: s.objects,
  }));
  const operatorFrame: Record<string, string> = {
    startScreenId: sid(screens[0].n),
  };
  if (frame.header) operatorFrame.headerScreenId = sid(frame.header);
  if (frame.footer) operatorFrame.footerScreenId = sid(frame.footer);
  out.operatorFrame = operatorFrame;
  return out;
}
const keyOf = (path: string, definitionId = "trend:1") =>
  JSON.stringify([path, definitionId]);

/** Every drawn trend placement: its key and whether it runs or waits. */
const placements = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll("svg[data-live-trend-key]")].map((svg) => ({
      key: svg.getAttribute("data-live-trend-key")!,
      running:
        svg
          .querySelector("[data-live-trend-status]")
          ?.getAttribute("data-live-trend-status") === "running",
      waiting: !!svg.querySelector('[data-live-trend-reason="waiting"]'),
    })),
  );
const byKey = async (page: Page) =>
  Object.fromEntries((await placements(page)).map((p) => [p.key, p]));

test("trends in the header and footer frames run under header: / footer: keys", async ({
  page,
}) => {
  await open(
    page,
    framed(
      one,
      [
        { n: 1, objects: [trendObj(1, "trend:1")] },
        { n: 2, objects: [trendObj(2, "trend:1")], h: 150 },
        { n: 3, objects: [trendObj(3, "trend:1")], h: 150 },
      ],
      { header: 2, footer: 3 },
    ),
    [temp],
  );
  const keys = [
    keyOf(`${sid(1)}/${oid(1)}`),
    keyOf(`header:${sid(2)}/${oid(2)}`),
    keyOf(`footer:${sid(3)}/${oid(3)}`),
  ];
  await expect
    .poll(async () => {
      const all = await byKey(page);
      return keys.map((k) => all[k]?.running);
    })
    .toEqual([true, true, true]);
  expect(Object.keys(await byKey(page)).sort()).toEqual([...keys].sort());
  // One shared series: one subscription (the reads are shared too).
  expect(await hostValue<any[]>(page, "starts")).toHaveLength(1);
  expect((await openQueries(page)).length).toBeGreaterThan(0);
});

test("a trend inside an embedded screen runs under the embed's path", async ({
  page,
}) => {
  await open(
    page,
    framed(one, [
      { n: 1, objects: [embedObj(1, sid(2))] },
      { n: 2, objects: [trendObj(2, "trend:1", 10, 10)] },
    ]),
    [temp],
  );
  const key = keyOf(`${sid(1)}/${oid(1)}/${oid(2)}`);
  await expect.poll(async () => (await byKey(page))[key]?.running).toBe(true);
  expect(Object.keys(await byKey(page))).toEqual([key]);
  expect(await hostValue<any[]>(page, "starts")).toHaveLength(1);
  expect((await openQueries(page)).length).toBe(1);

  // The embed stays display-only, but its trend opens the history (§2.2);
  // a screen whose only trend is embedded is a group, not an image.
  await expect(
    page.locator(`[data-operator-region="main"] svg[aria-label]`).first(),
  ).toHaveAttribute("role", "group");
  await page
    .getByRole("button", { name: "工程温度の履歴を開く", exact: true })
    .click();
  await expect(
    page.getByRole("dialog", { name: "履歴トレンド", exact: true }),
  ).toBeVisible();
});

test("with five demands the main screen and the frame run first; leaving the screen lets the waiting embed in", async ({
  page,
}) => {
  // Four definitions of two series each: eight series in all (the limit).
  const seriesRow = (n: number): ContextSeries => ({
    seriesId: `s:${10 + n}`,
    label: `温度${n}`,
    live: {
      segmentId: `seg:${10 + n}`,
      valueType: "number",
      unit: "℃",
      periodMs: 1000,
    },
  });
  const rows = [0, 1, 2, 3, 4, 5, 6, 7].map(seriesRow);
  const defs: Definition[] = [0, 1, 2, 3].map((i) => ({
    id: `trend:${i + 1}`,
    name: `温度${i + 1}`,
    seriesIds: [rows[2 * i].seriesId, rows[2 * i + 1].seriesId],
  }));
  // The header holds an own trend and an embed with one more; the main
  // screen (3 trends) mounts after it, yet takes three of the four slots.
  await open(
    page,
    framed(
      defs,
      [
        {
          n: 1,
          objects: [
            trendObj(1, "trend:1", 10, 10),
            trendObj(2, "trend:2", 300, 10),
            trendObj(3, "trend:3", 590, 10),
            navObj(4, sid(5), "次へ"),
          ],
        },
        {
          n: 2,
          h: 150,
          objects: [
            trendObj(5, "trend:4", 10, 10),
            embedObj(6, sid(3), 300, 0),
          ],
        },
        { n: 3, w: 300, h: 150, objects: [trendObj(7, "trend:1", 0, 0)] },
        { n: 5, objects: [] },
      ],
      { header: 2 },
    ),
    rows,
  );
  const main = (n: number, d: number) =>
    keyOf(`${sid(1)}/${oid(n)}`, `trend:${d}`);
  const mains = [main(1, 1), main(2, 2), main(3, 3)];
  const headerOwn = keyOf(`header:${sid(2)}/${oid(5)}`, "trend:4");
  const headerEmbed = keyOf(`header:${sid(2)}/${oid(6)}/${oid(7)}`, "trend:1");
  await expect
    .poll(async () => {
      const all = await byKey(page);
      return [...mains, headerOwn, headerEmbed].map(
        (k) =>
          all[k] && (all[k].running ? "run" : all[k].waiting ? "wait" : "?"),
      );
    })
    .toEqual(["run", "run", "run", "run", "wait"]);
  // The limits hold: at most 4 window reads and 8 series subscribed.
  const reads = (await openQueries(page)).filter(
    (q) => q.maxPointsPerSeries > 1,
  );
  expect(reads.length).toBeLessThanOrEqual(4);
  const starts = await hostValue<any[]>(page, "starts");
  const subscribed = new Set(starts.flatMap((s) => s.seriesIds));
  expect(subscribed.size).toBeLessThanOrEqual(8);

  // The waiting embed still opens its own saved trend, from the keyboard
  // (the embed's source screen and the child's ID, §2.2).
  const waitingButton = page
    .locator(`svg[data-live-trend-key='${headerEmbed}']`)
    .getByRole("button", { name: "温度1の履歴を開く", exact: true });
  await waitingButton.focus();
  await page.keyboard.press("Enter");
  const history = page.getByRole("dialog", {
    name: "履歴トレンド",
    exact: true,
  });
  await expect(history).toBeVisible();
  await expect(history).toContainText("温度1");
  await page.keyboard.press("Escape");

  // Away from the main screen its three placements go; the waiting one runs.
  await page.getByRole("button", { name: "次へ" }).click();
  await expect
    .poll(async () => {
      const all = await byKey(page);
      return [Object.keys(all).length, all[headerEmbed]?.running];
    })
    .toEqual([2, true]);
  expect(
    (await openQueries(page)).filter((q) => q.maxPointsPerSeries > 1).length,
  ).toBeLessThanOrEqual(4);
});

test("while the window is hidden the drawing is not rebuilt", async ({
  page,
}) => {
  const placement = await running(page);
  await settle(page);
  await advance(page, 3000);
  const before = await lines(placement);
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => true,
    });
  });
  await advance(page, 5000);
  expect(await lines(placement)).toEqual(before);
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => false,
    });
  });
  await advance(page, 5000);
  expect(await lines(placement)).not.toEqual(before);
});

// #311 F6b（instrument-faceplate §5）: チューニングの窓のトレンドは、記録の対応に
// 外部名がある slot を常時表示と同じ口で過去 1 時間から描き、それ以外は「この窓で
// 収集」のまま。
test("the tuning window draws a recorded slot from the history and live (#311 F6b)", async ({
  page,
}) => {
  const tic = "0199f900-0000-7000-8000-000000000201";
  const pv: ContextSeries = {
    seriesId: "s:pv",
    label: "Sample.Loop1.PV",
    live: {
      segmentId: "seg:pv",
      valueType: "number",
      unit: "℃",
      periodMs: 1000,
    },
  };
  await open(page, instrument, [pv], instrument.manifest.projectId);
  await page
    .getByTestId("operator-frame")
    .locator('g[data-object-id="0199f900-0000-7000-8000-000000000501"]')
    .first()
    .click();
  const popup = page.locator(
    `[data-preview-popup="${tic}"][data-popup-kind="equipment"]`,
  );
  await popup.getByRole("button", { name: "詳細", exact: true }).click();
  const window = page.locator(
    `[data-preview-popup="${tic}"][data-popup-kind="tuning"]`,
  );
  const trend = window.getByRole("region", { name: "トレンド" });
  await expect(trend).toBeVisible();
  // PV は記録、SV・MV はこの窓で収集。
  await expect(
    trend.locator("[data-tuning-pen] [data-tuning-pen-source]"),
  ).toHaveText(["記録", "この窓で収集", "この窓で収集"]);
  // 記録のペンだけを購読し、過去 1 時間を読む。
  await advance(page, 0);
  await expect
    .poll(() => hostValue<any[]>(page, "starts"))
    .toContainEqual(expect.objectContaining({ seriesIds: ["s:pv"] }));
  const [query] = (await openQueries(page)).filter((q) =>
    q.seriesIds.includes("s:pv"),
  );
  expect(query.seriesIds).toEqual(["s:pv"]);
  expect(query.toMs - query.fromMs).toBe(3_600_000);
  const legend = window.getByRole("list", { name: "ペンの凡例" });
  const owners = trend.locator("[data-tuning-axis-owners]");
  await liveHost(page, "replyAll", { value: 70 });
  feed = [{ seriesId: "s:pv", segmentId: "seg:pv", value: 71 }];
  await advance(page, 2000);
  feed = [];
  await expect(legend).toContainText("PV（記録・左の目盛）");
  await expect(legend).toContainText(/SV（この窓で収集） ?（右軸）/);
  await expect(legend).toContainText("MV（この窓で収集・目盛なし）");
  // #463 レビュー: 案内は図に渡したペンの並び（記録が届かない間の並びは単体試験）。
  await expect(owners).toContainText("左の目盛は PV、右の目盛は SV");
  // 閉じると記録のペンの表示をやめる（購読は猶予の後に外れる）。
  await window.getByRole("button", { name: "閉じる", exact: true }).click();
  await expect(window).toHaveCount(0);
});

// #311 F6d: 「CSV 出力」は記録のペンの描いている範囲を履歴から生で読み直して書き出す。
test("the tuning window exports a recorded pen read again from the history (#311 F6d)", async ({
  page,
}) => {
  const tic = "0199f900-0000-7000-8000-000000000201";
  const pv: ContextSeries = {
    seriesId: "s:pv",
    label: "Sample.Loop1.PV",
    live: {
      segmentId: "seg:pv",
      valueType: "number",
      unit: "℃",
      periodMs: 1000,
    },
  };
  await open(page, instrument, [pv], instrument.manifest.projectId);
  await page
    .getByTestId("operator-frame")
    .locator('g[data-object-id="0199f900-0000-7000-8000-000000000501"]')
    .first()
    .click();
  await page
    .locator(`[data-preview-popup="${tic}"][data-popup-kind="equipment"]`)
    .getByRole("button", { name: "詳細", exact: true })
    .click();
  const window = page.locator(
    `[data-preview-popup="${tic}"][data-popup-kind="tuning"]`,
  );
  const trend = window.getByRole("region", { name: "トレンド" });
  const button = trend.locator("[data-tuning-trend-csv]");
  await expect(button).toBeEnabled();
  await advance(page, 0);
  // 常時表示の読取を先に済ませる（生の読みだけを数える）。
  await liveHost(page, "replyAll", { value: 70 });
  const downloading = page.waitForEvent("download");
  await button.click();
  await expect(button).toBeDisabled();
  await expect(button).toHaveText("読込中");
  // 1 時間を周期 1 秒で 2000 点ずつに分け、1 区間ずつ読む。
  const rawQueries = async () =>
    (await openQueries(page)).filter((q) => q.mode === "raw");
  await expect.poll(async () => (await rawQueries()).length).toBe(1);
  const first = (await rawQueries())[0];
  expect(first.seriesIds).toEqual(["s:pv"]);
  expect(first.toMs - first.fromMs).toBe(2_000_000);
  expect(first.maxPointsPerSeries).toBeLessThanOrEqual(2000);
  await liveHost(page, "replyAll", { value: 70 });
  await expect.poll(async () => (await rawQueries()).length).toBe(1);
  const second = (await rawQueries())[0];
  expect(second.fromMs).toBe(first.toMs);
  expect(second.toMs - second.fromMs).toBe(1_600_000);
  await liveHost(page, "replyAll", { value: 70 });
  const download = await downloading;
  expect(download.suggestedFilename()).toMatch(
    /^tuning-0199f900-0000-7000-8000-000000000201-\d{8}-\d{6}\.csv$/,
  );
  const text = (await readFile((await download.path())!, "utf8")).replace(
    "﻿",
    "",
  );
  const rows = text.trimEnd().split("\r\n");
  expect(rows[0]).toBe("時刻,PV [℃],PV 品質,SV [℃],SV 品質,MV [%],MV 品質");
  expect(rows).toHaveLength(7);
  expect(rows[1]).toMatch(
    /^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3},71,good,,,,$/,
  );
  expect(rows[6]).toMatch(/,,bad,,,,$/);
  await expect(button).toHaveText("CSV 出力");
});

// #311 F6c レビュー: 「開始」の後に記録の context が届き、全部の slot が記録の
// ペンになったら、点の増えない「この窓で収集」を止めて収集中一覧から外す。
test("the tuning trend stops collecting when every slot turns out recorded (#311 F6c)", async ({
  page,
}) => {
  const tic = "0199f900-0000-7000-8000-000000000201";
  const series = (["PV", "SV", "MV"] as const).map((name): ContextSeries => ({
    seriesId: `s:${name}`,
    label: `Sample.Loop1.${name}`,
    live: {
      segmentId: `seg:${name}`,
      valueType: "number",
      unit: null,
      periodMs: 1000,
    },
  }));
  await mockHost(page, instrument, series, instrument.manifest.projectId);
  await page.clock.install({ time: T0 });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible({
    timeout: 30_000,
  });
  await page.clock.pauseAt(NOW);
  await expect
    .poll(() => hostValue<number>(page, "contextCalls"))
    .toBeGreaterThan(0);
  // context はまだ返さない（全部「この窓で収集」）。
  await page
    .getByTestId("operator-frame")
    .locator('g[data-object-id="0199f900-0000-7000-8000-000000000501"]')
    .first()
    .click();
  await page
    .locator(`[data-preview-popup="${tic}"][data-popup-kind="equipment"]`)
    .getByRole("button", { name: "詳細", exact: true })
    .click();
  const window = page.locator(
    `[data-preview-popup="${tic}"][data-popup-kind="tuning"]`,
  );
  const trend = window.getByRole("region", { name: "トレンド" });
  await expect(
    trend.locator("[data-tuning-pen] [data-tuning-pen-source]"),
  ).toHaveText(["この窓で収集", "この窓で収集", "この窓で収集"]);
  await trend.locator("[data-tuning-trend-start]").click();
  await expect(trend.locator("[data-tuning-trend-state]")).toHaveAttribute(
    "data-tuning-trend-state",
    "collecting",
  );
  const toggle = trend.locator("[data-tuning-collections-toggle]");
  await expect(toggle).toContainText("（1）");

  // context が届くと全部記録のペンになり、収集は止まって一覧から外れる。
  await liveHost(page, "releaseContext");
  await advance(page, 1000);
  await expect(
    trend.locator("[data-tuning-pen] [data-tuning-pen-source]"),
  ).toHaveText(["記録", "記録", "記録"]);
  await expect(toggle).toContainText("（0）");
  await expect(trend.locator("[data-tuning-trend-start]")).toHaveCount(0);
});
