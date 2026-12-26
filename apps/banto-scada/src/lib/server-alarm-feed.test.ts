import { describe, expect, it, vi } from "vitest";
import { AlarmMirror } from "./alarm-mirror";
import { alarmConditionView, conditionDisplay } from "./alarm-view";
import { alarmListCurrent } from "./alarm-list";
import type { AlarmFeed } from "./project-file-service";
import {
  changeOf,
  chooseAlarmFeed,
  conditionStateOf,
  eventReadOf,
  followAlarmSource,
  serverAlarmFeed,
  serverHistoryQuery,
  snapshotOf,
  type AlarmSourceName,
  type ServerAlarmSnapshot,
  type ServerMirrorCondition,
} from "./server-alarm-feed";

const PROJECT = "project-a";

function condition(
  id: string,
  display: string,
  extra: Partial<ServerMirrorCondition> = {},
): ServerMirrorCondition {
  return {
    id,
    display,
    active: display.startsWith("active"),
    acked: display !== "active_unacked" && display !== "returned_unacked",
    occurrence: "o1",
    recurrence: 0,
    delay: null,
    unavailable: null,
    order_key: { generation: 1, seq: 3 },
    occurred_at_ms: 1_000,
    name: `名前 ${id}`,
    message: `文 ${id}`,
    severity: "high",
    ackMode: "manual",
    ...extra,
  };
}

function raw(
  conditions: ServerMirrorCondition[],
  over: Partial<ServerAlarmSnapshot> = {},
): ServerAlarmSnapshot {
  return {
    source: "alarmServer",
    status: {
      instanceId: "i",
      mirrorGeneration: 1,
      connectionId: "c",
      state: "live",
      hasMirror: true,
      current: true,
      lastReceivedMs: 1,
      reason: null,
      alarmSource: "alarmServer",
    },
    connected: true,
    current: true,
    awaiting: null,
    error: null,
    mirror: {
      session: { id: "server", generation: 1 },
      seq: 0,
      hubId: "hub",
      engine: { state: "running" },
      applied: {
        project_id: PROJECT,
        revision: 4,
        hash: "h",
        applied_at_ms: 5,
        alarms: conditions.length,
      },
      conditions,
    },
    buzzer: "quiet",
    buzzerSound: { kind: "default", fallback: null },
    ...over,
  };
}

describe("conditionStateOf", () => {
  it.each([
    ["normal", "normal"],
    ["pending", "pending"],
    ["active_unacked", "activeUnacked"],
    ["active_acked", "activeAcked"],
    ["returned_unacked", "returnedUnacked"],
  ])("maps display %s to the same conditionDisplay", (display, expected) => {
    expect(conditionDisplay(conditionStateOf(condition("a", display)))).toBe(
      expected,
    );
  });

  it("keeps the occurrence and the order and names the reason as today", () => {
    const state = conditionStateOf(
      condition("a", "active_acked", {
        recurrence: 2,
        unavailable: "initial_value",
        delay: "off_delay",
      }),
    );
    expect(state).toMatchObject({
      occurrence: "o1",
      recurrence: 2,
      unavailable: "initialValue",
      orderKey: { generation: 1, seq: 3 },
      occurredAtMs: 1_000,
      timer: { kind: "offDelay" },
    });
  });
});

