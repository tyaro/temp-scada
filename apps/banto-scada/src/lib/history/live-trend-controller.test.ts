import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HistoryQuery } from "../history-contract";
import type { Project } from "../project";
import type { TrendDefinition } from "../trend-definitions";
import { editorLiveStart } from "../../native/live-trend";
import {
  LIVE_WAITING_REASON,
  LiveTrendController,
  type LiveTrendView,
} from "./live-trend-controller";
import type { HistorySource } from "./presentation";
import { livePenId } from "./trend-adapter";
import type { HistoryContext } from "./workspace-model";

const T0 = 1_800_000_000_000;
const WINDOW = 600_000;
const PEN1 = livePenId("s:1", "seg:1");

function definition(id: string, seriesIds: string[]): TrendDefinition {
  return {
    id,
    name: "温度",
    historianNamespace: "archive:main",
    pens: seriesIds.map((seriesId, i) => ({
      id: `pen:${i}`,
      seriesId,
      color: "#336699",
    })),
    windowMs: WINDOW,
    mode: "minmax",
    maxPointsPerSeries: 600,
  };
}
const project = {
  trends: [
    definition("trend:1", ["s:1", "s:2"]),
    definition("trend:2", ["s:3"]),
    definition("trend:3", ["s:1"]),
  ],
} as unknown as Project;
function context(
  contextId = "ctx:1",
  historianNamespace = "archive:main",
): HistoryContext {
  return {
    version: 3,
    kind: "historyContext",
    contextId,
    historianNamespace,
    projectId: "p",
    projectRevision: 1,
    series: [
      {
        seriesId: "s:1",
        label: "温度",
        live: {
          segmentId: "seg:1",
          valueType: "number",
          unit: "℃",
          periodMs: 1000,
        },
      },
      { seriesId: "s:2", label: "運転", liveUnavailable: "recorderStopped" },
      {
        seriesId: "s:3",
        label: "圧力",
        live: {
          segmentId: "seg:3",
          valueType: "number",
          unit: "kPa",
          periodMs: 1000,
        },
      },
    ],
  };
}

type Watermark = { sessionId: string; committedThrough: number } | null;
/** A valid minmax result for `query`: every bin `value` in `segmentId`. */
function result(
  query: HistoryQuery,
  options: { watermark?: Watermark; value?: number; segmentId?: string } = {},
) {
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
    series: query.seriesIds.map((seriesId) => {
      const segmentId = options.segmentId ?? `seg:${seriesId.slice(2)}`;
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
          min: options.value ?? 1,
          max: options.value ?? 1,
          validCount: 2,
          invalidCount: 0,
          state: "complete",
          segmentId,
          source: "real",
        })),
        coverage: [],
        watermark: options.watermark ?? null,
      };
    }),
  };
}

function harness(
  options: {
    startReply?: (args: Record<string, unknown>) => unknown;
    hidden?: () => boolean;
    onContext?: (context: HistoryContext | undefined) => void;
  } = {},
) {
  const log: [string, Record<string, unknown> | undefined][] = [];
  let subs = 0;
  let handler: ((event: { payload: unknown }) => void) | null = null;
  const unlisten = vi.fn();
  const invoke = vi.fn(
    async (command: string, args?: Record<string, unknown>) => {
      log.push([command, args]);
      if (command === "history_live_start")
        return options.startReply
          ? options.startReply(args!)
          : { subscriptionId: `sub-${++subs}` };
      if (command === "history_live_stop") return true;
      return null;
    },
  );
  const calls: {
    query: HistoryQuery;
    signal: AbortSignal;
    resolve(value: unknown): void;
    reject(error: unknown): void;
  }[] = [];
  const source: HistorySource = {
    query(query, { signal }) {
      return new Promise((resolve, reject) => {
        calls.push({ query, signal, resolve, reject });
        // Like the host: a cancelled query settles once it stopped.
        signal.addEventListener("abort", () => reject(Error("failed")));
      });
    },
  };
  const refreshContext = vi.fn();
  const views = new Map<string, LiveTrendView | undefined>();
  const controller = new LiveTrendController({
    invoke: invoke as never,
    listen: (async (_event: string, h: (e: { payload: unknown }) => void) => {
      handler = h;
      return unlisten;
    }) as never,
    source,
    start: editorLiveStart,
    refreshContext,
    hidden: options.hidden,
    onContext: options.onContext,
    onChange: (key, view) => views.set(key, view),
  });
  const emit = (payload: Record<string, unknown>) =>
    handler!({ payload: { contextId: "ctx:1", ...payload } });
  const batch = (
    subscriptionId: string,
    sequence: number,
    tMs: number,
    item: Partial<{ seriesId: string; segmentId: string; value: number }> = {},
    contextId = "ctx:1",
  ) =>
    emit({
      kind: "batch",
      subscriptionId,
      contextId,
      sessionId: "rec",
      sequence,
      firstSequence: 1,
      items: [{ seriesId: "s:1", segmentId: "seg:1", tMs, value: 5, ...item }],
    });
  const starts = () =>
    log
      .filter(([c]) => c === "history_live_start")
      .map(([, a]) => (a!.request as { seriesIds: string[] }).seriesIds);
  const normal = () => calls.filter((c) => c.query.maxPointsPerSeries !== 1);
  const boundary = () => calls.filter((c) => c.query.maxPointsPerSeries === 1);
  return {
    controller,
    log,
    calls,
    normal,
    boundary,
    starts,
    emit,
    batch,
    refreshContext,
    unlisten,
    views,
    handlerSet: () => handler !== null,
  };
}

