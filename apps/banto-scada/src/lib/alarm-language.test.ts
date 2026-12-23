import { describe, expect, it } from "vitest";
import en from "../../messages/en.json";
import {
  ALARM_EVENT_KINDS,
  ackAttributionParts,
  alarmAckRefusalText,
  alarmAckResultText,
  alarmBuzzerText,
  alarmEventKindText,
  alarmHistoryIssueText,
  alarmHistoryReplacedText,
  alarmHistoryRow,
  alarmListCurrent,
  alarmMissedText,
} from "./alarm-list";
import { silenceNoteText } from "./alarm-list/silence";
import type { AlarmConditionState, AlarmSnapshot } from "./alarm-mirror";
import {
  alarmLoginErrorText,
  alarmServerAckRefusalText,
  serverAckResultText,
} from "./alarm-server-session";
import {
  ALARM_ENGINE_UNAVAILABLE_LABELS,
  ALARM_STATUS_LABELS,
  ALARM_UNAVAILABLE_LABELS,
  alarmBannerView,
  alarmStatusText,
  alarmUnavailableText,
  engineUnavailableText,
} from "./alarm-banner";
import { alarmStatusLabel } from "./alarm-list/alarm-status";
import {
  alarmSettingsEntryReason,
  alarmSoundFallbackNotice,
} from "./alarm-settings";
import { alarmValueColor } from "./alarm-value-color";
import { ALARM_UNKNOWN_REASON_LABELS, alarmViewText } from "./alarm-view";
import {
  alarmOverrideText,
  gateReasonText,
  gateRecheckText,
  heldEngineStatusText,
  provisionalGateView,
  type AlarmOverride,
} from "./provisional-gate";
import {
  SERVER_ALARM_DETAILS_EN,
  SERVER_ALARM_REASONS,
  serverAlarmReasonHeading,
  serverAlarmReasonText,
} from "./server-alarm-reasons";

// 警報の上端・帯・小札の英語（#607）。日本語の文は各モジュールの試験が見る。
const japanese = /[ぁ-んァ-ヶ一-龠（）「」・／、。]/;
const OVERRIDES: AlarmOverride[] = ["pending", "judging", "sharedProvisional"];

const condition = (
  patch: Partial<AlarmConditionState> = {},
): AlarmConditionState =>
  ({
    active: true,
    acked: false,
    occurrence: "o1",
    recurrence: 0,
    orderKey: { generation: 1, seq: 1 },
    occurredAtMs: 0,
    timer: null,
    unavailable: null,
    ...patch,
  }) as AlarmConditionState;

const snapshot = (
  conditions: Record<string, AlarmConditionState> = {},
  patch: object = {},
): AlarmSnapshot =>
  ({
    status: "running",
    monitored: { projectId: "p" },
    applied: {
      projectId: "p",
      projectRevision: 1,
      displays: {
        a: { name: "Furnace", message: "Too hot", severity: "high" },
      },
    },
    engine: { conditions, unavailable: null },
    ...patch,
  }) as unknown as AlarmSnapshot;

