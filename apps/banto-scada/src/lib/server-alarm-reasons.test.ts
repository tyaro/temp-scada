import { describe, expect, it } from "vitest";
import { alarmBannerView } from "./alarm-banner";
import {
  ALARM_EVENT_KINDS,
  CHANGED_WHILE_UNAVAILABLE,
  OTHER_PROJECT_TEXT,
  alarmHistoryReplacedText,
  alarmHistoryRow,
  alarmListCurrent,
  alarmMissedText,
  nextAlarmMissedNotice,
} from "./alarm-list";
import { alarmStatusLabel } from "./alarm-list/alarm-status";
import { AlarmMirror } from "./alarm-mirror";
import {
  SERVER_ALARM_REASONS,
  serverAlarmReasonText,
} from "./server-alarm-reasons";
import {
  MissedNotifications,
  camelOf,
  changeOf,
  eventReadOf,
  snapshotOf,
  type ServerAlarmSnapshot,
} from "./server-alarm-feed";

const PROJECT = "project-a";

// Rust の値の全部（変わったらここと表を揃える）。
/** `MirrorState`（crates/scada-server/src/alarm_server/mirror.rs）。 */
const MIRROR_STATES = [
  "not_configured",
  "invalid_setting",
  "connecting",
  "awaiting_snapshot",
  "live",
  "stale",
  "disconnected",
  "resyncing",
  "unreachable",
  "definitions_mismatch",
  "certificate_mismatch",
  "alarm_key_invalid",
  "alarm_key_missing",
  "alarm_key_unreadable",
  "alarm_hub_mismatch",
];
/** `Awaiting`（src-tauri/src/server_alarm.rs）と、端末が server に届かないとき。 */
const AWAITING = ["connecting", "reconnecting", "resyncing"];
/** `EngineUnavailableReason`（wire.rs、`unknown` は理由の無いときも）。 */
const ENGINE_REASONS = [
  "disconnected",
  "receive_lost",
  "hub_mismatch",
  "unknown",
];

function raw(over: Partial<ServerAlarmSnapshot> = {}): ServerAlarmSnapshot {
  return {
    source: "alarmServer",
    status: {
      instanceId: "i",
      mirrorGeneration: 1,
      connectionId: "c",
      state: "live",
      hasMirror: true,
      current: true,
      lastReceivedMs: new Date(2026, 11, 10, 9, 8, 7).getTime(),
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
        revision: 1,
        hash: "h",
        applied_at_ms: 1,
        alarms: 1,
      },
      conditions: [
        {
          id: "a1",
          display: "active_unacked",
          active: true,
          acked: false,
          occurrence: "o1",
          recurrence: 0,
          order_key: { generation: 1, seq: 1 },
          occurred_at_ms: 1,
          name: "ポンプ",
          message: "停止",
          severity: "high",
          ackMode: "manual",
        },
      ],
    },
    buzzer: "quiet",
    buzzerSound: null,
    ...over,
  };
}

