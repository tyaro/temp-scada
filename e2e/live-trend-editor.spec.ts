import { expect, test, type Page } from "@playwright/test";
import base from "../examples/trend.project.json" with { type: "json" };
import { openProject } from "./helpers/project-files";

/**
 * The always-on trend of the desktop Editor operator view (historian-live-trend
 * 3.5, #359 L5b) over a mocked Tauri IPC: `history_context`, `history_query` /
 * `history_cancel`, `history_live_start` (with `projectJson`) / `history_live_stop`
 * and the `scada:live-trend` events. The edit canvas and the preview make no
 * demand; the operator view does, and only while it is open.
 */
const NAMESPACE = "archive:a";
const MAX_LIVE_PLACEMENTS = 4;
const MAX_LIVE_SERIES = 8;

function project(trendCount: number, revision = 1) {
  const out = structuredClone(base) as any;
  out.manifest.projectRevision = revision;
  out.trends = Array.from({ length: trendCount }, (_, t) => ({
    id: `trend:${t + 1}`,
    name: `トレンド${t + 1}`,
    historianNamespace: NAMESPACE,
    pens: [1, 2].map((p) => ({
      id: `pen:${p}`,
      seriesId: `s:${t * 2 + p}`,
      color: p === 1 ? "#1f77b4" : "#d62728",
    })),
    windowMs: 60_000,
    mode: "minmax",
    maxPointsPerSeries: 600,
  }));
  out.screens[0].objects = out.trends.map((trend: any, i: number) => ({
    id: `0199f000-0000-7000-8000-${String(100 + i).padStart(12, "0")}`,
    order: i + 1,
    rotation: 0,
    x: 10 + (i % 3) * 310,
    y: 10 + Math.floor(i / 3) * 160,
    width: 300,
    height: 150,
    shape: { type: "trend", trendId: trend.id },
  }));
  return out;
}

