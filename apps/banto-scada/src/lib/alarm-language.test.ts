import { describe, expect, it } from "vitest";
import type { AlarmConditionState, AlarmSnapshot } from "./alarm-mirror";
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
import { alarmSoundFallbackNotice } from "./alarm-settings";
import { alarmValueColor } from "./alarm-value-color";
import { ALARM_UNKNOWN_REASON_LABELS, alarmViewText } from "./alarm-view";
import {
  alarmOverrideText,
  heldEngineStatusText,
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
});