describe("reason texts (§5.1, two levels)", () => {
  it("has a text for every value the feed can produce", () => {
    const keys = [
      "terminal.serverUnreachable",
      ...AWAITING.map((a) => `terminal.${camelOf(a)}`),
      ...MIRROR_STATES.map((s) => `server.${camelOf(s)}`),
      ...ENGINE_REASONS.map((r) => `engine.${camelOf(r)}`),
    ];
    for (const key of keys) {
      expect(Object.hasOwn(SERVER_ALARM_REASONS, key), key).toBe(true);
      expect(serverAlarmReasonText(key)).not.toBe(key);
    }
    expect(Object.keys(SERVER_ALARM_REASONS).sort()).toEqual(
      [...new Set(keys)].sort(),
    );
  });

  it("splits the terminal side from the server side and names the reason", () => {
    expect(serverAlarmReasonText("terminal.serverUnreachable")).toBe(
      "scada-server に接続できません",
    );
    const received = new Date(2026, 11, 10, 9, 8, 7).getTime();
    expect(serverAlarmReasonText("server.alarmKeyInvalid", received)).toBe(
      "scada-server から警報サーバーに届きません（最終受信 09:08:07）: 警報サーバーの読む鍵が無効です",
    );
    expect(serverAlarmReasonText("server.certificateMismatch")).toContain(
      "警報サーバーの証明書が変わりました",
    );
    expect(serverAlarmReasonText("server.alarmHubMismatch")).toContain(
      "警報サーバーは別の設備（Hub）用です",
    );
    expect(serverAlarmReasonText("server.notConfigured")).toContain(
      "警報サーバーの設定がありません",
    );
    expect(serverAlarmReasonText("terminal.resyncing")).toContain(
      "この端末で警報の写しを取り直しています",
    );
  });

  it("shows an unknown value as it is", () => {
    expect(serverAlarmReasonText("server.later")).toBe("server.later");
  });

  it("shows the reason on the banner, the list and the status line", () => {
    const keyInvalid = snapshotOf(
      raw({
        status: {
          ...raw().status!,
          state: "alarm_key_invalid",
          current: false,
        },
      }),
    );
    expect(alarmBannerView(keyInvalid, PROJECT).main).toContain(
      "警報 監視できていません（scada-server から警報サーバーに届きません（最終受信 09:08:07）: 警報サーバーの読む鍵が無効です）",
    );
    const list = alarmListCurrent(keyInvalid, {
      feed: true,
      projectId: PROJECT,
      projectRevision: 1,
    });
    expect(list.engineRow).toContain("警報サーバーの読む鍵が無効です");
    expect(list.rows).toHaveLength(1);
    expect(alarmStatusLabel(keyInvalid, null, null, PROJECT)).toBe(
      "警報: 監視できていません（scada-server から警報サーバーに届きません）",
    );

    // 写しの無いときも「停止中」ではなく見えていない。
    const unreachable = snapshotOf(raw({ mirror: null, connected: false }));
    expect(alarmBannerView(unreachable, PROJECT)).toMatchObject({
      kind: "unmonitored",
      main: "警報 監視できていません（scada-server に接続できません）",
    });
    expect(
      alarmListCurrent(unreachable, {
        feed: true,
        projectId: PROJECT,
        projectRevision: 1,
      }).notices,
    ).toEqual(["監視できていません（scada-server に接続できません）"]);
  });
});

describe("the alarm server's engine (§5.1)", () => {
  it("notes reconciling and store_error and keeps the rows", () => {
    const snapshot = snapshotOf(
      raw({
        mirror: {
          ...raw().mirror!,
          engine: {
            state: "reconciling",
            pending_reconcile: 3,
            store_error: "disk full",
          },
        },
      }),
    );
    const list = alarmListCurrent(snapshot, {
      feed: true,
      projectId: PROJECT,
      projectRevision: 1,
    });
    expect(list.rows).toHaveLength(1);
    expect(list.notices).toEqual([
      "警報サーバー: 初期値の照合中（残り 3 件）。照合が終わるまで表示が変わることがあります。",
      "警報サーバー: 履歴に書けません（disk full）。書けるようになるまで記録が残りません。",
    ]);
    expect(alarmStatusLabel(snapshot, null, null, PROJECT)).toBe(
      "警報: 初期値の照合中・警報サーバーが履歴に書けません",
    );
  });

  it("follows the engine state of each change", () => {
    const mirror = new AlarmMirror();
    mirror.acceptSnapshot(
      snapshotOf(
        raw({
          mirror: { ...raw().mirror!, engine: { state: "reconciling" } },
        }),
      ),
    );
    mirror.acceptChange(
      changeOf({
        session: { id: "server", generation: 1 },
        seq: 1,
        conditions: {},
        engine: { state: "running" },
        events: [],
      }),
    );
    expect(mirror.current?.server?.engine?.state).toBe("running");
  });

  it("marks a row changed while unavailable", () => {
    const mirror = new AlarmMirror();
    mirror.acceptSnapshot(snapshotOf(raw()));
    mirror.acceptChange(
      changeOf({
        session: { id: "server", generation: 1 },
        seq: 1,
        conditions: { a1: { ...raw().mirror!.conditions[0] } },
        engine: { state: "running" },
        events: [
          {
            seq: 1,
            event_id: "e",
            wall_time_ms: 1,
            kind: "occurred",
            alarm_id: "a1",
            detail: { changedWhileUnavailable: true },
          },
        ],
      }),
    );
    const row = alarmListCurrent(mirror.current, {
      feed: true,
      projectId: PROJECT,
      projectRevision: 1,
    }).rows[0];
    expect(row.changedWhileUnavailable).toBe(true);
    expect(CHANGED_WHILE_UNAVAILABLE.mark).toBe("監視できない間に変化");
  });
});