const flush = () => vi.advanceTimersByTimeAsync(0);
const series = (view: LiveTrendView | undefined, id = PEN1) =>
  view?.data?.series[id];

/** One placement of trend:1 running on sub-1. */
async function running(options: Parameters<typeof harness>[0] = {}) {
  const h = harness(options);
  h.controller.setContext(project, context());
  h.controller.show([{ key: "a", definitionId: "trend:1", widthPx: 300 }]);
  await flush();
  return h;
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(T0);
});
afterEach(() => {
  vi.useRealTimers();
});

describe("subscription and live", () => {
  it("subscribes first, then reads the window, and the line extends on batches", async () => {
    const h = await running();
    expect(h.starts()).toEqual([["s:1"]]);
    expect(h.controller.subscriptionId).toBe("sub-1");
    expect(h.normal()).toHaveLength(1);
    const q = h.normal()[0].query;
    expect([q.fromMs, q.toMs, q.mode, q.seriesIds]).toEqual([
      T0 - WINDOW,
      T0,
      "minmax",
      ["s:1", "s:2"],
    ]);
    // 300 px wide → 300 bins (below 600 points and 8000 / 2).
    expect(q.maxPointsPerSeries).toBe(300);
    h.batch("sub-1", 5, T0 + 100);
    await vi.advanceTimersByTimeAsync(1000);
    const first = h.controller.view("a")!;
    expect(first.status).toBe("running");
    expect(first.pens.find((p) => p.id === PEN1)).toMatchObject({
      live: true,
      unit: "℃",
      label: "温度",
      liveReason: null,
    });
    const end1 = first.data!.range.endMs;
    h.batch("sub-1", 6, T0 + 1100, { value: 7 });
    await vi.advanceTimersByTimeAsync(1000);
    const next = h.controller.view("a")!;
    expect(next.data!.range.endMs).toBeGreaterThan(end1);
    expect(series(next)!.bins.some((b) => b.max === 7)).toBe(true);
  });

  it("drops events of another subscription or context", async () => {
    const h = await running();
    h.batch("sub-old", 5, T0 + 100);
    h.batch("sub-1", 6, T0 + 200, {}, "ctx:other");
    await vi.advanceTimersByTimeAsync(1000);
    expect(series(h.controller.view("a"))).toBeUndefined();
  });

  it("accepts events of the new subscription that arrive before its start reply", async () => {
    let emitEarly: (() => void) | null = null;
    const h = harness({
      startReply: async () => {
        emitEarly?.();
        return { subscriptionId: "sub-early" };
      },
    });
    emitEarly = () => {
      h.batch("sub-early", 5, T0 + 100);
      h.batch("sub-other", 6, T0 + 200, { value: 99 });
    };
    h.controller.setContext(project, context());
    h.controller.show([{ key: "a", definitionId: "trend:1", widthPx: 300 }]);
    await vi.advanceTimersByTimeAsync(1000);
    // The listener was registered before the start.
    expect(h.handlerSet()).toBe(true);
    const bins = series(h.controller.view("a"))!.bins;
    expect(bins.some((b) => b.max === 5)).toBe(true);
    expect(bins.some((b) => b.max === 99)).toBe(false);
  });

  it("re-reads the context on contextChanged of the current subscription only", async () => {
    const h = await running();
    h.batch("sub-1", 5, T0 + 100);
    h.emit({ kind: "contextChanged", subscriptionId: "sub-old" });
    expect(h.refreshContext).not.toHaveBeenCalled();
    h.emit({ kind: "contextChanged", subscriptionId: "sub-1" });
    expect(h.refreshContext).toHaveBeenCalledTimes(1);
    expect(h.controller.subscriptionId).toBeNull();
    await vi.advanceTimersByTimeAsync(1000);
    // The old line is broken; nothing more is accepted from sub-1.
    h.batch("sub-1", 6, T0 + 1100);
    await vi.advanceTimersByTimeAsync(1000);
    expect(series(h.controller.view("a"))).toBeUndefined();
    // The new context (a new contextId) retires the old reads and subscribes anew.
    const old = h.normal()[0];
    h.controller.setContext(project, context("ctx:2"));
    await flush();
    expect(old.signal.aborted).toBe(true);
    expect(h.starts()).toHaveLength(2);
    expect(h.controller.subscriptionId).toBe("sub-2");
  });

  it("re-reads the context when the start says staleContext", async () => {
    const h = await running({
      startReply: () => Promise.reject("staleContext"),
    });
    expect(h.refreshContext).toHaveBeenCalledTimes(1);
    expect(h.controller.subscriptionId).toBeNull();
    await vi.advanceTimersByTimeAsync(5000);
    // Not retried against the same context.
    expect(h.starts()).toHaveLength(1);
    expect(h.controller.view("a")!.liveError).toBe("staleContext");
    // History is still read.
    expect(h.normal()).toHaveLength(1);
  });

  it("does not retry staleContext when the refresh publishes undefined first", async () => {
    const h = await running({
      startReply: () => Promise.reject("staleContext"),
    });
    expect(h.refreshContext).toHaveBeenCalledTimes(1);
    h.controller.setContext(project, undefined);
    await flush();
    h.controller.setContext(project, context());
    await vi.advanceTimersByTimeAsync(5000);
    expect(h.starts()).toHaveLength(1);
    expect(h.refreshContext).toHaveBeenCalledTimes(1);
  });

  it("restarts when only the historian namespace changes and drops the old subscription", async () => {
    const h = await running();
    h.batch("sub-1", 5, T0 + 100);
    const old = h.normal()[0];
    const other = {
      trends: project.trends!.map((t) => ({
        ...t,
        historianNamespace: "archive:other",
      })),
    } as unknown as Project;
    h.controller.setContext(other, context("ctx:1", "archive:other"));
    await flush();
    expect(old.signal.aborted).toBe(true);
    expect(h.starts()).toHaveLength(2);
    expect(h.controller.subscriptionId).toBe("sub-2");
    // Late reply of the old read and events of the old subscription.
    old.resolve(result(old.query, { value: 99 }));
    h.batch("sub-1", 6, T0 + 200, { value: 77 });
    await vi.advanceTimersByTimeAsync(1000);
    const bins = series(h.controller.view("a"))?.bins ?? [];
    expect(bins.some((b) => b.max === 99 || b.max === 77)).toBe(false);
  });

  it("keeps the history and reads when a resize keeps the same bins", async () => {
    const h = await running();
    h.controller.show([{ key: "a", definitionId: "trend:1", widthPx: 1000 }]);
    await flush();
    const reads = h.normal().length;
    const first = h.normal()[reads - 1];
    first.resolve(result(first.query));
    await vi.advanceTimersByTimeAsync(1000);
    const before = series(h.controller.view("a"));
    expect(before).toBeDefined();
    // 1000 px and 1200 px both reach maxPointsPerSeries (600).
    h.controller.show([{ key: "a", definitionId: "trend:1", widthPx: 1200 }]);
    await vi.advanceTimersByTimeAsync(1000);
    expect(h.normal()).toHaveLength(reads);
    expect(first.signal.aborted).toBe(false);
    expect(series(h.controller.view("a"))).toBeDefined();
    expect(h.starts()).toHaveLength(1);
  });

  it("does not retry a staleContext start on a width change alone", async () => {
    const h = await running({
      startReply: () => Promise.reject("staleContext"),
    });
    h.controller.setContext(project, undefined);
    await flush();
    h.controller.setContext(project, context());
    await flush();
    h.controller.show([{ key: "a", definitionId: "trend:1", widthPx: 200 }]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(h.starts()).toHaveLength(1);
    expect(h.refreshContext).toHaveBeenCalledTimes(1);
  });

  it("keeps an active placement active when its width changes while another waits", async () => {
    const h = harness();
    h.controller.setContext(project, context());
    const place = (key: string, widthPx = 300) => ({
      key,
      definitionId: "trend:3",
      widthPx,
    });
    h.controller.show(["a", "b", "c", "d", "e"].map((k) => place(k)));
    await flush();
    const status = () =>
      ["a", "b", "c", "d", "e"].map((k) => h.controller.view(k)?.status);
    expect(status()).toEqual([
      "running",
      "running",
      "running",
      "running",
      "waiting",
    ]);
    for (let i = 0; i < 6; i++) {
      for (const c of h.normal()) c.resolve(result(c.query));
      await flush();
    }
    h.controller.show([place("a", 200)]);
    for (let i = 0; i < 6; i++) {
      for (const c of h.normal()) c.resolve(result(c.query));
      await flush();
    }
    expect(status()).toEqual([
      "running",
      "running",
      "running",
      "running",
      "waiting",
    ]);
    // History is re-read at the new width.
    expect(h.normal().some((c) => c.query.maxPointsPerSeries === 200)).toBe(
      true,
    );
  });

  it("breaks listed series, and every series on a session reset", async () => {
    const h = harness();
    h.controller.setContext(project, context());
    h.controller.show([
      { key: "a", definitionId: "trend:1", widthPx: 300 },
      { key: "b", definitionId: "trend:2", widthPx: 300 },
    ]);
    await flush();
    const pen3 = livePenId("s:3", "seg:3");
    const both = (seq: number, t: number) =>
      h.emit({
        kind: "batch",
        subscriptionId: "sub-1",
        sessionId: "rec",
        sequence: seq,
        firstSequence: 1,
        items: [
          { seriesId: "s:1", segmentId: "seg:1", tMs: t, value: 1 },
          { seriesId: "s:3", segmentId: "seg:3", tMs: t, value: 2 },
        ],
      });
    both(5, T0 + 100);
    h.emit({
      kind: "break",
      subscriptionId: "sub-1",
      seriesIds: ["s:1"],
      reason: "overflow",
    });
    await vi.advanceTimersByTimeAsync(1000);
    expect(series(h.controller.view("a"))).toBeUndefined();
    expect(series(h.controller.view("b"), pen3)).toBeDefined();
    h.emit({
      kind: "break",
      subscriptionId: "sub-1",
      seriesIds: [],
      reason: "session",
    });
    await vi.advanceTimersByTimeAsync(1000);
    expect(series(h.controller.view("b"), pen3)).toBeUndefined();
  });

  it("starts a new pen for a new segment and keeps the old segment's history", async () => {
    const h = await running();
    const read = h.normal()[0];
    read.resolve(
      result(read.query, {
        watermark: { sessionId: "rec", committedThrough: 10 },
      }),
    );
    await flush();
    h.batch("sub-1", 5, T0 + 100);
    h.batch("sub-1", 6, T0 + 1100, { segmentId: "seg:9", value: 3 });
    await vi.advanceTimersByTimeAsync(1000);
    const view = h.controller.view("a")!;
    const pen9 = livePenId("s:1", "seg:9");
    expect(
      view.pens.filter((p) => p.seriesId === "s:1").map((p) => [p.id, p.live]),
    ).toEqual([
      [PEN1, false],
      [pen9, true],
    ]);
    // Unit of the new segment from the context mapping.
    expect(view.pens.find((p) => p.id === pen9)!.unit).toBe("℃");
    // Old segment: history only, no live after T0.
    const old = series(view)!;
    expect(old.bins.some((b) => b.tMs >= T0 && b.max !== null)).toBe(false);
    expect(old.bins.some((b) => b.max === 1)).toBe(true);
    expect(series(view, pen9)!.bins.some((b) => b.max === 3)).toBe(true);
  });
});

describe("history", () => {
  it("re-reads after an unconfirmed initial read and stops once the commit covers live", async () => {
    const h = await running();
    h.batch("sub-1", 5, T0 - 500);
    const first = h.normal()[0];
    // Read before the commit: unknownCoverage, watermark null.
    first.resolve(result(first.query, { watermark: null }));
    await vi.advanceTimersByTimeAsync(1000);
    expect(h.normal()).toHaveLength(2);
    const second = h.normal()[1];
    expect(second.query.seriesIds).toEqual(first.query.seriesIds);
    second.resolve(
      result(second.query, {
        watermark: { sessionId: "rec", committedThrough: 4 },
      }),
    );
    await vi.advanceTimersByTimeAsync(60_000);
    expect(h.normal()).toHaveLength(2);
  });

  it("keeps the refetch budget while the history stays unconfirmed", async () => {
    const h = await running();
    h.batch("sub-1", 5, T0 + 100);
    h.normal()[0].resolve(result(h.normal()[0].query));
    await vi.advanceTimersByTimeAsync(1000);
    h.normal()[1].resolve(result(h.normal()[1].query));
    await vi.advanceTimersByTimeAsync(5000);
    expect(h.normal()).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(5000);
    expect(h.normal()).toHaveLength(3);
  });

  it("stops refilling after a refill fails", async () => {
    const h = await running();
    h.batch("sub-1", 5, T0 + 100);
    h.normal()[0].resolve(result(h.normal()[0].query));
    await vi.advanceTimersByTimeAsync(1000);
    expect(h.normal()).toHaveLength(2);
    h.normal()[1].reject(Error("database is locked"));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(h.normal()).toHaveLength(2);
    expect(h.controller.view("a")?.historyError).toBeDefined();
  });

  it("retries a boundary read until confirmed, and withdraws it when it leaves the plan", async () => {
    const h = await running();
    const liveFrom = T0 - 4999;
    h.batch("sub-1", 5, liveFrom);
    const read = h.normal()[0];
    read.resolve(
      result(read.query, {
        watermark: { sessionId: "rec", committedThrough: 4 },
      }),
    );
    await vi.advanceTimersByTimeAsync(1000);
    expect(h.boundary()).toHaveLength(1);
    const b1 = h.boundary()[0];
    expect([b1.query.fromMs, b1.query.toMs]).toEqual([T0 - 6000, liveFrom]);
    b1.resolve(result(b1.query, { watermark: null, value: 8 }));
    await vi.advanceTimersByTimeAsync(9000);
    expect(h.boundary()).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(2000);
    expect(h.boundary()).toHaveLength(2);
    const b2 = h.boundary()[1];
    b2.resolve(
      result(b2.query, {
        watermark: { sessionId: "rec", committedThrough: 4 },
        value: 8,
      }),
    );
    await vi.advanceTimersByTimeAsync(1000);
    const bins = series(h.controller.view("a"))!.bins;
    expect(bins.find((b) => b.tMs === T0 - 6000)?.max).toBe(8);

    // A second boundary (after a break and a new liveFrom) is withdrawn when
    // the line breaks again while it waits for its retry.
    h.emit({
      kind: "break",
      subscriptionId: "sub-1",
      seriesIds: ["s:1"],
      reason: "clockEpoch",
    });
    h.batch("sub-1", 7, T0 - 2999);
    await vi.advanceTimersByTimeAsync(1000);

    // The new liveFrom is not committed in the old read: the window is re-read.
    expect(h.normal()).toHaveLength(2);
    const refill = h.normal()[1];
    refill.resolve(
      result(refill.query, {
        watermark: { sessionId: "rec", committedThrough: 6 },
      }),
    );
    await vi.advanceTimersByTimeAsync(1000);
    // The boundary planned on the old read is aborted once the re-read
    // replaced the history; the new one waits.
    const pending = h.boundary().length;
    expect(pending).toBe(4);
    expect(h.boundary()[2].signal.aborted).toBe(true);
    const last = h.boundary()[3];
    expect(last.query.toMs).toBe(T0 - 2999);
    last.resolve(result(last.query, { watermark: null }));
    await vi.advanceTimersByTimeAsync(1000);
    h.emit({
      kind: "break",
      subscriptionId: "sub-1",
      seriesIds: ["s:1"],
      reason: "overflow",
    });
    await vi.advanceTimersByTimeAsync(20_000);
    expect(h.boundary()).toHaveLength(pending);
  });

  it("lets the HistoryWorkspace search go first", async () => {
    const h = harness();
    h.controller.workspaceBusy(true);
    h.controller.setContext(project, context());
    h.controller.show([{ key: "a", definitionId: "trend:1", widthPx: 300 }]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(h.calls).toHaveLength(0);
    h.controller.workspaceBusy(false);
    await flush();
    expect(h.calls).toHaveLength(1);
  });

  it("queues one-off reads (the tuning window's CSV) behind the search, one at a time, and withdraws only the closed window's (#464 review)", async () => {
    const h = harness();
    const raw = (requestId: string) =>
      ({
        version: 1,
        kind: "query",
        requestId,
        seriesIds: ["s:1"],
        fromMs: T0 - 60_000,
        toMs: T0,
        mode: "raw",
        maxPointsPerSeries: 2000,
      }) as HistoryQuery;
    h.controller.workspaceBusy(true);
    const a = new AbortController();
    const b = new AbortController();
    const readA = h.controller.read("csv:a", raw("a"), a.signal);
    const readB = h.controller.read("csv:b", raw("b"), b.signal);
    const settledA = readA.catch((error: Error) => error.name);
    const settledB = readB.catch((error: Error) => error.name);
    await vi.advanceTimersByTimeAsync(5000);
    // 履歴の窓の検索が先。
    expect(h.calls).toHaveLength(0);
    h.controller.workspaceBusy(false);
    await flush();
    // ホストへは 1 本ずつ。
    expect(h.calls.map((c) => c.query.requestId)).toEqual(["a"]);
    // 待っている窓を閉じると、その窓の読みだけが外れる。
    b.abort();
    expect(await settledB).toBe("AbortError");
    expect(h.calls[0].signal.aborted).toBe(false);
    // 読んでいる窓を閉じると、その問い合わせを取り消す。
    a.abort();
    expect(await settledA).toBe("AbortError");
    expect(h.calls[0].signal.aborted).toBe(true);
    await flush();
    expect(h.calls).toHaveLength(1);
  });

  it("drops a closed window's read queue, after a finished read too (#464 review)", async () => {
    const h = harness();
    const query = {
      version: 1,
      kind: "query",
      requestId: "a",
      seriesIds: ["s:1"],
      fromMs: T0 - 60_000,
      toMs: T0,
      mode: "raw",
      maxPointsPerSeries: 2000,
    } as HistoryQuery;
    const read = h.controller
      .read("csv:a", query, new AbortController().signal)
      .catch(() => "settled");
    await flush();
    h.calls[0].resolve(Error("not a reply"));
    await read;
    // 読み終えても行列は残り、窓を閉じたら外れる。
    expect(h.controller.queuedPlacements).toBe(1);
    h.controller.retireRead("csv:a");
    expect(h.controller.queuedPlacements).toBe(0);
    // 待っている読みも、閉じれば外れる。
    h.controller.workspaceBusy(true);
    const waiting = h.controller
      .read("csv:b", { ...query, requestId: "b" }, new AbortController().signal)
      .catch((error: Error) => error.name);
    h.controller.retireRead("csv:b");
    expect(await waiting).toBe("AbortError");
    expect(h.controller.queuedPlacements).toBe(0);
  });
});

describe("placements and demand", () => {
  it("lets the fifth placement wait until one hides", async () => {
    const h = harness();
    h.controller.setContext(project, context());
    h.controller.show(
      ["a", "b", "c", "d", "e"].map((key) => ({
        key,
        definitionId: "trend:3",
        widthPx: 300,
      })),
    );
    await flush();
    expect(h.controller.view("e")).toMatchObject({
      status: "waiting",
      reason: LIVE_WAITING_REASON,
    });
    expect(h.controller.view("d")!.status).toBe("running");
    h.controller.hide("a");
    await flush();
    expect(h.views.get("a")).toBeUndefined();
    expect(h.controller.view("e")!.status).toBe("running");
  });

  it("drops a hidden placement's series from the subscription after 30 s", async () => {
    const h = harness();
    h.controller.setContext(project, context());
    h.controller.show([
      { key: "a", definitionId: "trend:1", widthPx: 300 },
      { key: "b", definitionId: "trend:2", widthPx: 300 },
    ]);
    await flush();
    expect(h.starts()).toEqual([["s:1", "s:3"]]);
    h.controller.hide("b");
    await vi.advanceTimersByTimeAsync(29_000);
    expect(h.starts()).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(2000);
    expect(h.starts()).toEqual([["s:1", "s:3"], ["s:1"]]);
  });

  it("exposes recorderStopped pens and livePlan issues", async () => {
    const h = await running();
    const view = h.controller.view("a")!;
    expect(view.pens.find((p) => p.seriesId === "s:2")).toMatchObject({
      liveReason: "recorderStopped",
      live: false,
      segmentId: null,
    });
    h.controller.show([{ key: "x", definitionId: "trend:none", widthPx: 300 }]);
    expect(h.controller.view("x")).toMatchObject({
      status: "issue",
      reason: "保存トレンド定義が見つかりません",
      data: null,
    });
  });

  it("runs a definition made on the spot and restarts only when it changes (#311 F6b)", async () => {
    const h = harness();
    h.controller.setContext(project, context());
    const tuning = definition("tuning.eq", ["s:1"]);
    h.controller.show([
      { key: "t", definitionId: tuning.id, definition: tuning, widthPx: 300 },
    ]);
    await flush();
    expect(h.starts()).toEqual([["s:1"]]);
    expect(h.normal()).toHaveLength(1);
    expect(h.normal()[0].query.seriesIds).toEqual(["s:1"]);
    expect(h.controller.view("t")!.status).toBe("running");
    // 同じ object・同じ幅なら読み直さない。
    h.controller.show([
      { key: "t", definitionId: tuning.id, definition: tuning, widthPx: 300 },
    ]);
    await flush();
    expect(h.normal()).toHaveLength(1);
    // 中身が変われば（同じ ID でも）その定義で読み直す。
    const wider = definition("tuning.eq", ["s:1", "s:2"]);
    h.controller.show([
      { key: "t", definitionId: wider.id, definition: wider, widthPx: 300 },
    ]);
    await flush();
    expect(h.normal().at(-1)!.query.seriesIds).toEqual(["s:1", "s:2"]);
    // Project に無い ID でも、その場の定義なら issue にならない。
    expect(project.trends?.some((row) => row.id === "tuning.eq")).toBe(false);
  });

  it("tells the context it runs on (#311 F6b)", () => {
    const seen: (string | undefined)[] = [];
    const h = harness({ onContext: (c) => seen.push(c?.contextId) });
    h.controller.setContext(project, context());
    h.controller.setContext(project, undefined);
    expect(seen).toEqual(["ctx:1", undefined]);
  });

  it("does not rebuild the view while hidden, but keeps the samples", async () => {
    let hidden = false;
    const h = await running({ hidden: () => hidden });
    hidden = true;
    h.batch("sub-1", 5, T0 + 100);
    await vi.advanceTimersByTimeAsync(2000);
    expect(series(h.controller.view("a"))).toBeUndefined();
    hidden = false;
    await vi.advanceTimersByTimeAsync(1000);
    expect(series(h.controller.view("a"))).toBeDefined();
  });

  it("dispose stops the subscription, unlistens and cancels the reads", async () => {
    const h = await running();
    const read = h.normal()[0];
    h.controller.dispose();
    await flush();
    expect(read.signal.aborted).toBe(true);
    expect(h.unlisten).toHaveBeenCalled();
    expect(h.log.some(([c]) => c === "history_live_stop")).toBe(true);
  });
});