async function mockHost(page: Page) {
  await page.addInitScript(
    ({ namespace, projectId }) => {
      const callbacks = new Map<number, (event: unknown) => void>();
      const listeners = new Map<number, { event: string; handler: number }>();
      let nextId = 0;
      const host = {
        calls: [] as string[],
        contexts: [] as any[],
        contextId: "ctx:1",
        /** The recorder runs (`live`) or is stopped (`recorderStopped`). */
        recording: true,
        setRecording(value: boolean) {
          host.recording = value;
        },
        starts: [] as { projectJson: string; request: any }[],
        stops: [] as string[],
        subscriptionId: null as string | null,
        cancels: [] as string[],
        maxOpen: 0,
        /** A cancelled query stays pending (true) or is rejected (false). */
        holdCancelled: false,
        queries: [] as {
          callId: string;
          query: any;
          settled: boolean;
          resolve: (value: unknown) => void;
          reject: (error: unknown) => void;
        }[],
        openCount() {
          return host.queries.filter((c) => !c.settled).length;
        },
        result(query: any, value: number) {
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
            series: query.seriesIds.map((seriesId: string) => ({
              seriesId,
              status: "ready",
              segments: [
                {
                  seriesId,
                  hubInstanceId: "hub",
                  incarnationId: `life-${seriesId}`,
                  externalName: "Plant.Value",
                  segmentId: `seg:${seriesId}`,
                  valueType: "number",
                  unit: "℃",
                  periodMs: 1000,
                  source: "real",
                },
              ],
              raw: [],
              bins: edges.slice(0, n).map((fromMs, i) => ({
                fromMs,
                toMs: edges[i + 1],
                min: value,
                max: value,
                validCount: 2,
                invalidCount: 0,
                state: "complete",
                segmentId: `seg:${seriesId}`,
                source: "real",
              })),
              coverage: [],
              watermark: null,
            })),
          };
        },
        /** Answers the unsettled queries from index `from` as ready. */
        replyAll(value = 5, from = 0) {
          let count = 0;
          host.queries.forEach((call, i) => {
            if (i < from || call.settled) return;
            call.settled = true;
            call.resolve(host.result(structuredClone(call.query), value));
            count++;
          });
          return count;
        },
        emit(event: string, payload: unknown) {
          for (const l of listeners.values())
            if (l.event === event)
              callbacks.get(l.handler)?.({ event, id: 1, payload });
        },
      };
      Object.assign(window, { __editorLive: host });
      Object.assign(window, {
        __TAURI_EVENT_PLUGIN_INTERNALS__: {
          unregisterListener(_event: string, eventId: number) {
            listeners.delete(eventId);
          },
        },
      });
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
              case "hub_saved_endpoint":
                return "http://127.0.0.1:8722";
              case "hub_connect":
                return { state: "offline", cause: "test" };
              case "history_context": {
                const sent = JSON.parse(args!.projectJson);
                host.contexts.push(sent);
                // The recorded series are the plan's, not the screens': fixed here.
                const series = Array.from({ length: 12 }, (_, i) =>
                  host.recording
                    ? {
                        seriesId: `s:${i + 1}`,
                        label: `系列${i + 1}`,
                        live: {
                          segmentId: `seg:s:${i + 1}`,
                          valueType: "number",
                          unit: "℃",
                          periodMs: 1000,
                        },
                      }
                    : {
                        seriesId: `s:${i + 1}`,
                        label: `系列${i + 1}`,
                        liveUnavailable: "recorderStopped",
                      },
                );
                return {
                  version: 3,
                  kind: "historyContext",
                  contextId: host.contextId,
                  historianNamespace: namespace,
                  projectId,
                  projectRevision: sent.manifest.projectRevision,
                  series,
                };
              }
              case "history_live_start":
                host.starts.push({
                  projectJson: args!.projectJson,
                  request: structuredClone(args!.request),
                });
                host.subscriptionId = `sub-${host.starts.length}`;
                return { subscriptionId: host.subscriptionId };
              case "history_live_stop":
                host.stops.push(args!.subscriptionId);
                return null;
              case "history_query":
                return new Promise((resolve, reject) => {
                  host.queries.push({
                    callId: args!.callId,
                    query: args!.query,
                    settled: false,
                    resolve,
                    reject,
                  });
                  host.maxOpen = Math.max(host.maxOpen, host.openCount());
                });
              case "history_cancel": {
                host.cancels.push(args!.callId);
                if (host.holdCancelled) return null;
                const call = host.queries.find(
                  (c) => c.callId === args!.callId && !c.settled,
                );
                if (call) {
                  call.settled = true;
                  call.reject("cancelled");
                }
                return null;
              }
            }
            throw "unavailable";
          },
        },
      });
    },
    { namespace: NAMESPACE, projectId: base.manifest.projectId },
  );
}

const hostValue = <T>(page: Page, key: string) =>
  page.evaluate((key) => (window as any).__editorLive[key] as T, key);
const hostCall = <T>(page: Page, fn: string, ...args: unknown[]) =>
  page.evaluate(
    ({ fn, args }) => (window as any).__editorLive[fn](...args) as T,
    { fn, args },
  );
const countOf = async (page: Page, command: string) =>
  (await hostValue<string[]>(page, "calls")).filter((c) => c === command)
    .length;
const starts = (page: Page) => hostValue<any[]>(page, "starts");
const queries = (page: Page) => hostValue<any[]>(page, "queries");
const openCount = (page: Page) => hostCall<number>(page, "openCount");

async function boot(page: Page, json: unknown) {
  await page.setViewportSize({ width: 1600, height: 1000 });
  await mockHost(page);
  await page.goto("/");
  await openProject(page, {
    name: "trend.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(json)),
  });
  await expect
    .poll(async () => (await hostValue<any[]>(page, "contexts")).length)
    .toBeGreaterThan(0);
}

const operatorButton = (page: Page) =>
  page.getByRole("button", { name: "運転表示", exact: true });
const view = (page: Page) => page.getByRole("region", { name: "運転表示" });
const keyed = (page: Page) => page.locator("svg[data-live-trend-key]");
const drawn = (page: Page) => view(page).locator("path.bi-trend__line");
const runningCharts = (page: Page) =>
  view(page).locator('.live-trend[data-live-trend-status="running"]');

