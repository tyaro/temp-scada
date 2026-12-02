import { describe, expect, it } from "vitest";
import {
  boundaryKey,
  boundaryPlan,
  isAbortError,
  type TrendData,
} from "@banto-industrial/trend";
import {
  EMPTY_LIVE_TRACK,
  liveTrackAppend,
  type LiveTrack,
} from "./live-buffer";
import {
  CONFIRM_ATTEMPTS,
  boundaryConfirmed,
  confirmedEnd,
  fetchUntilConfirmed,
  historyBins,
  liveAnchor,
  planRefill,
  replaceHistory,
  type LiveAnchor,
} from "./live-confirm";
import { LiveQueryScheduler, RefetchLimiter } from "./live-scheduler";

const HOUR = 3_600_000;
const anchor = (over: Partial<LiveAnchor> = {}): LiveAnchor => ({
  liveFrom: 100_000,
  sessionId: "s1",
  sequence: 50,
  firstSequence: 10,
  ...over,
});
const req = { fromMs: 0, toMs: 100_000 };

describe("confirmation", () => {
  it("(1) the live session committed up to the item before liveFrom", () => {
    const wm = { sessionId: "s1", committedThrough: 49 };
    expect(confirmedEnd(req, wm, anchor())).toBe(100_000);
    expect(boundaryConfirmed({ endMs: 100_000 }, wm, anchor())).toBe(true);
  });

  it("(2) liveFrom is the session's first item: nothing to wait for", () => {
    const a = anchor({ sequence: 10 });
    expect(confirmedEnd(req, null, a)).toBe(100_000);
    expect(
      confirmedEnd(req, { sessionId: "old", committedThrough: 99 }, a),
    ).toBe(100_000);
  });

  it("confirms nothing on a null watermark, another session or a short commit", () => {
    // An uncommitted read: unknownCoverage and a null watermark. Even if the
    // minmax answer is all missing, its end is not taken as final.
    expect(confirmedEnd(req, null, anchor())).toBe(0);
    expect(
      confirmedEnd(req, { sessionId: "s0", committedThrough: 999 }, anchor()),
    ).toBe(0);
    expect(
      confirmedEnd(req, { sessionId: "s1", committedThrough: 48 }, anchor()),
    ).toBe(0);
    expect(
      boundaryConfirmed(
        { endMs: 100_000 },
        { sessionId: "s1", committedThrough: 48 },
        anchor(),
      ),
    ).toBe(false);
  });

  it("ends at toMs when the read stopped before liveFrom, and refills the rest", () => {
    const wm = { sessionId: "s1", committedThrough: 49 };
    // The first read's toMs was fixed before the first live item arrived.
    const end = confirmedEnd({ fromMs: 0, toMs: 90_000 }, wm, anchor());
    expect(end).toBe(90_000);
    expect(boundaryConfirmed({ endMs: 90_000 }, wm, anchor())).toBe(false);
    const plan = planRefill({
      key: "k",
      nowMs: 120_000,
      windowMs: 60_000,
      pens: [{ confirmedEndMs: end, anchor: anchor() }],
      limiter: new RefetchLimiter(),
    });
    expect(plan).toEqual({ fromMs: 60_000, toMs: 120_000, notBefore: 120_000 });
  });

  it("anchors on the first item left after the count limit cut", () => {
    let t: LiveTrack = EMPTY_LIVE_TRACK;
    for (let i = 0; i <= 10; i++)
      t = liveTrackAppend(
        t,
        {
          tMs: i * 1000,
          value: i,
          sessionId: "s1",
          sequence: 100 + i,
          firstSequence: 100,
        },
        { retainMs: HOUR, limit: 10 },
      );
    expect(liveAnchor(t)).toEqual({
      liveFrom: 2000,
      sessionId: "s1",
      sequence: 102,
      firstSequence: 100,
    });
    expect(liveAnchor(EMPTY_LIVE_TRACK)).toBeNull();
  });
});

