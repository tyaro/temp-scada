import { describe, expect, it, vi } from "vitest";
import {
  alarmDefinitionsFingerprint,
  stopAlarmBuzzer,
} from "./alarm-list/silence";
import type { AlarmFeed } from "./project-file-service";
import type { Project } from "./project";
import type { AlarmConditionState, AlarmSnapshot } from "./alarm-mirror";
import {
  alarmAckRefusalText,
  alarmAckResultText,
  alarmAckTargets,
  alarmRowSelected,
  alarmBuzzerText,
  alarmHistoryQuery,
  alarmHistoryRow,
  alarmListCurrent,
  ALARM_HISTORY_PAGE,
} from "./alarm-list";

const context = { feed: true, projectId: "p", projectRevision: 3 };

function condition(
  overrides: Partial<AlarmConditionState> & { seq?: number } = {},
): AlarmConditionState {
  const { seq = 0, ...rest } = overrides;
  const base = {
    active: false,
    acked: true,
    unavailable: null,
    ...rest,
  };
  const live = base.active || !base.acked;
  return {
    occurrence: live ? `occ-${seq}` : null,
    recurrence: 0,
    timer: null,
    reportedUnavailable: base.unavailable,
    orderKey: live ? { generation: 1, seq } : null,
    occurredAtMs: live ? Date.UTC(2026, 10, 17, 0, 0, seq) : null,
    observation: null,
    ...base,
  } as AlarmConditionState;
}

function snapshot(
  conditions: Record<string, AlarmConditionState>,
  overrides: Partial<AlarmSnapshot> & { engineUnavailable?: string } = {},
): AlarmSnapshot {
  const { engineUnavailable = null, ...rest } = overrides;
  return {
    monitored: { projectId: "p" },
    applied: {
      projectId: "p",
      projectRevision: 3,
      appliedAtMs: 1,
      displays: {
        "t:hh": {
          name: "温度 HH",
          message: "異常高",
          severity: "high",
          limitLabel: "HH",
        },
        "t:h": {
          name: "温度 H",
          message: "高",
          severity: "medium",
          limitLabel: "H",
        },
        pump: {
          name: "ポンプ",
          message: "停止",
          severity: "low",
          limitLabel: null,
        },
      },
    },
    engine: {
      session: { id: "s", generation: 1 },
      seq: 1,
      unavailable: engineUnavailable,
      conditions,
    },
    status: "running",
    pendingConditionChanges: false,
    pendingDisplayChanges: false,
    pendingUnknown: false,
    historyWriteFailure: null,
    rereadFailure: null,
    ...rest,
  };
}

describe("alarmListCurrent", () => {
  it("lists non-Normal and unavailable conditions, unacked first, then severity and newest", () => {
    const view = alarmListCurrent(
      snapshot({
        "t:hh": condition({ active: true, acked: true, seq: 5 }),
        "t:h": condition({ active: false, acked: false, seq: 2 }),
        pump: condition({ active: true, acked: false, seq: 1 }),
        quiet: condition(),
        stale: condition({ unavailable: "stale" }),
      }),
      context,
    );
    expect(view.notices).toEqual([]);
    expect(view.engineRow).toBeNull();
    expect(view.canAck).toBe(true);
    expect(
      view.rows.map((row) => [row.conditionId, row.stateText, row.unacked]),
    ).toEqual([
      ["t:h", "復帰・未確認", true],
      ["pump", "未確認（発生中）", true],
      ["t:hh", "発生中", false],
      ["stale", "正常", false],
    ]);
    expect(view.rows[3]).toMatchObject({
      occurrence: null,
      unavailableText: "更新停止",
      severityText: "低",
    });
    expect(view.rows[0]).toMatchObject({
      name: "温度 H",
      limitLabel: "H",
      severityText: "中",
    });
  });

  it("orders by newest within the same severity", () => {
    const view = alarmListCurrent(
      snapshot({
        a: condition({ active: true, acked: false, seq: 1 }),
        b: condition({ active: true, acked: false, seq: 9 }),
      }),
      context,
    );
    expect(view.rows.map((row) => row.conditionId)).toEqual(["b", "a"]);
  });

  it("filters to unavailable conditions, keeping an active one with a reason", () => {
    const view = alarmListCurrent(
      snapshot({
        "t:hh": condition({ active: true, acked: false, unavailable: "bad" }),
        pump: condition({ active: true, acked: false }),
        stale: condition({ unavailable: "stale" }),
      }),
      context,
      "unavailable",
    );
    expect(view.rows.map((row) => row.conditionId)).toEqual(["t:hh", "stale"]);
    expect(view.rows[0].unavailableText).toBe("不良");
  });

  it("puts the Engine-level reason first and folds Normal unavailable conditions into it", () => {
    const view = alarmListCurrent(
      snapshot(
        {
          pump: condition({ active: true, acked: false }),
          stale: condition({ unavailable: "stale" }),
        },
        { engineUnavailable: "disconnected" },
      ),
      context,
    );
    expect(view.engineRow).toBe("監視できていません（未接続）");
    expect(view.rows.map((row) => row.conditionId)).toEqual(["pump"]);
  });

  it("explains a missing feed, a read error, no snapshot and a stopped Engine", () => {
    expect(
      alarmListCurrent(null, { ...context, feed: false }).notices[0],
    ).toMatch(/ブラウザ版/);
    expect(
      alarmListCurrent(null, { ...context, readError: "boom" }).notices,
    ).toEqual(["警報の状態を取得できません（boom）"]);
    expect(alarmListCurrent(null, context).notices).toEqual([
      "警報の状態を受け取っていません",
    ]);
    const stopped = alarmListCurrent(
      snapshot({}, { status: "noHub", engine: null }),
      context,
    );
    expect(stopped).toMatchObject({
      notices: ["警報の Engine が動いていません（Hub未設定）"],
      rows: [],
      canAck: false,
    });
  });

  it("refuses ACK while history cannot be written and shows revision and project differences", () => {
    const failing = alarmListCurrent(
      snapshot(
        {},
        { historyWriteFailure: { sinceWallMs: 1, unrecordedEvents: 4 } },
      ),
      { ...context, projectRevision: 4 },
    );
    expect(failing.canAck).toBe(false);
    expect(failing.notices).toEqual([
      expect.stringMatching(/^履歴に書けません（未記録 4 件）/),
      expect.stringMatching(
        /編集中の Project（revision 4）と適用中の定義（revision 3）が違います/,
      ),
    ]);
    expect(
      alarmListCurrent(snapshot({}), { ...context, projectId: "other" })
        .notices,
    ).toEqual([expect.stringMatching(/^別の Project を監視中です/)]);
  });
});