async function openOperator(page: Page) {
  await operatorButton(page).click();
  await expect(view(page)).toBeVisible();
}
async function closeOperator(page: Page) {
  await page.keyboard.press("Escape");
  await expect(view(page)).toHaveCount(0);
}

test("the edit canvas and the preview make no live demand", async ({
  page,
}) => {
  await boot(page, project(1));
  await expect(page.locator("[data-trend-card]").first()).toBeVisible();
  await expect(keyed(page)).toHaveCount(0);
  const preview = page.getByRole("button", { name: /^(プレビュー|表示)/ });
  if (await preview.count()) await preview.first().click();
  await page.waitForTimeout(1500);
  await expect(keyed(page)).toHaveCount(0);
  expect(await countOf(page, "history_live_start")).toBe(0);
  expect(await countOf(page, "history_query")).toBe(0);
});

test("opening the operator view runs the trend with the Project JSON", async ({
  page,
}) => {
  await boot(page, project(1));
  await openOperator(page);
  await expect(keyed(page).first()).toBeVisible();
  await expect.poll(async () => (await starts(page)).length).toBe(1);
  await expect.poll(() => openCount(page)).toBeGreaterThan(0);
  await page.waitForTimeout(1200);
  await expect(drawn(page)).toHaveCount(0);
  await hostCall(page, "replyAll", 5);
  await expect(runningCharts(page)).toHaveCount(1);
  await expect(drawn(page).first()).toBeAttached();
  const [start] = await starts(page);
  expect(JSON.parse(start.projectJson).trends[0].id).toBe("trend:1");
  expect(start.request.historianNamespace).toBe(NAMESPACE);
  expect([...start.request.seriesIds].sort()).toEqual(["s:1", "s:2"]);
});

test("closing the operator view stops, cancels and shows no old result when reopened", async ({
  page,
}) => {
  await boot(page, project(1));
  // The host keeps a cancelled read pending, so it can answer it late.
  await page.evaluate(() => {
    (window as any).__editorLive.holdCancelled = true;
  });
  await openOperator(page);
  await expect.poll(() => openCount(page)).toBeGreaterThan(0);
  const before = await queries(page);
  const oldIds = before.map((q) => q.callId);

  await closeOperator(page);
  await expect
    .poll(async () => (await hostValue<string[]>(page, "stops")).length)
    .toBe(1);
  await expect
    .poll(async () => [...(await hostValue<string[]>(page, "cancels"))].sort())
    .toEqual([...oldIds].sort());
  await expect(keyed(page)).toHaveCount(0);

  // The host answers the cancelled read after the close, and the view is
  // reopened: the old answer must not turn the new view to running.
  await hostCall(page, "replyAll", 99);
  await openOperator(page);
  await expect.poll(async () => (await starts(page)).length).toBe(2);
  await expect
    .poll(async () => (await queries(page)).length)
    .toBeGreaterThan(before.length);
  await page.waitForTimeout(1200);
  await expect(drawn(page)).toHaveCount(0);
  // Only its own read brings the chart up.
  await hostCall(page, "replyAll", 5, before.length);
  await expect(runningCharts(page)).toHaveCount(1);
  await expect(drawn(page).first()).toBeAttached();
});

test("each opening asks for the context again, so a recorder started while closed is subscribed", async ({
  page,
}) => {
  await boot(page, project(1));
  await expect
    .poll(async () => (await hostValue<any[]>(page, "contexts")).length)
    .toBeGreaterThan(0);
  // The cached context says recording; the recorder stops before the view opens.
  await hostCall(page, "setRecording", false);
  const before = (await hostValue<any[]>(page, "contexts")).length;
  await openOperator(page);
  await expect
    .poll(async () => (await hostValue<any[]>(page, "contexts")).length)
    .toBe(before + 1);
  await expect(keyed(page).first()).toBeVisible();
  await page.waitForTimeout(1200);
  // The fresh context has no live mapping: history only, no subscription.
  expect(await starts(page)).toHaveLength(0);
  await closeOperator(page);

  // Same Project and revision; the recorder starts while the view is closed.
  await hostCall(page, "setRecording", true);
  await openOperator(page);
  await expect
    .poll(async () => (await hostValue<any[]>(page, "contexts")).length)
    .toBe(before + 2);
  await expect.poll(async () => (await starts(page)).length).toBe(1);
  const [start] = await starts(page);
  expect([...start.request.seriesIds].sort()).toEqual(["s:1", "s:2"]);
  expect(
    (await hostValue<any[]>(page, "contexts")).every(
      (c) => c.manifest.projectRevision === 1,
    ),
  ).toBe(true);
});