describe("missed notifications on this terminal", () => {
  const gap = (count: number, fromMs: number, toMs: number | null) => ({
    count,
    fromMs,
    toMs,
  });

  it("tells a gap only after the recovery, with the host's times", () => {
    const missed = new MissedNotifications();
    // 開く前の回数は基準（その間は知らせない）。
    expect(missed.snapshot(2, [gap(2, 10, 20)])).toBeNull();
    // 取り直し中（host の間に終わりが無い）。
    expect(missed.snapshot(3, [gap(2, 10, 20), gap(3, 150, null)])).toBeNull();
    expect(missed.snapshot(3, [gap(2, 10, 20), gap(3, 150, 300)])).toEqual([
      { id: 3, fromMs: 150, toMs: 300 },
    ]);
    expect(
      missed.snapshot(5, [
        gap(3, 150, 300),
        gap(4, 400, 450),
        gap(5, 470, null),
      ]),
    ).toEqual([
      { id: 3, fromMs: 150, toMs: 300 },
      { id: 4, fromMs: 400, toMs: 450 },
    ]);
  });

  it("uses the host's start even when the screen handles an old change late", () => {
    // #547 オーナー: host が 50 に出した missed=0 の change を、画面は取りこぼし（55）の
    // 後の 65 に処理する。間の始めは host の時刻（50）で、画面の処理の時刻ではない。
    const missed = new MissedNotifications();
    expect(missed.snapshot(0, [])).toBeNull();
    missed.change(0, []);
    missed.change(1, [gap(1, 50, 70)]);
    expect(missed.snapshot(1, [gap(1, 50, 70)])).toEqual([
      { id: 1, fromMs: 50, toMs: 70 },
    ]);
  });

  it("does not lose a gap when its snapshot is not taken by the screen", () => {
    // #547 Codex: 二つの回復が change で届き、間の snapshot が画面に採られなくても、
    // 次に採られた snapshot から両方の間を案内する。
    const missed = new MissedNotifications();
    let notice = nextAlarmMissedNotice(
      { seenId: 0, shown: null },
      missed.snapshot(0, []),
    );
    missed.change(1, [gap(1, 100, 200)]);
    missed.snapshot(1, [gap(1, 100, 200)]); // 画面に採られなかった
    missed.change(2, [gap(1, 100, 200), gap(2, 300, 400)]);
    notice = nextAlarmMissedNotice(
      notice,
      missed.snapshot(2, [gap(2, 300, 400)]),
    );
    expect(notice.shown).toEqual({ fromMs: 100, toMs: 400 });
    // 案内済みの後の新しい間は、案内に足す。
    missed.change(3, [gap(3, 500, 600)]);
    notice = nextAlarmMissedNotice(
      notice,
      missed.snapshot(3, [gap(3, 500, 600)]),
    );
    expect(notice).toEqual({ seenId: 3, shown: { fromMs: 100, toMs: 600 } });
  });

  it("keeps the notice until dismissed and widens it for a later gap", () => {
    let notice = nextAlarmMissedNotice({ seenId: 0, shown: null }, [
      { id: 1, fromMs: 10, toMs: 20 },
    ]);
    expect(notice.shown).toEqual({ fromMs: 10, toMs: 20 });
    expect(
      nextAlarmMissedNotice(notice, [{ id: 1, fromMs: 10, toMs: 20 }]),
    ).toBe(notice);
    notice = nextAlarmMissedNotice(notice, [
      { id: 1, fromMs: 10, toMs: 20 },
      { id: 2, fromMs: 30, toMs: 40 },
    ]);
    expect(notice.shown).toEqual({ fromMs: 10, toMs: 40 });
    // 消した後の同じ id は出し直さない。
    const dismissed = { ...notice, shown: null };
    expect(
      nextAlarmMissedNotice(dismissed, [{ id: 2, fromMs: 30, toMs: 40 }]).shown,
    ).toBeNull();
    expect(
      alarmMissedText({
        fromMs: new Date(2026, 11, 10, 9, 0, 0).getTime(),
        toMs: new Date(2026, 11, 10, 9, 0, 5).getTime(),
      }),
    ).toBe(
      "この端末で警報の知らせを取りこぼしました（この端末の時計で 12/10 09:00:00〜12/10 09:00:05）。取りこぼした間の発生・復帰は「警報履歴を開く」で確かめてください。履歴は新しい順で、多いときは「続きを読む」でさかのぼれます（履歴の時刻は警報サーバーの時計です）。",
    );
  });
});