describe("alarmAckTargets", () => {
  const rows = alarmListCurrent(
    snapshot({
      "t:hh": condition({ active: true, acked: true, seq: 5 }),
      "t:h": condition({ active: false, acked: false, seq: 2 }),
      pump: condition({ active: true, acked: false, seq: 1, recurrence: 3 }),
      stale: condition({ unavailable: "stale" }),
    }),
    context,
  ).rows;

  it("sends only the unacked rounds the screen shows", () => {
    expect(alarmAckTargets(rows)).toEqual([
      { conditionId: "t:h", occurrence: "occ-2", recurrence: 0 },
      { conditionId: "pump", occurrence: "occ-1", recurrence: 3 },
    ]);
  });

  it("narrows to the selected rows, skipping acked and Normal ones", () => {
    const selection = new Map([
      ["pump", { occurrence: "occ-1", recurrence: 3 }],
      ["t:hh", { occurrence: "occ-5", recurrence: 0 }],
      ["stale", { occurrence: "occ-0", recurrence: 0 }],
    ]);
    expect(alarmAckTargets(rows, selection)).toEqual([
      { conditionId: "pump", occurrence: "occ-1", recurrence: 3 },
    ]);
  });

  it("drops a selection whose row moved to a new round", () => {
    // Selected at recurrence 2; the row now shows the reoccurrence 3.
    const reoccurred = new Map([
      ["pump", { occurrence: "occ-1", recurrence: 2 }],
    ]);
    expect(alarmAckTargets(rows, reoccurred)).toEqual([]);
    const pump = rows.find((row) => row.conditionId === "pump")!;
    expect(alarmRowSelected(pump, reoccurred)).toBe(false);
    const newOccurrence = new Map([
      ["pump", { occurrence: "occ-0", recurrence: 3 }],
    ]);
    expect(alarmAckTargets(rows, newOccurrence)).toEqual([]);
  });
});

describe("ACK texts", () => {
  it("names every result", () => {
    expect(
      [
        { kind: "accepted" },
        { kind: "otherOccurrence" },
        { kind: "alreadyAcked" },
        { kind: "notFound" },
        { kind: "historyUnavailable" },
        { kind: "engineStopped", reason: "stopped" },
        { kind: "failed", reason: "x" },
      ].map((result) =>
        alarmAckResultText(result as Parameters<typeof alarmAckResultText>[0]),
      ),
    ).toEqual([
      "受理",
      "別の回（最新の回を表示しています）",
      "確認済み",
      "無い（適用中の定義にありません）",
      "履歴に書けない",
      "Engine 停止中（停止）",
      "失敗（x）",
    ]);
  });

  it("explains a refused request", () => {
    expect(alarmAckRefusalText("forbidden")).toBe(
      "ACK は管理者または編集者が行えます。",
    );
    expect(alarmAckRefusalText("zzz")).toBe("ACK できませんでした（zzz）。");
  });
});

