import { describe, expect, it } from "vitest";
import {
  alarmMirrorStateText,
  alarmMirrorTone,
  alarmServerDraftOf,
  alarmServerFromDraft,
  alarmSettingErrorText,
  alarmTlsText,
  createAlarmServerSettingHost,
  type AlarmMirrorState,
  type AlarmServerStatusView,
} from "./alarm-server-setting";
import { createServerSettingsHost } from "./server-status";

const ID = "0190a0b0-0000-7000-8000-0000000000aa";
const FINGERPRINT = Array(32).fill("AB").join(":");

describe("alarm server setting (#480 P6b-2a)", () => {
  it("sends each command under its argument names", async () => {
    const calls: unknown[] = [];
    const host = createAlarmServerSettingHost(
      async <T>(command: string, args?: Record<string, unknown>) => {
        calls.push([command, args]);
        return undefined as T;
      },
    );
    await host.get();
    await host.save("https://192.0.2.10:8725", FINGERPRINT, "al_key");
    await host.save("http://127.0.0.1:8725", null, "al_key");
    await host.setSource("alarmServer");
    await host.remove();
    await host.status();
    expect(calls).toEqual([
      ["server_alarm_setting_get", undefined],
      [
        "server_alarm_server_save",
        {
          url: "https://192.0.2.10:8725",
          certificateFingerprint: FINGERPRINT,
          readKey: "al_key",
        },
      ],
      [
        "server_alarm_server_save",
        {
          url: "http://127.0.0.1:8725",
          certificateFingerprint: null,
          readKey: "al_key",
        },
      ],
      ["server_alarm_source_set", { source: "alarmServer" }],
      ["server_alarm_server_remove", undefined],
      ["server_alarm_status", undefined],
    ]);
    expect(
      createServerSettingsHost(async <T>() => null as T).alarmServer,
    ).toBeDefined();
  });

  it("names every mirror state in Japanese", () => {
    const cases: [AlarmMirrorState, string][] = [
      ["not_configured", "未設定"],
      ["connecting", "接続中"],
      ["awaiting_snapshot", "最初の snapshot 待ち"],
      ["live", "受信中"],
      ["unreachable", "届きません"],
      ["alarm_key_invalid", "鍵が無効"],
      ["alarm_key_missing", "鍵が保存されていません"],
      ["alarm_hub_mismatch", "別の設備（Hub）用"],
      ["certificate_mismatch", "証明書が変わりました"],
      ["stale", "途絶えて"],
    ];
    for (const [state, text] of cases)
      expect(alarmMirrorStateText(state)).toContain(text);
    expect(alarmMirrorTone("live")).toBe("success");
    expect(alarmMirrorTone("not_configured")).toBe("neutral");
    expect(alarmMirrorTone("awaiting_snapshot")).toBe("warning");
    expect(alarmMirrorTone("alarm_key_invalid")).toBe("danger");
  });

  it("starts the draft from the saved setting, never with a key", () => {
    expect(
      alarmServerDraftOf({
        alarmSource: "provisional",
        server: {
          url: "https://192.0.2.10:8725",
          certificateFingerprint: FINGERPRINT,
          connectionId: ID,
        },
        keyStored: true,
      }),
    ).toEqual({
      url: "https://192.0.2.10:8725",
      fingerprint: FINGERPRINT,
      readKey: "",
    });
    expect(
      alarmServerDraftOf({ alarmSource: "provisional", keyStored: false }),
    ).toEqual({ url: "", fingerprint: "", readKey: "" });
  });

  it("asks for the URL, the fingerprint of https and the key", () => {
    expect(
      alarmServerFromDraft({ url: " ", fingerprint: "", readKey: "k" }),
    ).toHaveProperty("issue");
    expect(
      alarmServerFromDraft({
        url: "https://192.0.2.10:8725",
        fingerprint: "",
        readKey: "k",
      }),
    ).toMatchObject({ issue: expect.stringContaining("tls-fingerprint") });
    expect(
      alarmServerFromDraft({
        url: "http://127.0.0.1:8725",
        fingerprint: "",
        readKey: "",
      }),
    ).toMatchObject({ issue: expect.stringContaining("読む鍵") });
    // http sends no fingerprint, even one left in the field.
    expect(
      alarmServerFromDraft({
        url: " http://127.0.0.1:8725 ",
        fingerprint: FINGERPRINT,
        readKey: "k",
      }),
    ).toEqual({
      url: "http://127.0.0.1:8725",
      certificateFingerprint: null,
      readKey: "k",
    });
    expect(
      alarmServerFromDraft({
        url: "HTTPS://192.0.2.10:8725",
        fingerprint: ` ${FINGERPRINT} `,
        readKey: "k",
      }),
    ).toEqual({
      url: "HTTPS://192.0.2.10:8725",
      certificateFingerprint: FINGERPRINT,
      readKey: "k",
    });
  });

  it("explains the refusals", () => {
    expect(alarmSettingErrorText({ code: "invalid_setting" })).toContain(
      "http://127.0.0.1",
    );
    expect(alarmSettingErrorText({ code: "storage_failed" })).toContain(
      "変えていません",
    );
    expect(alarmSettingErrorText({ code: "not_embedded" })).toContain(
      "server の端末",
    );
    expect(alarmSettingErrorText("editorOnly")).toContain("Editor");
    expect(alarmSettingErrorText({ code: "x" })).toContain("（x）");
  });

  it("warns of the alarm server's certificate expiry", () => {
    const status = (tls: unknown): AlarmServerStatusView =>
      ({
        mirror: { state: "live", hasMirror: true, current: true },
        detail: { version: "1", tls },
      }) as AlarmServerStatusView;
    expect(alarmTlsText(status(null))).toBeNull();
    expect(
      alarmTlsText(
        status({ notAfterMs: 0, expiresSoon: false, expired: false }),
      ),
    ).toBeNull();
    expect(
      alarmTlsText(
        status({ notAfterMs: 0, expiresSoon: true, expired: false }),
      ),
    ).toContain("近づいて");
    expect(
      alarmTlsText(status({ notAfterMs: 0, expiresSoon: true, expired: true })),
    ).toContain("切れて");
  });
});
