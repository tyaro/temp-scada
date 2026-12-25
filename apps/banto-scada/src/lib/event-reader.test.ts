import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  createEventReader,
  EventReadTimeout,
  newEvents,
  type EventReaderState,
} from "./event-reader";

// 履歴の行の読み直し。仕様: docs/design/graphics/event-list-part.md の「更新」
beforeEach(() => void vi.useFakeTimers({ now: 1_000_000 }));
afterEach(() => void vi.useRealTimers());

function setup(hides?: (error: unknown) => boolean) {
  const calls: {
    resolve: (rows: number[]) => void;
    reject: (error: unknown) => void;
  }[] = [];
  let state: EventReaderState<readonly number[]> | null = null;
  const reader = createEventReader<readonly number[]>({
    read: () =>
      new Promise((resolve, reject) => calls.push({ resolve, reject })),
    onchange: (next) => (state = next),
    hides,
  });
  const flush = () => vi.advanceTimersByTimeAsync(0);
  return {
    reader,
    calls,
    state: () => state!,
    async answer(rows: number[], index = calls.length - 1) {
      calls[index].resolve(rows);
      await flush();
    },
    async refuse(error: unknown, index = calls.length - 1) {
      calls[index].reject(error);
      await flush();
    },
    pass: (ms: number) => vi.advanceTimersByTimeAsync(ms),
  };
}

describe("rereading the newest events", () => {
  it("reads at once, then at most every five seconds however often it is told", async () => {
    const t = setup();
    expect(t.calls).toHaveLength(1);
    await t.answer([1]);
    for (let n = 0; n < 20; n += 1) t.reader.signal();
    await t.pass(4_999);
    expect(t.calls).toHaveLength(1);
    await t.pass(1);
    expect(t.calls).toHaveLength(2);
    await t.answer([2, 1]);
    expect(t.state()).toMatchObject({ rows: [2, 1], error: null });
  });

  it("reads once more for an event that came while reading", async () => {
    const t = setup();
    await t.pass(8_000);
    t.reader.signal();
    await t.answer([1]);
    await t.pass(0);
    expect(t.calls).toHaveLength(2);
    // 2 回目を待つ間の知らせも落とさない。
    t.reader.signal();
    await t.answer([2, 1]);
    await t.pass(5_000);
    expect(t.calls).toHaveLength(3);
  });

  it("reads every thirty seconds without being told", async () => {
    const t = setup();
    await t.answer([1]);
    await t.pass(29_999);
    expect(t.calls).toHaveLength(1);
    await t.pass(1);
    expect(t.calls).toHaveLength(2);
  });

  it("keeps the rows and the last time when a read fails, and recovers", async () => {
    const t = setup();
    await t.answer([1]);
    const okAtMs = t.state().okAtMs;
    expect(okAtMs).toBe(1_000_000);
    await t.pass(30_000);
    await t.refuse("down");
    expect(t.state()).toEqual({
      rows: [1],
      okAtMs,
      error: "down",
      stale: true,
    });
    await t.pass(30_000);
    await t.answer([2, 1]);
    expect(t.state()).toMatchObject({
      rows: [2, 1],
      error: null,
      stale: false,
    });
  });

  it("gives up a read without an answer, goes on and ignores the late answer", async () => {
    const t = setup();
    await t.answer([1]);
    await t.pass(30_000);
    expect(t.calls).toHaveLength(2);
    await t.pass(29_999);
    expect(t.state().stale).toBe(false);
    await t.pass(1);
    // 最後に読めてから 60 秒。次の読み直しもすぐ始まる。
    await t.pass(1);
    expect(t.state()).toMatchObject({ rows: [1], stale: true });
    expect(t.state().error).toBeInstanceOf(EventReadTimeout);
    expect(t.calls).toHaveLength(3);
    await t.answer([9], 1);
    expect(t.state().rows).toEqual([1]);
    await t.answer([3, 1], 2);
    expect(t.state()).toMatchObject({ rows: [3, 1], stale: false });
  });

  it("says the rows are old as soon as a long sleep ends", async () => {
    const t = setup();
    await t.answer([1]);
    // 休止の間は timer も動かず、経過時間だけが進む。
    vi.spyOn(performance, "now").mockReturnValue(performance.now() + 600_000);
    t.reader.signal();
    await t.pass(0);
    expect(t.calls).toHaveLength(2);
    expect(t.state()).toMatchObject({ rows: [1], stale: true });
    vi.restoreAllMocks();
  });

  it("hides the rows when the permission is lost", async () => {
    const t = setup((error) => error === "forbidden");
    await t.answer([1]);
    await t.pass(30_000);
    await t.refuse("forbidden");
    expect(t.state()).toMatchObject({ rows: null, error: "forbidden" });
  });

  it("does nothing after it is disposed", async () => {
    const t = setup();
    await t.answer([1]);
    t.reader.signal();
    t.reader.dispose();
    t.reader.signal();
    await t.pass(120_000);
    expect(t.calls).toHaveLength(1);
    const late = setup();
    late.reader.dispose();
    await late.answer([1]);
    expect(late.state()).toBeNull();
  });

  it("takes a read that throws at once as a failure", async () => {
    const states: EventReaderState<readonly number[]>[] = [];
    const reader = createEventReader<readonly number[]>({
      read: () => {
        throw new Error("no host");
      },
      onchange: (next) => states.push(next),
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(states.at(-1)).toMatchObject({ rows: null, stale: true });
    reader.dispose();
  });
});

describe("the number of new events", () => {
  const rows = (from: number, to: number, key = "a", history = "h") =>
    Array.from({ length: from - to + 1 }, (_, index) => ({
      seq: from - index,
      atMs: (from - index) * 10,
      key,
      history,
    }));
  it.each([
    ["nothing new", rows(9, 1), rows(9, 1), { kind: "count", count: 0 }],
    ["three", rows(9, 1), rows(12, 3), { kind: "count", count: 3 }],
    ["into an empty list", [], rows(4, 1), { kind: "count", count: 4 }],
    [
      "a full page of them",
      rows(9, 1),
      rows(40, 31),
      { kind: "atLeast", count: 10 },
    ],
    [
      "a page into an empty list",
      [],
      rows(10, 1),
      { kind: "atLeast", count: 10 },
    ],
    [
      "a shorter, rebuilt history",
      rows(90, 81),
      rows(5, 1),
      { kind: "unknown" },
    ],
    [
      "a rebuilt history with the same numbers",
      rows(9, 1),
      rows(12, 3, "b"),
      { kind: "unknown" },
    ],
    [
      "another history with later numbers",
      rows(9, 1),
      rows(40, 31, "a", "i"),
      { kind: "unknown" },
    ],
    ["an emptied history", rows(9, 1), [], { kind: "unknown" }],
  ])("%s", (_, shown, latest, expected) => {
    expect(newEvents(shown, latest, 10)).toEqual(expected);
  });
});