describe("history", () => {
  it("shows the judged limit, value and source timestamp", () => {
    const row = alarmHistoryRow({
      seq: 7,
      sessionId: "s",
      event: {
        atMs: new Date(2026, 10, 17, 9, 0, 5).getTime(),
        conditionId: "t:hh",
        kind: "occurred",
        detail: {
          occurrence: "o",
          recurrence: 0,
          sound: "continuous",
          judgement: {
            limit: 120,
            value: 125.5,
            sourceTimestampMs: new Date(2026, 10, 17, 9, 0, 4).getTime(),
          },
        },
      },
      display: {
        name: "温度 HH",
        message: "異常高",
        severity: "high",
        limitLabel: "HH",
      },
    });
    expect(row).toEqual({
      seq: 7,
      time: "11/17 09:00:05",
      kind: "occurred",
      kindText: "発生",
      name: "温度 HH",
      message: "異常高",
      limitLabel: "HH",
      limit: "120",
      value: "125.5",
      sourceTime: "11/17 09:00:04",
      note: "",
      noteParts: [],
      alarmId: "t:hh",
      otherProject: false,
    });
  });

  it("notes the user, reasons and unknown kinds", () => {
    const base = { seq: 1, sessionId: "s", display: null };
    expect(
      alarmHistoryRow({
        ...base,
        event: {
          atMs: 0,
          conditionId: "c",
          kind: "acked",
          detail: { user: "admin" },
        },
      }).note,
    ).toBe("確認者 admin");
    expect(
      alarmHistoryRow({
        ...base,
        event: {
          atMs: 0,
          conditionId: "c",
          kind: "ended",
          detail: { reason: "definitionDeleted", unacked: true },
        },
      }),
    ).toMatchObject({ name: "c", note: "定義の削除・未確認のまま" });
    expect(
      alarmHistoryRow({
        ...base,
        event: { atMs: 0, conditionId: null, kind: "mystery", detail: {} },
      }),
    ).toMatchObject({ kindText: "mystery", name: "" });
  });

  it("builds the query from local times, with a cursor", () => {
    expect(
      alarmHistoryQuery(
        { from: "2026-11-17T09:00", to: "", kind: "acked" },
        42,
      ),
    ).toEqual({
      query: {
        beforeSeq: 42,
        fromMs: new Date(2026, 10, 17, 9, 0).getTime(),
        toMs: null,
        kind: "acked",
        limit: ALARM_HISTORY_PAGE,
      },
    });
    expect(
      alarmHistoryQuery({
        from: "2026-11-17T10:00",
        to: "2026-11-17T09:00",
        kind: "",
      }),
    ).toEqual({ issue: "periodOrder" });
  });
});

describe("alarmBuzzerText", () => {
  const running = (buzzer?: AlarmSnapshot["buzzer"]) =>
    ({
      ...snapshot({}),
      buzzer,
    }) as AlarmSnapshot;
  it("reads the host's buzzer status", () => {
    expect(alarmBuzzerText(running("ringing"), true)).toBe(
      "ブザー: 鳴っています",
    );
    expect(alarmBuzzerText(running("silenced"), true)).toContain("停止中");
    expect(alarmBuzzerText(running("quiet"), true)).toBe(
      "ブザー: 鳴らす警報はありません",
    );
    expect(alarmBuzzerText(running(), true)).toBe(
      "ブザー: 鳴らす警報はありません",
    );
  });
  it("is quiet without an Engine and unsupported without a host", () => {
    expect(alarmBuzzerText({ ...running("ringing"), engine: null }, true)).toBe(
      "ブザー: 鳴らす警報はありません",
    );
    expect(alarmBuzzerText(running("ringing"), false)).toBe(
      "ブザー: この版では鳴らしません",
    );
  });
});

