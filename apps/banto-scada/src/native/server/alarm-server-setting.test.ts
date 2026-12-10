import { describe, expect, it } from "vitest";
import {
  ALARM_KEY_REAPPLY_TEXT,
  alarmKeyReapplyErrorText,
  alarmMirrorStateText,
  alarmMirrorTone,
  alarmServerDraftOf,
  alarmServerFromDraft,
  alarmSettingErrorText,
  alarmTlsText,
  ALARM_STATUS_OTHER_CONNECTION_TEXT,
  createAlarmServerSettingHost,
  createAlarmStatusReader,
  offersAlarmKeyReapply,
  type AlarmStatusShown,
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
    await host.reapply();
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
      ["server_alarm_server_reapply", undefined],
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
      ["alarm_key_unreadable", "資格情報ストアから読めませんでした"],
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

  it("offers re-reading the key when it could not be read (#480 P6b-2a review)", () => {
    expect(offersAlarmKeyReapply("alarm_key_unreadable")).toBe(true);
    expect(offersAlarmKeyReapply("alarm_key_missing")).toBe(true);
    for (const state of [
      "live",
      "not_configured",
      "alarm_key_invalid",
      "unreachable",
    ] as AlarmMirrorState[])
      expect(offersAlarmKeyReapply(state)).toBe(false);
    expect(alarmMirrorTone("alarm_key_unreadable")).toBe("danger");
    expect(ALARM_KEY_REAPPLY_TEXT).toContain("鍵を読み直して当て直す");
    expect(ALARM_KEY_REAPPLY_TEXT).toContain("server の再起動");
    expect(
      alarmKeyReapplyErrorText({ code: "storage_failed", message: "x" }),
    ).toContain("まだ読む鍵を資格情報ストアから読めません");
    expect(alarmKeyReapplyErrorText({ code: "not_embedded" })).toContain(
      "server を動かしていません",
    );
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

describe("alarm server status reader (#480 P6b-2a review)", () => {
  const A = "0190a0b0-0000-7000-8000-00000000000a";
  const B = "0190a0b0-0000-7000-8000-00000000000b";
  const liveOf = (id: string): AlarmServerStatusView => ({
    mirror: { connectionId: id, state: "live", hasMirror: true, current: true },
    detail: {
      version: "1",
      tls: { notAfterMs: 1, expiresSoon: true, expired: false },
    },
    connectionId: id,
  });
  function pending() {
    const reads: {
      resolve: (v: AlarmServerStatusView) => void;
      reject: (e: unknown) => void;
    }[] = [];
    const read = () =>
      new Promise<AlarmServerStatusView>((resolve, reject) =>
        reads.push({ resolve, reject }),
      );
    return { reads, read };
  }

  it("never shows A's live state or TLS expiry under B", async () => {
    const { reads, read } = pending();
    const shown: AlarmStatusShown[] = [];
    const reader = createAlarmStatusReader(read, (s) => shown.push(s));
    reader.setConnection(A);
    const first = reader.read();
    reads[0].resolve(liveOf(A));
    await first;
    expect(shown.at(-1)?.status?.mirror.state).toBe("live");

    const aLate = reader.read(); // A の答えが遅れる
    reader.setConnection(B); // B を保存した
    expect(shown.at(-1)).toEqual({ status: null, issue: null });
    const bRead = reader.read();
    reads[2].reject({ code: "server_stopped" });
    await bRead;
    reads[1].resolve(liveOf(A));
    await aLate;
    const last = shown.at(-1)!;
    expect(last.status).toBeNull();
    expect(last.issue).toBe(alarmSettingErrorText({ code: "server_stopped" }));
    expect(shown.slice(2).some((s) => s.status?.connectionId === A)).toBe(
      false,
    );
  });

  it("drops a superseded read and an answer for another connection", async () => {
    const { reads, read } = pending();
    const shown: AlarmStatusShown[] = [];
    const reader = createAlarmStatusReader(read, (s) => shown.push(s));
    reader.setConnection(B);
    const older = reader.read();
    const newer = reader.read();
    reads[1].resolve(liveOf(B));
    await newer;
    reads[0].reject({ code: "storage_failed" });
    await older;
    expect(shown.at(-1)?.status?.connectionId).toBe(B);

    const again = reader.read();
    reads[2].resolve(liveOf(A)); // 写しはまだ A を名乗っている
    await again;
    expect(shown.at(-1)).toEqual({
      status: null,
      issue: ALARM_STATUS_OTHER_CONNECTION_TEXT,
    });
  });

  it("a removed connection accepts only a not-configured answer", async () => {
    const { reads, read } = pending();
    const shown: AlarmStatusShown[] = [];
    const reader = createAlarmStatusReader(read, (s) => shown.push(s));
    reader.setConnection(A);
    reader.setConnection(null);
    const done = reader.read();
    reads[0].resolve({
      mirror: {
        connectionId: null,
        state: "not_configured",
        hasMirror: false,
        current: false,
      },
      connectionId: null,
    });
    await done;
    expect(shown.at(-1)?.status?.mirror.state).toBe("not_configured");
  });
});
