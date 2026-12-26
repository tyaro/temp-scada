import { describe, expect, it } from "vitest";
import { alarmBannerView } from "./alarm-banner";
import { alarmConditionView } from "./alarm-view";
import {
  browserAlarmRowText,
  browserAlarmView,
  type BrowserAlarmDisplay,
} from "./browser-alarms";
import { GATE_TEXTS } from "./provisional-gate";

const display = (
  patch: Partial<BrowserAlarmDisplay> = {},
  condition = "active_unacked",
): BrowserAlarmDisplay => ({
  source: "alarmServer",
  state: "live",
  lastReceivedMs: 1_000,
  provisionalGate: null,
  mirror: {
    session: { id: "s", generation: 1 },
    seq: 3,
    hubId: "hub",
    engine: { state: "running" },
    applied: {
      project_id: "p",
      revision: 1,
      hash: "h",
      applied_at_ms: 1,
      alarms: 1,
    },
    conditions: [
      {
        id: "a",
        display: condition,
        active: true,
        acked: false,
        occurrence: "o",
        recurrence: 0,
        occurred_at_ms: 1,
        name: "高温",
        message: "温度が高い",
        severity: "high",
        ackMode: "manual",
      },
    ],
  },
  ...patch,
});
const banner = (value: BrowserAlarmDisplay | undefined, project = "p") => {
  const { snapshot, override } = browserAlarmView(value);
  return alarmBannerView(snapshot, project, override);
};

describe("browser alarm display", () => {
  it("draws an alarm and its ACK like the main window", () => {
    expect(banner(display())).toMatchObject({
      kind: "alarm",
      selected: { name: "高温", state: "activeUnacked", severity: "high" },
      count: "警報 1 件（未確認 1 件）",
    });
    expect(banner(display({}, "active_acked")).count).toBe(
      "警報 1 件（未確認 0 件）",
    );
    const { snapshot } = browserAlarmView(display());
    expect(alarmConditionView(snapshot, "p", "a")).not.toEqual(
      alarmConditionView(null, "p", "a"),
    );
  });
  it("leaves the classes that are not for the banner out of it", () => {
    const value = display({}, "active_acked");
    const mirror = value.mirror!;
    const quiet = {
      ...value,
      mirror: {
        ...mirror,
        conditions: [
          {
            ...mirror.conditions[0],
            ackMode: "none",
            labels: { class: "process" },
          },
        ],
      },
    };
    const { snapshot, override } = browserAlarmView(quiet);
    const row = {
      key: "process",
      name: "工程",
      severity: "low",
      ackMode: "none",
    } as const;
    const kind = (banner?: boolean) =>
      alarmBannerView(snapshot, "p", override, null, [{ ...row, banner }]).kind;
    expect(kind(false)).toBe("none");
    expect(kind()).toBe("alarm");
  });
  it("tells whether the alarm server keeps the labels", () => {
    const value = display();
    expect(browserAlarmView(value).snapshot.server?.history).toBeUndefined();
    const history = { id: "h", seq: 3 };
    const { snapshot } = browserAlarmView({
      ...value,
      mirror: { ...value.mirror!, history },
    });
    expect(snapshot.server?.history).toEqual(history);
  });
  it("shows no alarm only while the mirror is current", () => {
    expect(banner(display({}, "normal")).kind).toBe("none");
    expect(banner(display({ state: "stale", mirror: null }))).toMatchObject({
      kind: "unmonitored",
      main: expect.stringContaining("受信が途絶えました"),
    });
    expect(banner(undefined).kind).toBe("unmonitored");
    expect(banner(display(), "other").kind).toBe("otherProject");
  });
  it("points to the server PC while the provisional engine judges", () => {
    expect(
      banner(display({ source: "provisional", mirror: null })).main,
    ).toContain(GATE_TEXTS.ja.sharedProvisional);
  });
  it("keeps the originals and gives the texts beside them", () => {
    const value = display();
    const texts = { en: { name: "Overheat" } };
    const [condition] = value.mirror!.conditions;
    const { snapshot } = browserAlarmView({
      ...value,
      mirror: { ...value.mirror!, conditions: [{ ...condition!, texts }] },
    });
    expect(snapshot.applied?.displays.a?.name).toBe("高温");
    expect(snapshot.applied?.texts).toEqual({ a: texts });
    expect(browserAlarmView(value).snapshot.applied?.texts).toBeUndefined();
    const selected = (locale: "ja" | "en") =>
      alarmBannerView(snapshot, "p", null, locale).selected;
    expect(selected("en")).toMatchObject({
      name: "Overheat",
      message: "温度が高い",
    });
    expect(selected("ja")?.name).toBe("高温");
  });
  it("picks each field of a row of the list", () => {
    const row = {
      name: "高温",
      message: "温度が高い",
      texts: { en: { message: "Too hot" } },
    };
    expect(browserAlarmRowText(row, "en")).toEqual({
      name: "高温",
      message: "Too hot",
      messageLang: "en",
    });
    expect(browserAlarmRowText(row, "ja")).toEqual({
      name: "高温",
      message: "温度が高い",
    });
    // No original message: none is made up from the translation.
    expect(browserAlarmRowText({ ...row, message: null }, "en").message).toBe(
      "",
    );
  });
});