describe("snapshotOf", () => {
  it("種別・区分と ACK の要否を通し、対応版でなくなれば一覧で知らせる", () => {
    const labelled = raw([
      condition("a", "active_acked", {
        ackMode: "none",
        labels: { class: "process" },
      }),
      condition("b", "active_acked", { labels: null }),
      condition("c", "active_acked"),
    ]);
    const old = snapshotOf(labelled);
    expect(old.engine?.conditions.a).toMatchObject({
      ackMode: "none",
      labels: { class: "process" },
    });
    expect(old.engine?.conditions.b.labels).toBeNull();
    expect(old.engine?.conditions.c).not.toHaveProperty("labels");

    const notices = (value: ServerAlarmSnapshot) =>
      alarmListCurrent(snapshotOf(value), {
        feed: true,
        projectId: PROJECT,
        projectRevision: 4,
      }).notices;
    const told = [
      "この警報サーバーの版は種別と区分に対応していません。警報サーバーを更新してください。",
    ];
    expect(notices(labelled)).toEqual(told);
    const placed = {
      ...labelled,
      mirror: { ...labelled.mirror!, history: { id: "h", seq: 1 } },
    };
    expect(notices(placed)).toEqual([]);
    // 切断中と、種別の無い適用では言わない。ブラウザの運転端末は接続の id を持たない。
    expect(notices({ ...labelled, connected: false })).toEqual([]);
    expect(
      notices(raw([condition("a", "active_acked", { labels: {} })])),
    ).toEqual([]);
    expect(
      notices({
        ...labelled,
        status: { ...labelled.status!, connectionId: null },
      }),
    ).toEqual([]);
  });

  it("feeds the badges, the list and the display texts by the condition id", () => {
    const snapshot = snapshotOf(
      raw([
        condition("a1", "active_unacked"),
        condition("a2", "normal", { unavailable: "stale" }),
      ]),
    );
    expect(snapshot.status).toBe("running");
    expect(snapshot.server?.hubId).toBe("hub");
    expect(snapshot.monitored).toEqual({ projectId: PROJECT });
    expect(snapshot.applied?.displays.a1).toEqual({
      name: "名前 a1",
      message: "文 a1",
      severity: "high",
      limitLabel: null,
    });
    expect(alarmConditionView(snapshot, PROJECT, "a1")).toMatchObject({
      state: "activeUnacked",
      severity: "high",
    });
    expect(alarmConditionView(snapshot, PROJECT, "a2").state).toBe(
      "unavailable",
    );
    const list = alarmListCurrent(snapshot, {
      feed: true,
      readError: null,
      projectId: PROJECT,
      projectRevision: 4,
    });
    expect(list.rows.map((row) => [row.conditionId, row.name])).toEqual([
      ["a1", "名前 a1"],
      ["a2", "名前 a2"],
    ]);
    expect(list.rows[1].unavailableText).toBe("更新停止");
  });

  it("allows ACK only on a current mirror, independently of PLC quality", () => {
    const live = raw([
      condition("a1", "active_unacked", { unavailable: "bad" }),
    ]);
    const canAck = (value: ServerAlarmSnapshot) =>
      alarmListCurrent(snapshotOf(value), {
        feed: true,
        readError: null,
        projectId: PROJECT,
        projectRevision: 4,
      }).canAck;
    expect(canAck(live)).toBe(true);
    expect(canAck({ ...live, connected: false })).toBe(false);
    expect(canAck({ ...live, current: false })).toBe(false);
    expect(canAck({ ...live, status: null })).toBe(false);
    expect(
      canAck({ ...live, status: { ...live.status!, current: false } }),
    ).toBe(false);
    expect(
      canAck({ ...live, status: { ...live.status!, connectionId: null } }),
    ).toBe(false);
  });

  it("shows a kept mirror that is not current as not monitored", () => {
    const kept = raw([condition("a1", "active_unacked")]);
    const stale = snapshotOf({
      ...kept,
      status: { ...kept.status!, state: "disconnected", current: false },
    });
    expect(stale.engine?.unavailable).toBe("server.disconnected");
    expect(alarmConditionView(stale, PROJECT, "a1").reason).toBe(
      "engineUnavailable",
    );
    expect(snapshotOf({ ...kept, connected: false }).engine?.unavailable).toBe(
      "terminal.serverUnreachable",
    );
  });

  it("keeps the old rows but not monitored until the new subscription's snapshot", () => {
    const kept = raw([condition("a1", "active_unacked")]);
    for (const awaiting of ["reconnecting", "resyncing"] as const) {
      const waiting = snapshotOf({ ...kept, current: false, awaiting });
      expect(waiting.engine?.unavailable).toBe(`terminal.${awaiting}`);
      expect(Object.keys(waiting.engine?.conditions ?? {})).toEqual(["a1"]);
      expect(alarmConditionView(waiting, PROJECT, "a1").reason).toBe(
        "engineUnavailable",
      );
    }
    // The stream is open and the server is live, yet not current.
    expect(
      snapshotOf({ ...kept, current: false, awaiting: null }).engine
        ?.unavailable,
    ).toBe("terminal.resyncing");
    // The first connection has no old mirror: only "not yet".
    const first = snapshotOf(
      raw([], { mirror: null, current: false, awaiting: "connecting" }),
    );
    expect(first.engine).toBeNull();
    expect(first.status).toBe("terminal.connecting");
  });

  it("has no Engine without a mirror and names why", () => {
    expect(snapshotOf(raw([], { mirror: null })).engine).toBeNull();
    expect(
      snapshotOf(
        raw([], {
          mirror: null,
          status: { ...raw([]).status!, state: "not_configured" },
        }),
      ).status,
    ).toBe("server.notConfigured");
    expect(snapshotOf(raw([], { mirror: null, connected: false })).status).toBe(
      "terminal.serverUnreachable",
    );
  });

  it("maps the engine's own state", () => {
    const base = raw([]);
    const notApplied = snapshotOf({
      ...base,
      mirror: { ...base.mirror!, engine: { state: "not_applied" } },
    });
    expect(notApplied.status).toBe("notApplied");
    expect(notApplied.engine).not.toBeNull();
    const lost = snapshotOf({
      ...base,
      mirror: {
        ...base.mirror!,
        engine: { state: "unavailable", reason: "receive_lost" },
      },
    });
    expect(lost.engine?.unavailable).toBe("engine.receiveLost");
  });
});

