import { describe, expect, it } from "vitest";
import { isAbortError } from "@banto-industrial/trend";
import {
  LiveQueryScheduler,
  RefetchLimiter,
  type LiveQuerySlot,
} from "./live-scheduler";

const normal: LiveQuerySlot = { kind: "normal" };
const boundary = (signature: string): LiveQuerySlot => ({
  kind: "boundary",
  signature,
});

/** A scheduler with a hand-driven clock and a host whose queries we settle. */
function harness() {
  let now = 0;
  const timers: { at: number; run: () => void }[] = [];
  const s = new LiveQueryScheduler({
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
  const started: {
    name: string;
    signal: AbortSignal;
    resolve: (v: string) => void;
    reject: (e: unknown) => void;
  }[] = [];
  const outcomes: string[] = [];
  const submit = (
    placement: string,
    slot: LiveQuerySlot,
    name: string,
    notBefore?: number,
  ) =>
    s
      .submit(
        placement,
        slot,
        (signal) =>
          new Promise<string>((resolve, reject) =>
            started.push({ name, signal, resolve, reject }),
          ),
        { notBefore },
      )
      .then(
        (v) => outcomes.push(`${name}:${v}`),
        (e) => outcomes.push(`${name}:${isAbortError(e) ? "abort" : "error"}`),
      );
  const flush = () => new Promise((r) => setTimeout(r, 0));
  const finish = async (value = "ok") => {
    started[started.length - 1].resolve(value);
    await flush();
  };
  const advance = async (ms: number) => {
    now += ms;
    for (const t of [...timers])
      if (t.at <= now) {
        timers.splice(timers.indexOf(t), 1);
        t.run();
      }
    await flush();
  };
  return {
    s,
    submit,
    started,
    outcomes,
    flush,
    finish,
    advance,
    names: () => started.map((x) => x.name),
  };
}

describe("live query scheduler", () => {
  it("keeps an emptied queue until cancel, which drops it (#464 review)", async () => {
    const h = harness();
    h.submit("csv:a", normal, "a");
    await h.finish();
    expect(h.outcomes).toEqual(["a:ok"]);
    expect(h.s.placements).toBe(1);
    h.s.cancel("csv:a");
    expect(h.s.placements).toBe(0);
  });
  it("holds one query at a time and takes placements in turns", async () => {
    const h = harness();
    h.submit("Z", normal, "z");
    h.submit("A", normal, "a1");
    h.submit("A", boundary("x"), "a2");
    h.submit("B", normal, "b1");
    h.submit("C", normal, "c1");
    expect(h.names()).toEqual(["z"]);
    expect(h.s.inFlight).toBe(1);
    expect(h.s.waiting).toBe(4);
    for (let i = 0; i < 5; i++) await h.finish();
    // A's boundary goes before its normal read; one query per turn.
    expect(h.names()).toEqual(["z", "a2", "b1", "c1", "a1"]);
    expect(h.outcomes).toEqual(["z:ok", "a2:ok", "b1:ok", "c1:ok", "a1:ok"]);
    expect(h.s.inFlight).toBe(0);
  });

  it("replaces the waiting normal read and only the same boundary signature", async () => {
    const h = harness();
    h.submit("B", normal, "busy");
    h.submit("A", normal, "n1");
    h.submit("A", normal, "n2");
    h.submit("A", boundary("x"), "x1");
    h.submit("A", boundary("y"), "y1");
    h.submit("A", boundary("x"), "x2");
    await h.flush();
    expect(h.outcomes).toEqual(["n1:abort", "x1:abort"]);
    // Four placements × (1 + 8) is the bound; here A waits with 3.
    expect(h.s.waiting).toBe(3);
    await h.finish();
    expect(h.names()).toEqual(["busy", "y1"]);
  });

  it("keeps at most 8 boundary reads waiting per placement, dropping the oldest", async () => {
    const h = harness();
    h.s.workspaceBusy(true);
    // The boundary moves on while a workspace search holds the host.
    for (let i = 1; i <= 10; i++) h.submit("A", boundary(`b${i}`), `b${i}`);
    h.submit("A", normal, "n");
    await h.flush();
    expect(h.outcomes).toEqual(["b1:abort", "b2:abort"]);
    expect(h.s.waiting).toBe(9);
    h.s.workspaceBusy(false);
    for (let i = 0; i < 9; i++) await h.finish();
    // Only the newest boundaries run, then the normal read.
    expect(h.names()).toEqual([
      ...Array.from({ length: 8 }, (_, i) => `b${i + 3}`),
      "n",
    ]);
  });

  it("skips an entry before notBefore and wakes at it, letting others go first", async () => {
    const h = harness();
    // A waits for a commit: its retry may start at 10 s only.
    h.submit("A", boundary("x"), "a-retry", 10_000);
    h.submit("B", normal, "b1");
    expect(h.names()).toEqual(["b1"]);
    await h.finish();
    expect(h.names()).toEqual(["b1"]);
    h.submit("B", normal, "b2");
    expect(h.names()).toEqual(["b1", "b2"]);
    await h.finish();
    await h.advance(9_999);
    expect(h.names()).toEqual(["b1", "b2"]);
    await h.advance(1);
    expect(h.names()).toEqual(["b1", "b2", "a-retry"]);
  });

  it("starts nothing while a workspace search waits, then resumes", async () => {
    const h = harness();
    h.submit("A", normal, "a1");
    h.s.workspaceBusy(true);
    h.submit("B", normal, "b1");
    await h.finish();
    // a1 ran to the end; b1 waits for the workspace.
    expect(h.names()).toEqual(["a1"]);
    expect(h.s.inFlight).toBe(0);
    h.s.workspaceBusy(false);
    expect(h.names()).toEqual(["a1", "b1"]);
  });

  it("keeps the slot for a cancelled query until it settles and drops its late result", async () => {
    const h = harness();
    h.submit("A", boundary("x"), "a2");
    h.submit("A", normal, "a1");
    h.submit("B", normal, "b1");
    expect(h.names()).toEqual(["a2"]);
    h.s.cancel("A");
    await h.flush();
    expect(h.started[0].signal.aborted).toBe(true);
    expect(h.outcomes.sort()).toEqual(["a1:abort", "a2:abort"]);
    // The host has not answered: B must not start yet.
    expect(h.s.inFlight).toBe(1);
    expect(h.names()).toEqual(["a2"]);
    h.started[0].resolve("late");
    await h.flush();
    expect(h.outcomes).toEqual(["a1:abort", "a2:abort"]);
    expect(h.names()).toEqual(["a2", "b1"]);
  });

  it("passes failures through without retrying", async () => {
    const h = harness();
    h.submit("A", normal, "a1");
    h.started[0].reject(new Error("timeout"));
    await h.flush();
    expect(h.outcomes).toEqual(["a1:error"]);
    expect(h.s.inFlight).toBe(0);
    expect(h.names()).toEqual(["a1"]);
  });

  it("rejects everything on dispose", async () => {
    const h = harness();
    h.submit("A", normal, "a1");
    h.submit("B", normal, "b1");
    h.s.dispose();
    await h.flush();
    expect(h.outcomes.sort()).toEqual(["a1:abort", "b1:abort"]);
    await expect(
      h.s.submit("C", normal, async () => "x"),
    ).rejects.toMatchObject({ name: "AbortError" });
  });
});

describe("caller signals", () => {
  /** A signal that counts its abort listeners. */
  function countingSignal() {
    const controller = new AbortController();
    const signal = controller.signal;
    let listeners = 0;
    const add = signal.addEventListener.bind(signal);
    const remove = signal.removeEventListener.bind(signal);
    signal.addEventListener = ((...args: Parameters<typeof add>) => {
      listeners++;
      add(...args);
    }) as typeof signal.addEventListener;
    signal.removeEventListener = ((...args: Parameters<typeof remove>) => {
      listeners--;
      remove(...args);
    }) as typeof signal.removeEventListener;
    return { controller, signal, listeners: () => listeners };
  }

  it("detaches from a reused signal on every way an entry retires", async () => {
    const s = new LiveQueryScheduler();
    const c = countingSignal();
    const swallow = (p: Promise<unknown>) => p.catch(() => {});
    // Finished.
    for (let i = 0; i < 5; i++)
      await s.submit("A", normal, async () => i, { signal: c.signal });
    expect(c.listeners()).toBe(0);
    // Replaced while waiting, cancelled, and disposed.
    let release!: () => void;
    const busy = s.submit(
      "B",
      normal,
      () => new Promise<void>((r) => (release = r)),
      { signal: c.signal },
    );
    swallow(s.submit("A", normal, async () => 1, { signal: c.signal }));
    swallow(s.submit("A", normal, async () => 2, { signal: c.signal }));
    swallow(s.submit("C", boundary("x"), async () => 3, { signal: c.signal }));
    expect(c.listeners()).toBe(3);
    s.cancel("C");
    expect(c.listeners()).toBe(2);
    s.dispose();
    await swallow(busy);
    expect(c.listeners()).toBe(0);
    release();
  });

  it("withdraws a waiting entry when its signal aborts", async () => {
    const s = new LiveQueryScheduler();
    let release!: () => void;
    void s.submit("B", normal, () => new Promise<void>((r) => (release = r)));
    const c = countingSignal();
    const a = s.submit("A", normal, async () => "a", { signal: c.signal });
    expect(s.waiting).toBe(1);
    c.controller.abort();
    await expect(a).rejects.toMatchObject({ name: "AbortError" });
    expect(s.waiting).toBe(0);
    release();
  });
});

describe("refetch limiter", () => {
  it("allows one per 10 s and six per minute, kept across re-registration", () => {
    const l = new RefetchLimiter();
    expect(l.nextAt("k", 0)).toBe(0);
    l.record("k", 0);
    expect(l.nextAt("k", 1000)).toBe(10_000);
    for (const t of [10_000, 20_000, 30_000, 40_000, 50_000]) {
      expect(l.nextAt("k", t)).toBe(t);
      l.record("k", t);
    }
    // Six in the last minute: the seventh waits for the first to age out.
    expect(l.nextAt("k", 55_000)).toBe(60_000);
    expect(l.nextAt("other", 55_000)).toBe(55_000);
  });
});
