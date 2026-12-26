import { describe, expect, it } from "vitest";
import source from "../../../../crates/scada-server/src/http/browser/operator.rs?raw";
import {
  ALARM_ENGINE_UNAVAILABLE_LABELS,
  ALARM_STATUS_LABELS,
  ALARM_UNAVAILABLE_LABELS,
} from "./alarm-banner";
import { END_REASON_TEXT } from "./alarm-list";
import { ALARM_ROW_KINDS } from "./alarm-tables";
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

  const query = {
    beforeSeq: null,
    fromMs: null,
    toMs: null,
    kind: null,
    limit: 100,
  };
  const page = (connectionId: string) => ({
    connectionId,
    historyId: "h1",
    nextBefore: null,
    events: [{ seq: 9, event_id: "e", wall_time_ms: 5, kind: "occurred" }],
  });

  it("takes only rows of the connection the screen shows", async () => {
    const asked: string[] = [];
    let answer = (): Promise<unknown> => Promise.resolve(page("c2"));
    const { options, receive } = createBrowserAlarmHistory((connection) => {
      asked.push(connection);
      return answer();
    }, "p");
    const read = () => options.feed()!.history!(query);
    await expect(read()).rejects.toThrow("alarm_connection_changed");
    expect(asked).toEqual([]);

    // The server already reads the next alarm server.
    receive(display(1));
    await expect(read()).rejects.toThrow("alarm_connection_changed");

    // The answer comes after the screen went on to the next one.
    let settle = (_: unknown) => {};
    answer = () => new Promise((resolve) => (settle = resolve));
    const late = read();
    receive(display(1, { connectionId: "c2" }));
    settle(page("c1"));
    await expect(late).rejects.toThrow("alarm_connection_changed");

    answer = () => Promise.resolve(page("c2"));
    expect(await read()).toMatchObject([{ historyId: "c2/h1" }]);
    expect(asked).toEqual(["c1", "c1", "c2"]);
  });

  it("asks for the classes of the table only", async () => {
    const asked: unknown[] = [];
    const { options, receive } = createBrowserAlarmHistory((_, conditions) => {
      asked.push(conditions);
      return Promise.resolve(page("c1"));
    }, "p");
    receive(display(1));
    const read = options.feed()!.history!;
    await read(query);
    await read({
      ...query,
      kind: "occurred",
      labels: { class: ["major"] },
      labelMissing: ["class"],
    });
    expect(asked).toEqual([
      {},
      { labels: { class: ["major"] }, missing: ["class"] },
    ]);
  });

  it("splits by the same kinds of event as the server", () => {
    const list = /ALARM_ROW_KINDS: &\[&str\] = &\[([^\]]*)\]/.exec(source)![1];
    expect([...list.matchAll(/"(\w+)"/g)].map(([, kind]) => kind)).toEqual(
      ALARM_ROW_KINDS,
    );
  });

  it("lets the server pass every reason the table has a text for", () => {
    const list = /REASON_CODES: &\[&str\] = &\[([^\]]*)\]/.exec(source)![1];
    const codes = [...list.matchAll(/"(\w+)"/g)].map(([, code]) => code);
    expect(codes.sort()).toEqual(
      [
        END_REASON_TEXT,
        ALARM_UNAVAILABLE_LABELS,
        ALARM_ENGINE_UNAVAILABLE_LABELS,
        ALARM_STATUS_LABELS,
      ]
        .flatMap(Object.keys)
        .sort(),
    );
  });

  it("names the connection and the history of the rows", async () => {
    const { options, receive } = createBrowserAlarmHistory(
      async () => ({
        connectionId: "c1",
        historyId: "h1",
        nextBefore: null,
        events: [{ seq: 9, event_id: "e", wall_time_ms: 5, kind: "occurred" }],
      }),
      "p",
    );
    receive(display(1));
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