describe("changeOf", () => {
  it("applies through AlarmMirror and marks changedWhileUnavailable from events", () => {
    const mirror = new AlarmMirror();
    mirror.acceptSnapshot(snapshotOf(raw([condition("a1", "normal")])));
    const decision = mirror.acceptChange(
      changeOf({
        session: { id: "server", generation: 1 },
        seq: 1,
        conditions: { a1: condition("a1", "active_unacked"), a0: null },
        engine: { state: "running" },
        events: [
          {
            seq: 9,
            event_id: "e",
            wall_time_ms: 1,
            kind: "occurred",
            alarm_id: "a1",
            detail: { changedWhileUnavailable: true },
          },
        ],
      }),
    );
    expect(decision).toBe("applied");
    const a1 = mirror.current!.engine!.conditions.a1;
    expect(conditionDisplay(a1)).toBe("activeUnacked");
    expect(a1.changedWhileUnavailable).toBe(true);
    expect(mirror.current!.engine!.conditions.a0).toBeUndefined();
  });

  it("asks for the snapshot again when the definitions changed", () => {
    const mirror = new AlarmMirror();
    mirror.acceptSnapshot(snapshotOf(raw([])));
    const change = changeOf({
      session: { id: "server", generation: 1 },
      seq: 1,
      conditions: {},
      engine: { state: "running" },
      events: [],
      applied: {
        project_id: PROJECT,
        revision: 5,
        hash: "h2",
        applied_at_ms: 6,
        alarms: 0,
      },
    });
    expect(mirror.acceptChange(change)).toBe("refresh");
  });
});

describe("history", () => {
  const query = {
    beforeSeq: 30,
    fromMs: 1,
    toMs: 2,
    kind: "occurred",
    limit: 50,
  };

  it("maps the window's query to the server's", () => {
    expect(serverHistoryQuery(query, PROJECT)).toEqual({
      before: 30,
      from: 1,
      to: 2,
      kind: "occurred",
      limit: 50,
    });
    expect(
      serverHistoryQuery(
        { beforeSeq: null, fromMs: null, toMs: null, kind: null, limit: 10 },
        PROJECT,
      ),
    ).toEqual({ limit: 10 });
  });

  it("adds the applied project when filtering by an alarm id", () => {
    expect(
      serverHistoryQuery({ ...query, alarm: "a1" }, PROJECT),
    ).toMatchObject({ alarm: "a1", project: PROJECT });
    expect(
      serverHistoryQuery({ ...query, alarm: "a1" }, null),
    ).not.toHaveProperty("project");
  });

  it("keeps a new kind as it is", () => {
    const read = eventReadOf({
      seq: 4,
      event_id: "e",
      wall_time_ms: 77,
      kind: "engineUnavailableStarted",
      alarm_id: null,
      actor: "op",
      detail: { reason: "disconnected" },
    });
    expect(read).toEqual({
      seq: 4,
      sessionId: "",
      event: {
        atMs: 77,
        conditionId: null,
        kind: "engineUnavailableStarted",
        detail: { reason: "disconnected", user: "op" },
      },
      display: null,
      projectId: null,
    });
  });

  it("sends the applied project of the last snapshot with an alarm id", async () => {
    const invoke = vi.fn(async (command: string) =>
      command === "server_alarm_snapshot"
        ? raw([])
        : { connectionId: "c", historyId: "h", events: [], nextBefore: null },
    );
    const feed = serverAlarmFeed(invoke, vi.fn());
    await feed.snapshot();
    await feed.history!({ ...query, beforeSeq: null, alarm: "a1" });
    expect(invoke).toHaveBeenLastCalledWith("server_alarm_history", {
      query: expect.objectContaining({ alarm: "a1", project: PROJECT }),
    });
  });

  it("continues only the history the reader has, whatever others read", async () => {
    let historyId = "h1";
    const invoke = vi.fn(async (_: string, _args?: unknown) => ({
      connectionId: "c",
      historyId,
      events: [
        {
          seq: 30,
          event_id: "e",
          wall_time_ms: 77,
          kind: "occurred",
          alarm_id: "a1",
          actor: null,
          detail: {},
        },
      ],
      nextBefore: null,
    }));
    const feed = serverAlarmFeed(invoke as any, vi.fn());
    const first = { ...query, beforeSeq: null };
    const [read] = await feed.history!(first);
    expect(read.historyId).toBe("c/h1");
    const more = { ...query, historyId: read.historyId };
    await expect(feed.history!(more)).resolves.toHaveLength(1);
    expect(invoke.mock.lastCall![1]).not.toHaveProperty("query.historyId");
    historyId = "h2";
    // 画面の部品が、窓の続きより先に新しい履歴の先頭を読む。
    const [other] = await feed.history!(first);
    await expect(feed.history!(more)).rejects.toMatchObject({
      code: "alarm_history_changed",
    });
    await expect(
      feed.history!({ ...query, historyId: other.historyId }),
    ).resolves.toHaveLength(1);
    await expect(feed.history!(query)).rejects.toMatchObject({
      code: "alarm_history_changed",
    });
  });
});