describe("the alarm words in English (#607)", () => {
  it("has each reason in English", () => {
    const own = (key: string, text: string) => {
      expect(text, key).not.toMatch(japanese);
      // 訳が無ければ名前のまま返る。1 語の名前（stale など）は訳も同じでよい。
      if (/[A-Z.]/.test(key)) expect(text).not.toBe(key);
    };
    for (const key of Object.keys(ALARM_STATUS_LABELS))
      own(key, alarmStatusText(key, "en"));
    for (const key of Object.keys(ALARM_UNAVAILABLE_LABELS))
      own(key, alarmUnavailableText(key, "en"));
    for (const key of Object.keys(ALARM_ENGINE_UNAVAILABLE_LABELS))
      own(key, engineUnavailableText(null, key, "en"));
    for (const [key, { detail }] of Object.entries(SERVER_ALARM_REASONS)) {
      own(key, serverAlarmReasonText(key, 0, "en"));
      own(key, serverAlarmReasonHeading(key, "en")!);
      // 2 段目の文がある名前は、英語にも 2 段目がある。
      expect(Object.hasOwn(SERVER_ALARM_DETAILS_EN, key), key).toBe(
        detail !== null,
      );
    }
    for (const reason of Object.keys(ALARM_UNKNOWN_REASON_LABELS))
      own(
        reason,
        alarmViewText(
          { state: "unknown", reason, unavailableMark: false } as never,
          "en",
        ),
      );
    for (const override of OVERRIDES)
      own(override, alarmOverrideText(override, "en"));
    for (const status of [
      "switchPending",
      "pendingUnverified",
      "alarmServerJudging",
      "alarmServer",
    ])
      own(status, heldEngineStatusText(status, "en")!);
    own("X", alarmSoundFallbackNotice({ fallback: "x" } as never, "en")!);
  });

  it("tells the status of the top bar", () => {
    const label = (
      value: AlarmSnapshot | null,
      read: string | null = null,
      host: string | null = null,
      subscribe: string | null = null,
      resyncing = false,
    ) => alarmStatusLabel(value, read, host, "p", subscribe, resyncing, "en");
    expect(label(snapshot())).toBe("Alarms: monitoring");
    const historyWriteFailure = { unrecordedEvents: 2 };
    expect(
      label(
        snapshot({}, { historyWriteFailure, rereadFailure: { failures: 3 } }),
      ),
    ).toBe(
      "Alarms: cannot write the history (not recorded: 2), values could not be read again (3 times)",
    );
    const server = { engine: { state: "reconciling", storeError: "disk" } };
    for (const text of [
      label(null),
      label(null, "x"),
      label(null, null, null, "x"),
      label(snapshot(), null, null, null, true),
      ...["terminalUnavailable", "noDataDir", "auth_phase_unavailable"].map(
        (host) => label(null, null, host),
      ),
      ...[
        "noHub",
        "pendingUnverified",
        "alarmServer",
        "server.stale",
        "terminal.connecting",
      ].map((status) => label(snapshot({}, { status, engine: null }))),
      label(
        snapshot(
          {},
          {
            historyWriteFailure,
            engine: { conditions: {}, unavailable: "disconnected" },
          },
        ),
      ),
      label(snapshot({}, { server })),
      label(snapshot({}, { monitored: { projectId: "other" } })),
      label(snapshot({}, { pendingUnknown: true })),
      label(snapshot({}, { pendingConditionChanges: true })),
      label(snapshot({}, { pendingDisplayChanges: true })),
    ]) {
      expect(text).toMatch(/^Alarms: /);
      expect(text).not.toMatch(japanese);
    }
  });

  it("tells the banner, with the fixed words Japanese without a language", () => {
    const value = snapshot({
      a: condition({ active: false }),
      b: condition({ active: false, acked: true, unavailable: "stale" }),
    });
    const en = alarmBannerView(value, "p", null, "en");
    expect(en.main).toMatch(/^Returned .+ Furnace Too hot$/);
    expect(en.count).toBe("Alarms: 1 (unacked: 1)");
    expect(en.unavailable).toBe("Not evaluated: 1 (stale)");
    expect(en.label).toBe(
      `Latest alarm: ${en.main} / ${en.count} / ${en.unavailable}`,
    );
    expect(alarmBannerView(value, "p").count).toBe("警報 1 件（未確認 1 件）");
    for (const view of [
      alarmBannerView(null, "p", null, "en"),
      alarmBannerView(snapshot(), "p", null, "en"),
      alarmBannerView(snapshot(), "other", null, "en"),
      ...["stopped", "server.stale", "alarmServerJudging"].map((status) =>
        alarmBannerView(
          snapshot({}, { status, engine: null }),
          "p",
          null,
          "en",
        ),
      ),
      alarmBannerView(
        snapshot(
          {},
          { engine: { conditions: {}, unavailable: "receiveLost" } },
        ),
        "p",
        null,
        "en",
      ),
      ...OVERRIDES.map((override) =>
        alarmBannerView(snapshot(), "p", override, "en"),
      ),
    ])
      expect(view.label).not.toMatch(japanese);
  });

  it("tells the state beside a colored value", () => {
    const definition = { id: "a", name: "Furnace", source: { kind: "bit" } };
    const title = (value: AlarmSnapshot | null) =>
      alarmValueColor(definition as never, value, "p", false, "en").title;
    expect(title(snapshot({ a: condition() }))).toBe(
      "Alarm Furnace: active, unacknowledged",
    );
    expect(
      title(snapshot({ a: condition({ acked: true, unavailable: "bad" }) })),
    ).toBe("Alarm Furnace: active, not evaluated");
    expect(
      title(snapshot({ a: condition({ active: false, acked: true }) })),
    ).toBe("Alarm Furnace: normal");
    expect(title(null)).toBe(
      "Alarm Furnace: unknown (no alarm status received)",
    );
  });

  it("tells the rows and the notices of the alarm list", () => {
    const context = {
      feed: true,
      projectId: "p",
      projectRevision: 1,
      locale: "en" as const,
    };
    const list = (value: AlarmSnapshot | null, patch: object = {}) =>
      alarmListCurrent(value, { ...context, ...patch });
    const { rows } = list(
      snapshot({
        a: condition({ unavailable: "stale" }),
        b: condition({ active: false }),
      }),
    );
    expect(rows[0]).toMatchObject({
      stateText: "active, unacknowledged",
      severityText: "High",
      unavailableText: "stale",
    });
    expect(rows[1]).toMatchObject({
      stateText: "returned, unacknowledged",
      severityText: "Low",
    });
    const engine = (state: string, pendingReconcile: number | null) => ({
      server: { engine: { state, pendingReconcile, storeError: "disk" } },
    });
    for (const view of [
      list(null),
      list(null, { feed: false }),
      list(null, { readError: "x" }),
      list(snapshot({}, { status: "server.stale", engine: null })),
      list(snapshot({}, { status: "noHub", engine: null })),
      list(snapshot({}, { historyWriteFailure: { unrecordedEvents: 2 } })),
      list(snapshot(), { projectId: "other" }),
      list(snapshot(), { projectRevision: 2 }),
      list(snapshot({}, engine("reconciling", 3))),
      list(snapshot({}, engine("reconciling", null))),
      list(
        snapshot(
          {},
          { engine: { conditions: {}, unavailable: "disconnected" } },
        ),
      ),
    ]) {
      const texts = [
        ...view.notices,
        ...(view.engineRow ? [view.engineRow] : []),
      ];
      expect(texts.length).toBeGreaterThan(0);
      for (const text of texts) expect(text).not.toMatch(japanese);
    }
  });

  it("tells the history, with the alarm names in the original language", () => {
    for (const [kind, text] of ALARM_EVENT_KINDS) {
      expect(alarmEventKindText(kind, "en"), kind).not.toMatch(japanese);
      expect(alarmEventKindText(kind, "en"), kind).not.toBe(kind);
      expect(alarmEventKindText(kind)).toBe(text);
    }
    const row = (kind: string, detail: object, locale?: "en") =>
      alarmHistoryRow(
        {
          seq: 1,
          sessionId: "s",
          projectId: "other",
          event: { atMs: 0, conditionId: "a", kind, detail },
          display: {
            name: "加熱炉",
            message: "高温",
            severity: "high",
            limitLabel: null,
          },
        } as never,
        { projectId: "p" },
        locale,
      );
    const ended = { user: "Sato", reason: "definitionChanged", unacked: true };
    expect(row("ended", ended, "en")).toMatchObject({
      name: "加熱炉",
      message: "高温",
      note: "acknowledged by: Sato, definition changed, still unacknowledged, another Project or unknown",
    });
    expect(row("ended", ended).note).toBe(
      "確認者 Sato・定義の変更・未確認のまま・別の Project／不明",
    );
    // この端末の Engine の記録は名前だけで、ログインの無い ACK と同じ名前の人を見分け
    // られないので、どちらも記録のまま（訳さない）。
    for (const user of ["未ログイン", "未ログイン（[Web] Panel 1）"]) {
      expect(row("acked", { user }, "en").noteParts.slice(0, 2)).toEqual([
        { text: "acknowledged by: " },
        { text: user, recorded: true },
      ]);
      expect(row("acked", { user }).note).toContain(`確認者 ${user}・`);
    }
    expect(
      row("engineUnavailableStarted", { reason: "receiveLost" }, "en").note,
    ).toBe("nothing received, another Project or unknown");
    expect(row("unavailableStarted", { reason: "bad" }, "en").note).toBe(
      "bad, another Project or unknown",
    );
    expect(row("engineStopped", { reason: "noHub" }, "en").note).toBe(
      "no Hub set, another Project or unknown",
    );
  });

  it("tells who acknowledged on the alarm server, by the recorded source", () => {
    const by = (patch: object, locale?: "en") =>
      ackAttributionParts(
        { name: "閲覧者", source: "scada", id: null, terminal: null, ...patch },
        locale,
      );
    const text = (patch: object, locale?: "en") =>
      by(patch, locale)
        .map((part) => part.text)
        .join("");
    // ログインの無い ACK は、照合元が SCADA で個人 ID が無い「閲覧者」。
    const terminal = "Panel 1";
    expect(text({ terminal }, "en")).toBe(
      "not signed in (reported by SCADA, no personal ID, reported terminal Panel 1)",
    );
    expect(text({ terminal })).toBe(
      "閲覧者（SCADA 申告・個人 ID なし・申告端末 Panel 1）",
    );
    // 同じ名前でも、個人 ID のある人・別の照合元の人は名前のまま。
    for (const patch of [
      { id: "u1" },
      { source: "session" },
      { source: "session", id: "7" },
      { source: null },
    ])
      expect(by(patch, "en")[0]).toEqual({ text: "閲覧者", recorded: true });
    expect(by({ name: "未ログイン" }, "en")[0]).toEqual({
      text: "未ログイン",
      recorded: true,
    });
    expect(text({ name: "Sato", source: "session", id: "7" }, "en")).toBe(
      "Sato (identity verified, ID 7)",
    );
    expect(text({ name: "Sato", source: "session" })).toBe(
      "Sato（本人確認済み・ID 不明）",
    );
    expect(text({ name: null, source: null }, "en")).toBe(
      "unknown (source not known)",
    );
    expect(text({ name: null, source: null })).toBe("不明（確認元不明）");
  });

  it("tells the answers of the list window", () => {
    const codes = [
      "alarm_session_expired",
      "alarm_permission_denied",
      "alarm_connection_changed",
      "alarm_session_changed",
      "alarm_key_invalid",
      "alarm_uncertain",
      "alarm_rejected",
      "alarm_not_configured",
      "alarm_login_failed",
      "alarm_login_locked",
      "alarm_unreachable",
      "alarm_certificate_mismatch",
      "invalid_request",
      "invalid_setting",
      "unknown_terminal",
      "from_the_future",
    ];
    const texts = [
      ...[
        "other_occurrence",
        "already_acknowledged",
        "not_found",
        "store_error",
        "engine_stopped",
        "hub_mismatch",
        "internal_error",
        "from_the_future",
      ].map((result) => serverAckResultText(result, "en")),
      ...[
        "accepted",
        "otherOccurrence",
        "alreadyAcked",
        "notFound",
        "historyUnavailable",
        "engineStopped",
        "failed",
      ].flatMap((kind) => [
        alarmAckResultText({ kind } as never, "en"),
        alarmAckResultText({ kind, reason: "noHub" } as never, "en"),
      ]),
      ...["unauthorized", "forbidden", "auth_failed", "x"].map((reason) =>
        alarmAckRefusalText(reason, "en"),
      ),
      ...codes.map((code) => alarmServerAckRefusalText(code, "en")),
      ...(["ack", "define", "scada", "viewer"] as const).flatMap((need) =>
        codes.map((code) => alarmLoginErrorText(code, need, "en")),
      ),
      ...(["definitions", "notAllowed", "check", "failed"] as const).map(
        (note) => silenceNoteText(note, "en"),
      ),
      ...["ringing", "silenced", "quiet"].map((buzzer) =>
        alarmBuzzerText(snapshot({}, { buzzer }), true, "en"),
      ),
      alarmBuzzerText(null, false, "en"),
      alarmHistoryIssueText("badPeriod", "en"),
      alarmHistoryIssueText("periodOrder", "en"),
      alarmHistoryIssueText({ failed: "x" }, "en"),
      alarmHistoryReplacedText("reading", "en")!,
      alarmHistoryReplacedText("reread", "en")!,
      alarmMissedText({ fromMs: 0, toMs: 1 }, "en"),
      alarmSettingsEntryReason(undefined, "en")!,
    ];
    for (const text of texts) {
      expect(text).not.toBe("");
      expect(text).not.toMatch(japanese);
    }
    // 受理は写しの変化で示す。
    expect(serverAckResultText("accepted", "en")).toBe("");
  });

  it("tells the switch on hold, naming the Japanese buttons as they are shown", () => {
    // Editor と server の設定の窓は日本語だけなので、押すボタンの名前だけは日本語で添える。
    const named = /警報を適用|警報サーバーへ適用|警報の元|警報サーバー/g;
    const gates = [
      { gate: "running", switchPending: true },
      { gate: "pendingUnverified" },
      { gate: "alarmServerJudging" },
    ];
    for (const gate of gates)
      for (const shared of [false, true]) {
        const view = provisionalGateView(gate as never, {
          shared,
          locale: "en",
        })!;
        expect(view.heading).not.toMatch(japanese);
        expect(view.detail!.replace(named, "")).not.toMatch(japanese);
        // 共有の端末には押すボタンが無い。
        if (shared) expect(view.detail).not.toMatch(japanese);
      }
    for (const reason of [
      "unchecked",
      "unknown_hub",
      "hub_mismatch",
      "engine_hub_unknown",
      "alarm_unreachable",
      "alarm_key_invalid",
      "alarm_certificate_mismatch",
      "alarm_rejected",
      "profile_corrupt",
      "storage_failed",
      "server_stopped",
      "not_embedded",
      "from_the_future",
    ])
      expect(gateReasonText(reason, "en"), reason).not.toMatch(japanese);
    for (const answer of [
      ...[...gates, { gate: "alarmServer" }, { gate: "notConfigured" }].map(
        (status) => ({ status: status as never }),
      ),
      { error: { code: "server_stopped" } },
    ])
      expect(gateRecheckText(answer, "en")).not.toMatch(japanese);
  });

  it("has no Japanese in the English dictionary of the alarms", () => {
    const alarms = Object.entries(en).filter(([key]) =>
      key.startsWith("alarm_"),
    );
    expect(alarms.length).toBeGreaterThan(100);
    for (const [key, text] of alarms) expect(text, key).not.toMatch(japanese);
  });
});
