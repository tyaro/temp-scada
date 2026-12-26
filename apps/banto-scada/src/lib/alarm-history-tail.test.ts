import { describe, expect, it } from "vitest";
import {
  ALARM_HISTORY_TAIL_KEPT,
  eventsAfter,
  followsHistory,
  matchesHistory,
  tailOfChange,
  tailOfSnapshot,
} from "./alarm-list/alarm-history-tail";
import { withOlder } from "./alarm-list/alarm-history-window.svelte";
import type { AlarmHistoryRead } from "./alarm-list/alarm-history-source.svelte";
import type { AlarmChange, AlarmSnapshot } from "./alarm-mirror";
import type { AlarmEventRead } from "./project-file-service";

// 仕様: docs/design/runtime/alarm-labels.md §6.3
const event = (seq: number, kind = "occurred", atMs = seq): AlarmEventRead => ({
  seq,
  sessionId: "",
  event: { atMs, conditionId: "a", kind, detail: {} },
  display: null,
});
const snapshot = (
  history: { id: string; seq: number } | undefined,
  generation = 1,
) =>
  ({
    engine: { session: { id: "server", generation }, seq: 0 },
    server: { current: true, history },
  }) as unknown as AlarmSnapshot;
const change = (seqs: number[], generation = 1) =>
  ({
    session: { id: "server", generation },
    seq: 1,
    conditions: {},
    engineUnavailable: null,
    events: seqs.map((seq) => event(seq)),
  }) as AlarmChange;
const at40 = () => tailOfSnapshot(null, snapshot({ id: "c/h", seq: 40 }))!;
const seqs = (events: readonly AlarmEventRead[] | null) =>
  events?.map((e) => e.seq) ?? null;

describe("the events delivered after the snapshot", () => {
  it("continue from its place in the history, with the history's id", () => {
    const tail = tailOfChange(
      tailOfChange(at40(), change([41, 42])),
      change([]),
    )!;
    expect(seqs(eventsAfter(tail, 40))).toEqual([41, 42]);
    expect(seqs(eventsAfter(tail, 41))).toEqual([42]);
    expect(seqs(eventsAfter(tail, 42))).toEqual([]);
    expect(tail.events[0].historyId).toBe("c/h");
  });

  it("are not kept without a place (an older server or alarm server)", () => {
    expect(tailOfSnapshot(at40(), snapshot(undefined))).toBeNull();
    expect(tailOfChange(null, change([41]))).toBeNull();
  });

  it("are counted once when the snapshot already included them", () => {
    // 写しの応答が、その change の知らせより先に届いた。間は履歴の口で埋める。
    const ahead = tailOfSnapshot(at40(), snapshot({ id: "c/h", seq: 42 }))!;
    const tail = tailOfChange(ahead, change([41, 42, 43]))!;
    expect(eventsAfter(tail, 40)).toBeNull();
    expect(seqs(eventsAfter(tail, 42))).toEqual([43]);
  });

  it("are kept when an older snapshot of the same mirror arrives late", () => {
    const tail = tailOfChange(at40(), change([41]))!;
    expect(tailOfSnapshot(tail, snapshot({ id: "c/h", seq: 40 }))).toBe(tail);
  });

  it("go on over a reconnection that missed nothing, and not over one that did", () => {
    const tail = tailOfChange(at40(), change([41]));
    const same = tailOfSnapshot(tail, snapshot({ id: "c/h", seq: 41 }, 2))!;
    expect(seqs(eventsAfter(same, 40))).toEqual([41]);
    expect(seqs(eventsAfter(tailOfChange(same, change([42], 2))!, 41))).toEqual(
      [42],
    );
    const missed = tailOfSnapshot(tail, snapshot({ id: "c/h", seq: 45 }, 2))!;
    expect(eventsAfter(missed, 41)).toBeNull();
    expect(eventsAfter(missed, 45)).toEqual([]);
  });

  it("of another generation or another history are never joined", () => {
    const tail = at40();
    expect(tailOfChange(tail, change([41], 2))).toBe(tail);
    const other = tailOfSnapshot(tail, snapshot({ id: "c/new", seq: 3 }, 2))!;
    expect([other.id, other.seq, other.events]).toEqual(["c/new", 3, []]);
  });

  it("start again after a hole", () => {
    const tail = tailOfChange(at40(), change([41, 44, 45]))!;
    expect(eventsAfter(tail, 40)).toBeNull();
    expect(seqs(eventsAfter(tail, 43))).toEqual([44, 45]);
  });

  it("are kept up to a limit, and an older place is told apart", () => {
    const many = Array.from(
      { length: ALARM_HISTORY_TAIL_KEPT + 5 },
      (_, i) => 41 + i,
    );
    const tail = tailOfChange(at40(), change(many))!;
    expect(tail.events).toHaveLength(ALARM_HISTORY_TAIL_KEPT);
    expect(eventsAfter(tail, 44)).toBeNull();
    expect(eventsAfter(tail, 45)).toHaveLength(ALARM_HISTORY_TAIL_KEPT);
  });
});

describe("which delivered events a query shows", () => {
  const all = { fromMs: null, toMs: null, kind: null };
  it("follows the rules of the history query", () => {
    expect(matchesHistory(event(1), all)).toBe(true);
    expect(matchesHistory(event(1), { ...all, kind: "occurred" })).toBe(true);
    expect(matchesHistory(event(1), { ...all, kind: "acked" })).toBe(false);
    expect(matchesHistory(event(1, "occurred", 9), { ...all, fromMs: 9 })).toBe(
      true,
    );
    expect(matchesHistory(event(1, "occurred", 8), { ...all, fromMs: 9 })).toBe(
      false,
    );
  });
  it("never adds to a query with an end", () => {
    expect(followsHistory({ ...all, toMs: 100 })).toBe(false);
    expect(matchesHistory(event(1), { ...all, toMs: 100 })).toBe(false);
  });
});

it("rows held while reading below get the older rows, not the newer ones", () => {
  const rows = [5, 4, 3, 2, 1].map(
    (seq) => ({ read: event(seq) }) as AlarmHistoryRead,
  );
  const held = rows.slice(1, 3);
  expect(withOlder(held, rows).map((r) => r.read.seq)).toEqual([4, 3, 2, 1]);
  const full = rows.slice(1);
  expect(withOlder(full, rows)).toBe(full);
});