test("a changed context retires the old subscription and its reads", async ({
  page,
}) => {
  await boot(page, project(1));
  await page.evaluate(() => {
    (window as any).__editorLive.holdCancelled = true;
  });
  await openOperator(page);
  await expect.poll(async () => (await starts(page)).length).toBe(1);
  await expect.poll(() => openCount(page)).toBeGreaterThan(0);
  const oldIds = (await queries(page)).map((q) => q.callId);
  const contextsBefore = (await hostValue<any[]>(page, "contexts")).length;

  // The host moves to a new context and says so on the old subscription.
  await page.evaluate(() => {
    const h = (window as any).__editorLive;
    const old = h.contextId;
    h.contextId = "ctx:2";
    h.emit("scada:live-trend", {
      kind: "contextChanged",
      subscriptionId: h.subscriptionId,
      contextId: old,
    });
  });
  await expect
    .poll(async () => (await hostValue<any[]>(page, "contexts")).length)
    .toBeGreaterThan(contextsBefore);
  await page.waitForTimeout(1500);
  await expect.poll(async () => (await starts(page)).length).toBe(2);
  expect((await starts(page))[1].request.contextId).toBe("ctx:2");
  await expect
    .poll(async () => await hostValue<string[]>(page, "cancels"))
    .toEqual(expect.arrayContaining(oldIds));

  // The old read answered late shows nothing; the new one does.
  await hostCall(page, "replyAll", 99, 0);
  await page.waitForTimeout(1200);
  await expect(drawn(page)).toHaveCount(0);
  await hostCall(page, "replyAll", 5, oldIds.length);
  await expect(runningCharts(page)).toHaveCount(1);
  await expect(drawn(page).first()).toBeAttached();
});

test("a Project of a new revision starts the next subscription with its own JSON", async ({
  page,
}) => {
  await boot(page, project(1, 1));
  await openOperator(page);
  await expect.poll(async () => (await starts(page)).length).toBe(1);
  await closeOperator(page);
  await expect
    .poll(async () => (await hostValue<string[]>(page, "stops")).length)
    .toBe(1);

  await openProject(page, {
    name: "rev2.json",
    mimeType: "application/json",
    buffer: Buffer.from(JSON.stringify(project(1, 2))),
  });
  await expect
    .poll(async () =>
      (await hostValue<any[]>(page, "contexts")).map(
        (p) => p.manifest.projectRevision,
      ),
    )
    .toContain(2);
  await openOperator(page);
  await expect.poll(async () => (await starts(page)).length).toBe(2);
  expect(
    JSON.parse((await starts(page))[1].projectJson).manifest.projectRevision,
  ).toBe(2);
});

test("queries and subscribed series stay within the demand limits", async ({
  page,
}) => {
  await boot(page, project(6));
  await openOperator(page);
  await expect.poll(async () => (await starts(page)).length).toBeGreaterThan(0);
  await expect.poll(() => openCount(page)).toBeGreaterThan(0);
  for (let i = 0; i < 4; i++) {
    await hostCall(page, "replyAll", 5);
    await page.waitForTimeout(300);
  }
  await expect(keyed(page)).toHaveCount(6);
  expect(await runningCharts(page).count()).toBeLessThanOrEqual(
    MAX_LIVE_PLACEMENTS,
  );
  for (const start of await starts(page))
    expect(start.request.seriesIds.length).toBeLessThanOrEqual(MAX_LIVE_SERIES);
  expect(await hostValue<number>(page, "maxOpen")).toBeLessThanOrEqual(
    MAX_LIVE_PLACEMENTS,
  );
  for (const { query } of await queries(page))
    expect(query.seriesIds.length).toBeLessThanOrEqual(MAX_LIVE_SERIES);
});