describe("ACK on buzzer stop", () => {
  const project = {
    manifest: { projectId: "p", projectRevision: 3 } as Project["manifest"],
    alarms: {
      definitions: [
        {
          id: "t",
          name: "T",
          enabled: true,
          ackOnSilence: true,
          source: {
            kind: "threshold" as const,
            tag: "T",
            limits: {
              h: { value: 2, severity: "high" as const },
              hh: { value: 3, severity: "high" as const },
            },
          },
        },
      ],
    },
  };
  const active = condition({
    active: true,
    acked: false,
    seq: 2,
    recurrence: 3,
  });
  const snap = snapshot(
    { "t:h": active, "t:hh": condition({ acked: false }), pump: active },
    { buzzer: "ringing" },
  );
  function fixture() {
    const ack = vi
      .fn<NonNullable<AlarmFeed["ack"]>>()
      .mockResolvedValue([
        { conditionId: "t:h", result: { kind: "accepted" } },
      ]);
    const silenceBuzzer = vi
      .fn<NonNullable<AlarmFeed["silenceBuzzer"]>>()
      .mockResolvedValue("silenced");
    return {
      ack,
      silenceBuzzer,
      snapshot: async () => snap,
      subscribe: async () => () => {},
    };
  }
  const isCurrentFeed = () => true;
  it("takes only enabled active occurrences, even with another returned or unconfigured alarm", async () => {
    const feed = fixture();
    expect(
      await stopAlarmBuzzer(feed, snap, { project }, null, isCurrentFeed),
    ).toBeNull();
    expect(feed.ack).toHaveBeenCalledWith(
      [{ conditionId: "t:h", occurrence: "occ-2", recurrence: 3 }],
      undefined,
    );
  });
  it("never retries an uncertain ACK, or sends one after a failed local stop", async () => {
    const feed = fixture();
    feed.silenceBuzzer.mockRejectedValueOnce(new Error("stop"));
    await expect(
      stopAlarmBuzzer(feed, snap, { project }, null, isCurrentFeed),
    ).rejects.toThrow("stop");
    expect(feed.ack).not.toHaveBeenCalled();
    feed.ack.mockRejectedValueOnce(new Error("uncertain"));
    expect(
      await stopAlarmBuzzer(feed, snap, { project }, null, isCurrentFeed),
    ).toBe("check");
    expect(feed.ack).toHaveBeenCalledTimes(1);
  });
  it("keeps silence local for stale data, another project or an idle buzzer", async () => {
    const feed = fixture();
    for (const state of [
      null,
      { ...snap, pendingConditionChanges: true },
      { ...snap, monitored: { projectId: "q" } },
      { ...snap, buzzer: "quiet" as const },
    ]) {
      await stopAlarmBuzzer(feed, state, { project }, null, isCurrentFeed);
    }
    expect(feed.silenceBuzzer).toHaveBeenCalledTimes(4);
    expect(feed.ack).not.toHaveBeenCalled();
  });
});

it("matches the alarm server definition fingerprint and ignores the terminal buzzer option", async () => {
  expect(
    await alarmDefinitionsFingerprint([
      {
        id: "a1",
        name: "炉",
        enabled: true,
        onDelayMs: 1000,
        severity: "high",
        source: { kind: "bit", tag: "T1", activeWhen: true },
        ackOnSilence: true,
      },
    ]),
  ).toBe("a49738f4fe953633a60d2ecf783e51a32b582c9897398070a71e9e2ae9affef7");
});

it("ignores the translations, which are never sent to the alarm server", async () => {
  expect(
    await alarmDefinitionsFingerprint([
      {
        id: "a1",
        name: "炉",
        nameTranslations: { en: "Furnace" },
        messageTranslations: { en: "Too hot" },
        enabled: true,
        onDelayMs: 1000,
        severity: "high",
        source: { kind: "bit", tag: "T1", activeWhen: true },
      },
    ]),
  ).toBe("a49738f4fe953633a60d2ecf783e51a32b582c9897398070a71e9e2ae9affef7");
});

it("covers the labels, as the list sent to the alarm server does", async () => {
  // scada-server の `sending.rs` の試験と同じ値（ずれると自動 ACK が止まる。#702）。
  expect(
    await alarmDefinitionsFingerprint([
      {
        id: "a1",
        name: "炉",
        enabled: true,
        onDelayMs: 1000,
        severity: "high",
        source: { kind: "bit", tag: "T1", activeWhen: true },
        labels: { class: "major", area: "A棟" },
        ackOnSilence: true,
      },
    ]),
  ).toBe("76712b6ab9ef93558806bd746348de1fa101b75931ae36e521b5aca561fd083b");
});

describe("the alarm texts in the language shown (#607)", () => {
  const base = snapshot({
    pump: condition({ active: true, acked: false, seq: 1 }),
    "t:h": condition({ active: true, acked: false, seq: 2 }),
  });
  const translated: AlarmSnapshot = {
    ...base,
    applied: {
      ...base.applied!,
      texts: { pump: { en: { name: "Pump", message: "Stopped" } } },
    },
  };

  it("changes the texts only: not the order, the severity or what an ACK sends", () => {
    const ja = alarmListCurrent(translated, { ...context, locale: "ja" });
    const en = alarmListCurrent(translated, { ...context, locale: "en" });
    expect(en.rows.map((row) => [row.name, row.message])).toEqual([
      ["温度 H", "高"],
      ["Pump", "Stopped"],
    ]);
    expect(ja.rows.map((row) => row.name)).toEqual(["温度 H", "ポンプ"]);
    expect(alarmAckTargets(en.rows)).toEqual(alarmAckTargets(ja.rows));
    expect(en.rows.map((row) => row.severity)).toEqual(
      ja.rows.map((row) => row.severity),
    );
  });
});
