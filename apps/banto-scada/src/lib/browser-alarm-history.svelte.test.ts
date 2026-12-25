import { describe, expect, it } from "vitest";
import { createBrowserAlarmHistory } from "./browser-alarm-history.svelte";
import type { BrowserAlarmDisplay } from "./browser-alarms";

const display = (seq: number, patch: object = {}): BrowserAlarmDisplay => ({
  source: "alarmServer",
  connectionId: "c1",
  state: "live",
  lastReceivedMs: 1,
  provisionalGate: null,
  mirror: {
    session: { id: "s", generation: 1 },
    seq,
    hubId: "hub",
    engine: { state: "running" },
    applied: null,
    conditions: [],
  },
  ...patch,
});

describe("browser alarm history", () => {
  it("signals only when the delivered mirror moved, also when patched in place", () => {
    const { options, receive } = createBrowserAlarmHistory(
      async () => null,
      "p",
    );
    const { alarms } = options;
    expect(alarms.snapshotCurrent).toBe(false);
    const shown = display(1);
    receive(shown);
    receive(shown);
    expect(alarms.received).toBe(1);
    expect(alarms.synced).toBe(true);
    expect(alarms.snapshot?.server).toMatchObject({
      connectionId: "c1",
      current: true,
      hubId: "hub",
    });
    (shown.mirror as { seq: number }).seq = 2;
    receive(shown);
    expect(alarms.received).toBe(2);
    receive(display(2, { state: "stale" }));
    expect(alarms.synced).toBe(false);
    expect(alarms.snapshotCurrent).toBe(true);
    expect(alarms.received).toBe(3);
  });

  it("reads nothing while the alarm server is not the source", () => {
    const { options, receive } = createBrowserAlarmHistory(
      async () => null,
      "p",
    );
    receive(display(1));
    receive(display(1, { source: "provisional" }));
    expect(options.alarms.snapshotCurrent).toBe(false);
    receive(undefined);
    expect(options.alarms.snapshot).toBeNull();
  });

  it("names the connection and the history of the rows", async () => {
    const { options } = createBrowserAlarmHistory(
      async () => ({
        connectionId: "c1",
        historyId: "h1",
        nextBefore: null,
        events: [{ seq: 9, event_id: "e", wall_time_ms: 5, kind: "occurred" }],
      }),
      "p",
    );
    const rows = await options.feed()!.history!({
      beforeSeq: null,
      fromMs: null,
      toMs: null,
      kind: null,
      limit: 100,
    });
    expect(rows).toMatchObject([{ seq: 9, historyId: "c1/h1" }]);
  });
});