describe("history (§5.3)", () => {
  it("names the new kinds", () => {
    const kinds = Object.fromEntries(ALARM_EVENT_KINDS);
    for (const kind of [
      "ended",
      "definitionsApplied",
      "engineUnavailableStarted",
      "engineUnavailableEnded",
      "autoAcked",
    ])
      expect(Object.hasOwn(kinds, kind), kind).toBe(true);
    expect(
      alarmHistoryRow(
        eventReadOf({
          seq: 1,
          event_id: "e",
          wall_time_ms: 1,
          kind: "definitionsApplied",
          project_id: PROJECT,
        }),
        { projectId: PROJECT },
      ).kindText,
    ).toBe("定義の適用");
  });

  it("names rows of this project and marks other or unknown projects", () => {
    const row = (projectId: string | null, alarmId: string | null = "a1") =>
      alarmHistoryRow(
        eventReadOf({
          seq: 1,
          event_id: "e",
          wall_time_ms: 1,
          kind: "occurred",
          alarm_id: alarmId,
          project_id: projectId,
        }),
        {
          projectId: PROJECT,
          displays: {
            a1: {
              name: "ポンプ",
              message: "停止",
              severity: "high",
              limitLabel: null,
            },
          },
        },
      );
    expect(row(PROJECT)).toMatchObject({
      alarmId: "a1",
      name: "ポンプ",
      otherProject: false,
      note: "",
    });
    for (const other of ["project-b", null])
      expect(row(other)).toMatchObject({
        alarmId: "a1",
        name: "a1",
        otherProject: true,
        note: OTHER_PROJECT_TEXT,
      });
    // 警報の id の無い行は、Project が不明なだけでは印を付けない。
    expect(row(null, null).otherProject).toBe(false);
    expect(row("project-b", null).otherProject).toBe(true);
  });

  it("says the history was recreated, and read again only once it was", () => {
    expect(alarmHistoryReplacedText(null)).toBeNull();
    expect(alarmHistoryReplacedText("reading")).toBe(
      "警報サーバーの履歴が作り直されました（復元など）。",
    );
    expect(alarmHistoryReplacedText("reread")).toBe(
      "警報サーバーの履歴が作り直されました（復元など）。先頭から読み直しました。",
    );
  });
});
