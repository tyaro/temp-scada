import { describe, expect, it, vi } from "vitest";
import {
  LIVE_TREND_EVENT,
  listenLive,
  parseLiveTrendEvent,
  runtimeLiveStart,
  startLive,
  stopLive,
  type LiveTrendEvent,
} from "./live-trend";

const base = { subscriptionId: "s1", contextId: "c1" };
const batch = {
  ...base,
  kind: "batch",
  sessionId: "ses",
  sequence: 5,
  firstSequence: 1,
  items: [
    { seriesId: "a", segmentId: "g", tMs: 1000, value: 1.5 },
    { seriesId: "b", segmentId: "g", tMs: 1000, value: null },
  ],
};
const request = {
  contextId: "c1",
  historianNamespace: "ns",
  seriesIds: ["a"],
};
const item = { seriesId: "a", segmentId: "g", tMs: 1, value: 1 };

describe("parseLiveTrendEvent", () => {
  it("parses each kind", () => {
    expect(parseLiveTrendEvent(batch)).toEqual(batch);
    const brk = {
      ...base,
      kind: "break",
      seriesIds: ["a"],
      reason: "clockEpoch",
    };
    expect(parseLiveTrendEvent(brk)).toEqual(brk);
    const ctx = { ...base, kind: "contextChanged" };
    expect(parseLiveTrendEvent(ctx)).toEqual(ctx);
  });

  it("rejects malformed payloads without throwing", () => {
    const bad: unknown[] = [
      null,
      "x",
      [],
      { ...base },
      { ...base, kind: "other" },
      { kind: "contextChanged", contextId: "c" },
      { ...batch, sequence: 1.5 },
      { ...batch, sequence: -1 },
      { ...batch, firstSequence: 9 },
      { ...batch, sessionId: "" },
      { ...batch, items: "no" },
      { ...batch, items: [{ ...item, tMs: 1.5 }] },
      { ...batch, items: [{ ...item, value: "1" }] },
      { ...batch, items: [{ ...item, value: NaN }] },
      { ...batch, items: [{ seriesId: "a", tMs: 1, value: 1 }] },
      { ...base, kind: "break", seriesIds: ["a"], reason: "boom" },
      { ...base, kind: "break", seriesIds: [1], reason: "overflow" },
    ];
    for (const payload of bad) expect(parseLiveTrendEvent(payload)).toBeNull();
  });
});

describe("start / stop", () => {
  it("editor sends the project JSON and the request", async () => {
    const invoke = vi.fn().mockResolvedValue({ subscriptionId: "s1" });
    const project = { manifest: { projectId: "p" } } as never;
    expect(await startLive(invoke, request, { project })).toEqual({
      subscriptionId: "s1",
    });
    expect(invoke).toHaveBeenCalledWith("history_live_start", {
      projectJson: JSON.stringify(project),
      request,
    });
  });

  it("runtime sends the request only", async () => {
    const invoke = vi.fn().mockResolvedValue({ subscriptionId: "s2" });
    expect(
      await startLive(invoke, request, { start: runtimeLiveStart }),
    ).toEqual({ subscriptionId: "s2" });
    expect(invoke).toHaveBeenCalledWith("runtime_history_live_start", {
      request,
    });
  });

  it("passes the host's error code through, and failed otherwise", async () => {
    expect(
      await startLive(vi.fn().mockRejectedValue("staleContext"), request),
    ).toEqual({ error: "staleContext" });
    expect(
      await startLive(vi.fn().mockRejectedValue(new Error("x")), request),
    ).toEqual({ error: "failed" });
    expect(await startLive(vi.fn().mockResolvedValue({}), request)).toEqual({
      error: "failed",
    });
  });

  it("stops by subscription id and tells a confirmed stop from a failed one", async () => {
    const ok = vi.fn().mockResolvedValue(null);
    await expect(stopLive(ok, "s1")).resolves.toBe(true);
    expect(ok).toHaveBeenCalledWith("history_live_stop", {
      subscriptionId: "s1",
    });
    const failed = vi.fn().mockRejectedValue("gone");
    await expect(stopLive(failed, "s1")).resolves.toBe(false);
  });
});

describe("listenLive", () => {
  it("delivers valid events and drops malformed ones", async () => {
    let handler: (event: { payload: unknown }) => void = () => {};
    const off = vi.fn();
    const listen = vi.fn(async (_name: string, h: typeof handler) => {
      handler = h;
      return off;
    });
    const got: LiveTrendEvent[] = [];
    const unlisten = await listenLive(listen as never, (e) => got.push(e));
    expect(listen.mock.calls[0][0]).toBe(LIVE_TREND_EVENT);
    handler({ payload: { nope: 1 } });
    handler({ payload: batch });
    expect(got).toHaveLength(1);
    expect(got[0].kind).toBe("batch");
    unlisten();
    expect(off).toHaveBeenCalled();
  });
});