describe("the feed choice", () => {
  const provisional = { name: "provisional" } as unknown as AlarmFeed;
  const server = { name: "server" } as unknown as AlarmFeed;

  it("takes the server's mirror only under alarmServer", () => {
    expect(chooseAlarmFeed("alarmServer", provisional, server)).toBe(server);
    expect(chooseAlarmFeed("provisional", provisional, server)).toBe(
      provisional,
    );
    expect(chooseAlarmFeed(null, provisional, server)).toBe(provisional);
    expect(chooseAlarmFeed("alarmServer", provisional, undefined)).toBe(
      provisional,
    );
  });

  it("offers the ACK with a login and keeps the sound settings of the host", () => {
    const settings = { testAlarmSound: vi.fn() } as unknown as AlarmFeed;
    const feed = serverAlarmFeed(vi.fn(), vi.fn(), settings);
    // P6b-3: the ACK goes with the alarm server login (alarm-server-session.ts).
    expect(feed.ack).toBeTypeOf("function");
    expect(feed.alarmSession).toBeDefined();
    expect(feed.testAlarmSound).toBe(settings.testAlarmSound);
  });

  it("follows the source and stops following", async () => {
    let push: ((source: AlarmSourceName) => void) | undefined;
    const off = vi.fn();
    const seen: (AlarmSourceName | null)[] = [];
    const stop = followAlarmSource(
      {
        current: async () => "provisional",
        subscribe: async (change) => {
          push = change;
          return off;
        },
      },
      (source) => seen.push(source),
    );
    await vi.waitFor(() => expect(seen).toEqual(["provisional"]));
    push!("alarmServer");
    expect(seen).toEqual(["provisional", "alarmServer"]);
    stop();
    expect(off).toHaveBeenCalled();
    push!("provisional");
    expect(seen).toHaveLength(2);
  });
});

describe("the applied translations (#607)", () => {
  it("come beside the originals, stay through a change and are gone with the next read", () => {
    const texts = { a: { en: { name: "Furnace" } } };
    const mirror = new AlarmMirror();
    const conditions = [condition("a", "active_unacked", { name: "炉" })];
    mirror.acceptSnapshot(snapshotOf(raw(conditions, { texts })));
    expect(mirror.current?.applied?.texts).toEqual(texts);
    expect(mirror.current?.applied?.displays.a.name).toBe("炉");

    mirror.acceptChange(
      changeOf({
        session: { id: "server", generation: 1 },
        seq: 1,
        conditions: { a: condition("a", "active_acked", { name: "炉" }) },
        engine: { state: "running" },
        events: [],
      }),
    );
    expect(mirror.current?.applied?.texts).toEqual(texts);

    const later = raw(conditions, { texts: null });
    expect(snapshotOf(later).applied).not.toHaveProperty("texts");
    expect(snapshotOf(raw(conditions)).applied).not.toHaveProperty("texts");
  });
});