describe("refill", () => {
  it("reads the whole window once after a 3 h stop, within 1 h", () => {
    const now = 10 * HOUR;
    const plan = planRefill({
      key: "k",
      nowMs: now,
      windowMs: HOUR,
      pens: [
        {
          confirmedEndMs: now - 3 * HOUR,
          anchor: anchor({ liveFrom: now - 5000 }),
        },
      ],
      limiter: new RefetchLimiter(),
    });
    expect(plan).toEqual({ fromMs: now - HOUR, toMs: now, notBefore: now });
    expect(plan!.toMs - plan!.fromMs).toBeLessThanOrEqual(HOUR);
  });

  it("does not chase a hole left of the window or a confirmed pen", () => {
    const base = {
      key: "k",
      nowMs: 10 * HOUR,
      windowMs: HOUR,
      limiter: new RefetchLimiter(),
    };
    const left = anchor({ liveFrom: 9 * HOUR - 1 });
    expect(
      planRefill({ ...base, pens: [{ confirmedEndMs: 0, anchor: left }] }),
    ).toBeNull();
    const ok = anchor({ liveFrom: 9.5 * HOUR });
    expect(
      planRefill({
        ...base,
        pens: [{ confirmedEndMs: 9.5 * HOUR, anchor: ok }],
      }),
    ).toBeNull();
  });

  it("keeps refills under the budget when the count limit keeps moving liveFrom", () => {
    const limiter = new RefetchLimiter();
    const starts: number[] = [];
    // liveFrom moves every second (a retention shorter than the window).
    for (let now = 0; now < 120_000; now += 1000) {
      const plan = planRefill({
        key: "k",
        nowMs: now,
        windowMs: HOUR,
        pens: [
          { confirmedEndMs: now - 1000, anchor: anchor({ liveFrom: now }) },
        ],
        limiter,
      });
      if (plan && plan.notBefore <= now) {
        limiter.record("k", now);
        starts.push(now);
      }
    }
    expect(starts).toEqual(Array.from({ length: 12 }, (_, i) => i * 10_000));
    for (const t of starts)
      expect(
        starts.filter((s) => s > t - 60_000 && s <= t).length,
      ).toBeLessThanOrEqual(6);
  });

  it("drops the old boundary results when the history is replaced", () => {
    const live = { p: { liveFrom: 250, samples: [{ tMs: 250, value: 1 }] } };
    const old: TrendData = {
      range: { startMs: 0, endMs: 300 },
      series: {
        p: {
          binMs: 100,
          bins: [0, 100, 200].map((tMs) => ({ tMs, min: 1, max: 1 })),
        },
      },
    };
    const [req] = boundaryPlan({ history: old, live, penIds: ["p"] });
    expect(req.range).toEqual({ startMs: 200, endMs: 250 });
    const boundary = {
      [boundaryKey("p", 200, 250)]: { tMs: 200, min: 1, max: 1 },
    };
    const fresh: TrendData = {
      range: { startMs: 150, endMs: 250 },
      series: {
        p: {
          binMs: 50,
          bins: [150, 200].map((tMs) => ({ tMs, min: 2, max: 2 })),
        },
      },
    };
    expect(
      replaceHistory(boundary, { history: fresh, live, penIds: ["p"] }),
    ).toEqual({});
  });

  it("splits the point budget by series and width", () => {
    expect(historyBins(1200, 600, 1)).toBe(600);
    expect(historyBins(400.7, 600, 1)).toBe(400);
    expect(historyBins(5000, 5000, 8)).toBe(1000);
    expect(historyBins(0, 600, 1)).toBe(1);
  });
});

describe("waiting for a commit", () => {
  function setup() {
    let now = 0;
    const timers: { at: number; run: () => void }[] = [];
    const scheduler = new LiveQueryScheduler({
      now: () => now,
      setTimer: (run, ms) => {
        const t = { at: now + ms, run };
        timers.push(t);
        return t;
      },
      clearTimer: (t) => {
        const i = timers.indexOf(t as (typeof timers)[number]);
        if (i >= 0) timers.splice(i, 1);
      },
    });
    const flush = () => new Promise((r) => setTimeout(r, 0));
    const advance = async (ms: number) => {
      now += ms;
      for (const t of [...timers])
        if (t.at <= now) {
          timers.splice(timers.indexOf(t), 1);
          t.run();
        }
      await flush();
    };
    return { scheduler, now: () => now, flush, advance };
  }

  it("gives the slot back while A waits, so B's query goes", async () => {
    const h = setup();
    const log: string[] = [];
    let committed = false;
    const a = fetchUntilConfirmed({
      scheduler: h.scheduler,
      placement: "A",
      signature: "x",
      signal: new AbortController().signal,
      now: h.now,
      run: async () => {
        log.push(`A@${h.now()}`);
        return committed;
      },
      confirmed: (r) => r,
    });
    await h.flush();
    expect(h.scheduler.inFlight).toBe(0);
    const b = h.scheduler.submit("B", { kind: "normal" }, async () => {
      log.push(`B@${h.now()}`);
      return "b";
    });
    await expect(b).resolves.toBe("b");
    committed = true;
    await h.advance(10_000);
    await expect(a).resolves.toBe(true);
    expect(log).toEqual(["A@0", "B@0", "A@10000"]);
  });

  it("fails after six attempts and stops on abort", async () => {
    const h = setup();
    let calls = 0;
    const a = fetchUntilConfirmed({
      scheduler: h.scheduler,
      placement: "A",
      signature: "x",
      signal: new AbortController().signal,
      now: h.now,
      run: async () => (calls++, false),
      confirmed: (r) => r,
    }).catch((e: Error) => e.name);
    for (let i = 0; i < CONFIRM_ATTEMPTS; i++) await h.advance(10_000);
    await expect(a).resolves.toBe("LiveUnconfirmedError");
    expect(calls).toBe(CONFIRM_ATTEMPTS);

    const controller = new AbortController();
    calls = 0;
    const b = fetchUntilConfirmed({
      scheduler: h.scheduler,
      placement: "B",
      signature: "y",
      signal: controller.signal,
      now: h.now,
      run: async () => (calls++, false),
      confirmed: (r) => r,
    }).catch((e: unknown) => isAbortError(e));
    await h.flush();
    controller.abort();
    await h.advance(60_000);
    await expect(b).resolves.toBe(true);
    expect(calls).toBe(1);
    expect(h.scheduler.waiting).toBe(0);
  });
});
