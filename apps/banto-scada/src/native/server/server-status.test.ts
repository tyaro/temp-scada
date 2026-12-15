import { describe, expect, it } from "vitest";
import {
  relayOutcomeText,
  relayValueText,
  writerText,
  type RelayRecord,
  createServerHost,
  createServerSettingsHost,
  createPairingHost,
  formatPairingNumber,
  shortId,
  operationErrorText,
  revokeCheckedText,
  revokeOutcomeUnknown,
  PAIR_FIRST_TEXT,
  PAIR_FOR_TLS_TEXT,
  KEEP_TLS_TEXT,
  SERVER_STATUS_CHANGED_EVENT,
  sortTerminals,
  terminalStateText,
  type TerminalInfo,
  draftOf,
  draftReadFrom,
  savedSettingChanged,
  terminalOf,
  serverBadge,
  serverReasonText,
  hubLinkText,
  settingErrorText,
  settingFromDraft,
  targetName,
  uptimeText,
  browserCaErrorText,
  browserCaExportIssueText,
  browserCaExpiryText,
  browserNameIssueText,
  isAllInterfaces,
  lanConnectUrl,
  lanCertificateUnreadable,
  lanErrorText,
  lanListenIssueText,
  LAN_NOT_LISTENING,
  LAN_CERTIFICATE_UNREADABLE,
  LAN_SETTING_UNREADABLE,
  isBindAddressUrl,
  lanFromDraft,
  lanAdvertiseText,
  lanGuideText,
  lanOutcome,
  lanOutcomeText,
  wantsFingerprint,
  type ConnectionDraft,
  type LanStatus,
  type TerminalServerStatus,
} from "./server-status";

const FINGERPRINT = Array.from({ length: 32 }, (_, i) =>
  (i * 7 + 10).toString(16).padStart(2, "0").toUpperCase(),
).join(":");

const SERVICE_ID = "0190a0b0-0000-7000-8000-000000000001";

const embedded: TerminalServerStatus = {
  mode: "local",
  state: "embedded",
  server: {
    serviceId: SERVICE_ID,
    instanceId: "0190a0b0-0000-7000-8000-000000000002",
    version: "0.37.0",
    uptimeMs: 1000,
    phase: "commissioning",
    listen: [],
  },
};

describe("serverBadge", () => {
  it("names the three states of the design and the unknown ones", () => {
    expect(serverBadge(embedded, false)).toEqual({
      label: "server: この端末",
      variant: "success",
    });
    expect(
      serverBadge(
        {
          mode: "shared",
          state: "connected",
          target: { url: "https://scada-a.local:8740", serviceId: SERVICE_ID },
        },
        false,
      ).label,
    ).toBe("server: 接続中（scada-a.local:8740）");
    expect(
      serverBadge({ mode: "shared", state: "disconnected" }, false),
    ).toEqual({ label: "server: 未接続", variant: "danger" });
    // A wrong certificate does not heal by reconnecting (S9b-4b2).
    expect(
      serverBadge(
        {
          mode: "shared",
          state: "disconnected",
          reason: "certificate_mismatch",
        },
        false,
      ),
    ).toEqual({ label: "server: 証明書が違う", variant: "danger" });
    expect(serverBadge({ state: "failed" }, false).label).toBe(
      "server: 起動できない",
    );
    expect(serverBadge(null, false).label).toBe("server: 確認中");
    expect(serverBadge(embedded, true)).toEqual({
      label: "server: 状態不明",
      variant: "warning",
    });
  });

  it("keeps a URL it cannot read as the name", () => {
    expect(targetName("not a url")).toBe("not a url");
    expect(targetName(undefined)).toBe("不明");
  });
});

describe("serverReasonText", () => {
  it("explains why the server is not available, and nothing when it is", () => {
    expect(serverReasonText(embedded)).toBeNull();
    expect(
      serverReasonText({ state: "disconnected", reason: "setting_missing" }),
    ).toContain("設定し直す");
    expect(
      serverReasonText({ state: "failed", reason: "already_running" }),
    ).toContain("別に動いています");
    expect(
      serverReasonText({
        state: "disconnected",
        reason: "certificate_mismatch",
      }),
    ).toBe(
      "接続先の証明書が違います（何も送っていません）。server の証明書が替わったときは、Editor の「server」の窓の「承認で登録する」で登録をやり直してください。",
    );
    // 段階 3 A5: registration is asked for by a pairing, never by a code.
    for (const reason of ["not_registered", "unknown_terminal"]) {
      const text = serverReasonText({
        mode: "shared",
        state: "disconnected",
        reason,
      });
      expect(text).toContain("承認で登録する");
      expect(text).not.toContain("符号");
    }
    expect(serverReasonText({ state: "failed", reason: "odd" })).toBe(
      "server を使えません（odd）。",
    );
  });
});

describe("the connection setting form", () => {
  it("starts from the stored setting, with no mode when it cannot be read", () => {
    expect(
      draftOf({
        setting: { mode: "shared", url: "https://a", serviceId: SERVICE_ID },
      }),
    ).toEqual({
      mode: "shared",
      url: "https://a",
      serviceId: SERVICE_ID,
      certificateFingerprint: "",
    });
    expect(
      draftOf({
        setting: {
          mode: "shared",
          url: "https://192.168.0.10:8740",
          serviceId: SERVICE_ID,
          certificateFingerprint: FINGERPRINT,
        },
      }).certificateFingerprint,
    ).toBe(FINGERPRINT);
    expect(draftOf({ setting: { mode: "local" } }).mode).toBe("local");
    // Unreadable: no mode until the user chooses one (#484 owner).
    expect(
      draftOf({ error: { code: "setting_missing", message: "m" } }),
    ).toEqual({
      mode: null,
      url: "",
      serviceId: "",
      certificateFingerprint: "",
    });
  });

  it("builds the setting from the stored serviceId and fingerprint, changing the URL only (段階 3 A5)", () => {
    const draft = (d: Partial<ConnectionDraft>): ConnectionDraft => ({
      mode: "shared",
      url: "",
      serviceId: SERVICE_ID,
      certificateFingerprint: "",
      ...d,
    });
    expect(settingFromDraft(draft({ mode: null }))).toHaveProperty("issue");
    expect(
      settingFromDraft(draft({ mode: "local", url: "x", serviceId: "y" })),
    ).toEqual({ setting: { mode: "local" } });
    // The stored pair is kept as it was received; the URL may change.
    expect(
      settingFromDraft(
        draft({
          url: " https://192.168.0.11:8740 ",
          serviceId: SERVICE_ID.toUpperCase(),
          certificateFingerprint: FINGERPRINT,
        }),
      ),
    ).toEqual({
      setting: {
        mode: "shared",
        url: "https://192.168.0.11:8740",
        serviceId: SERVICE_ID,
        certificateFingerprint: FINGERPRINT,
      },
    });
    expect(settingFromDraft(draft({ url: "" }))).toHaveProperty("issue");
    // No stored shared setting (nothing registered): no manual save, the
    // pairing is asked for.
    expect(
      settingFromDraft(
        draft({ url: "https://192.0.2.10:8740", serviceId: "" }),
      ),
    ).toEqual({ issue: PAIR_FIRST_TEXT });
  });

  it("needs a pairing for an https server without a stored fingerprint (段階 3 A5)", () => {
    const base: ConnectionDraft = {
      mode: "shared",
      url: "https://192.168.0.10:8740",
      serviceId: SERVICE_ID,
      certificateFingerprint: "",
    };
    expect(settingFromDraft(base)).toEqual({ issue: PAIR_FOR_TLS_TEXT });
    // Plain http (this computer only) neither needs nor sends one.
    expect(wantsFingerprint("http://127.0.0.1:8731")).toBe(false);
    expect(wantsFingerprint("HTTP://127.0.0.1")).toBe(false);
    expect(wantsFingerprint("")).toBe(true);
    expect(settingFromDraft({ ...base, url: "http://127.0.0.1:8731" })).toEqual(
      {
        setting: {
          mode: "shared",
          url: "http://127.0.0.1:8731",
          serviceId: SERVICE_ID,
        },
      },
    );
  });

  it("keeps an https registration's fingerprint: no save to http:// (#533 owner)", () => {
    const stored = {
      mode: "shared",
      url: "https://192.0.2.10:8740",
      serviceId: SERVICE_ID,
      certificateFingerprint: FINGERPRINT,
      terminalId: "0190a0b0-0000-7000-8000-0000000000aa",
    } as const;
    const draft = draftOf({ setting: stored });
    // The address or port of the same scheme may change; the fingerprint stays.
    expect(
      settingFromDraft({ ...draft, url: "https://192.0.2.11:8741" }),
    ).toEqual({ setting: { ...stored, url: "https://192.0.2.11:8741" } });
    // To plain http the fingerprint would be lost for good: refused, the
    // stored setting is left as it is.
    expect(
      settingFromDraft({ ...draft, url: "http://127.0.0.1:8731" }),
    ).toEqual({ issue: KEEP_TLS_TEXT });
  });

  it("words the host's errors", () => {
    expect(
      settingErrorText({ code: "invalid_setting", message: "m" }),
    ).toContain("https://<IP アドレス>");
    expect(settingErrorText("editorOnly")).toContain("Editor");
    expect(settingErrorText({ code: "x" })).toContain("（x）");
  });

  it("sends the setting under the argument name of the command", async () => {
    const calls: unknown[] = [];
    const host = createServerSettingsHost(
      async <T>(command: string, args?: Record<string, unknown>) => {
        calls.push([command, args]);
        return undefined as T;
      },
    );
    await host.set({ mode: "local" }, null);
    await host.set({ mode: "local" }, "0190a0b0-0000-7000-8000-0000000000aa");
    const lan = { enabled: true, address: "0.0.0.0", port: 8740 };
    await host.setLan(lan);
    await host.regenerateCertificate();
    await host.exportBrowserCa?.();
    await host.regenerateBrowserCa?.();
    expect(calls).toEqual([
      [
        "server_connection_set",
        { setting: { mode: "local" }, expectedTerminalId: null },
      ],
      [
        "server_connection_set",
        {
          setting: { mode: "local" },
          expectedTerminalId: "0190a0b0-0000-7000-8000-0000000000aa",
        },
      ],
      ["server_lan_set", { setting: lan }],
      ["server_lan_certificate_regenerate", undefined],
      ["server_browser_ca_export", undefined],
      ["server_browser_ca_regenerate", undefined],
    ]);
  });
});

describe("the browsers' entry (設計 §6)", () => {
  const lan: LanStatus = {
    enabled: true,
    address: "0.0.0.0",
    port: 8740,
    url: "https://0.0.0.0:8740",
    browser: { url: "https://scada-0a1b2c3d.local:8740/browser" },
  };

  it("warns while the name is not known to be advertised", () => {
    expect(
      browserNameIssueText({
        ...lan,
        advertise: { state: "advertising", interfaces: 1 },
      }),
    ).toBeNull();
    for (const state of ["public_only", "unconfirmed", "failed"] as const)
      expect(browserNameIssueText({ ...lan, advertise: { state } })).toContain(
        "開けないことがあります",
      );
    expect(browserNameIssueText({ ...lan, browser: undefined })).toBeNull();
  });

  it("tells the CA's expiry ahead of time", () => {
    const now = Date.UTC(2026, 11, 16);
    const inDays = (days: number) => now / 1000 + days * 86400;
    expect(browserCaExpiryText(undefined, now)).toBeNull();
    expect(browserCaExpiryText(inDays(3650), now)?.soon).toBe(false);
    expect(browserCaExpiryText(inDays(100), now)?.text).toContain("近づいて");
    expect(browserCaExpiryText(inDays(-1), now)?.text).toContain("期限切れ");
  });

  it("says what failed without blaming the other terminals", () => {
    expect(browserCaErrorText("export", { code: "storage_failed" })).toContain(
      "server の置き場",
    );
    expect(
      browserCaExportIssueText({ status: "write_failed", message: "denied" }),
    ).toContain("選んだ保存先");
    expect(browserCaExportIssueText({ status: "changed" })).toContain(
      "保存していません",
    );
    expect(browserCaExportIssueText({ status: "cancelled" })).toBeNull();
    expect(
      browserCaErrorText("regenerate", { code: "auth_unavailable" }),
    ).toContain("運用のフェーズ");
  });
});

describe("the pairing (段階 3 A2)", () => {
  it("calls the four commands with their argument names", async () => {
    const calls: unknown[] = [];
    const view = {
      attempt: 7,
      phase: "comparing",
      number: "012345",
      serverName: "server-1",
      serviceShort: "00000001",
      serverState: "awaiting_approval",
      secondsLeft: 120,
    };
    const pairing = createPairingHost(
      async <T>(command: string, args?: Record<string, unknown>) => {
        calls.push([command, args]);
        return (
          command === "server_pairing_state" ? { pairing: view } : view
        ) as T;
      },
    );
    expect(await pairing.start("https://192.168.0.10:8740", "B")).toEqual(view);
    expect(await pairing.state()).toEqual({ pairing: view });
    expect(await pairing.confirm(view.attempt)).toEqual(view);
    await pairing.cancel(view.attempt);
    expect(calls).toEqual([
      ["server_pairing_start", { url: "https://192.168.0.10:8740", name: "B" }],
      ["server_pairing_state", undefined],
      ["server_pairing_confirm", { attempt: 7 }],
      ["server_pairing_cancel", { attempt: 7 }],
    ]);
    expect(
      createServerSettingsHost(async <T>() => null as T).pairing,
    ).toBeDefined();
  });

  it("shows the number in two groups and ids by their last 8 digits", () => {
    expect(formatPairingNumber("012345")).toBe("012 345");
    expect(formatPairingNumber("12")).toBe("12");
    expect(shortId(SERVICE_ID)).toBe(SERVICE_ID.slice(-8));
  });

  it("keeps the terminalId of a paired setting when it is stored again", () => {
    const paired = {
      mode: "shared",
      url: "http://127.0.0.1:8731",
      serviceId: SERVICE_ID,
      terminalId: "0190a0b0-0000-7000-8000-0000000000aa",
    } as const;
    const draft = draftOf({ setting: paired });
    expect(draft.terminal?.terminalId).toBe(paired.terminalId);
    expect(settingFromDraft(draft)).toEqual({ setting: paired });
    // The same server typed in capitals is still the same registration.
    expect(
      settingFromDraft({ ...draft, serviceId: SERVICE_ID.toUpperCase() }),
    ).toEqual({ setting: paired });
  });

  it("drops the terminalId when the setting is pointed at another server", () => {
    const paired = {
      mode: "shared",
      url: "http://127.0.0.1:8731",
      serviceId: SERVICE_ID,
      terminalId: "0190a0b0-0000-7000-8000-0000000000aa",
    } as const;
    const other = "0190a0b0-0000-7000-8000-0000000000cc";
    const moved = settingFromDraft({
      ...draftOf({ setting: paired }),
      serviceId: other,
    });
    expect(moved).toEqual({
      setting: { mode: "shared", url: paired.url, serviceId: other },
    });
    // The draft still names what it was read from (the host compares it).
    expect(
      draftReadFrom({ ...draftOf({ setting: paired }), mode: "local" }),
    ).toBe(paired.terminalId);
  });

  it("names the stored setting a draft was read from (#532 Codex)", () => {
    const paired = {
      mode: "shared",
      url: "http://127.0.0.1:8731",
      serviceId: SERVICE_ID,
      terminalId: "0190a0b0-0000-7000-8000-0000000000aa",
    } as const;
    expect(draftReadFrom(draftOf({ setting: paired }))).toBe(paired.terminalId);
    const { terminalId: _, ...unpaired } = paired;
    expect(draftReadFrom(draftOf({ setting: unpaired }))).toBeNull();
    expect(draftReadFrom(draftOf({ setting: { mode: "local" } }))).toBeNull();
    expect(
      draftReadFrom(
        draftOf({ error: { code: "setting_corrupt", message: "m" } }),
      ),
    ).toBeNull();
    expect(terminalOf(paired)).toEqual({
      serviceId: SERVICE_ID,
      terminalId: paired.terminalId,
    });
    expect(terminalOf({ mode: "local" })).toBeUndefined();
    const refused = { code: "saved_setting_changed", message: "m" };
    expect(savedSettingChanged(refused)).toBe(true);
    expect(savedSettingChanged({ code: "storage_failed" })).toBe(false);
    expect(settingErrorText(refused)).toBe(
      "接続の設定が別の操作（承認の登録）で変わったため、保存しませんでした。保存した設定を読み直してから、入れ直して保存してください。",
    );
  });
});

it("words the uptime", () => {
  expect(uptimeText(30_000)).toBe("1 分未満");
  expect(uptimeText(5 * 60_000)).toBe("5 分");
  expect(uptimeText(62 * 60_000)).toBe("1 時間 2 分");
  expect(uptimeText(26 * 3_600_000)).toBe("1 日 2 時間");
});

describe("the terminals of the server (S9b-3b2)", () => {
  it("calls the host's commands and listens for its changes", async () => {
    const calls: [string, unknown][] = [];
    const invoke = async <T>(command: string, args?: unknown) => {
      calls.push([command, args]);
      return null as T;
    };
    const heard: string[] = [];
    const host = createServerHost(invoke, async (event, handler) => {
      heard.push(event);
      handler();
      return () => {};
    });
    let changed = 0;
    await host.onChange(() => (changed += 1));
    expect(heard).toEqual([SERVER_STATUS_CHANGED_EVENT]);
    expect(changed).toBe(1);
    await host.terminals();
    await host.relayRecords(100);
    const editor = createServerSettingsHost(invoke);
    await editor.revoke("id-1");
    expect(calls).toEqual([
      ["server_terminals", undefined],
      ["server_relay_records", { limit: 100 }],
      ["server_terminal_revoke", { id: "id-1" }],
    ]);
    // 段階 3 A5: no command of the enrollment code is offered.
    expect(editor).not.toHaveProperty("register");
    expect(editor).not.toHaveProperty("issueCode");
  });

  it("words the errors of the list and the revocation", () => {
    expect(operationErrorText("list", { code: "unreachable" })).toBe(
      "server に届きませんでした。",
    );
    expect(operationErrorText("list", { code: "not_embedded" })).toContain(
      "server の端末で行います",
    );
    expect(operationErrorText("revoke", "editorOnly")).toContain("Editor");
    expect(
      operationErrorText("list", { code: "storage_failed", message: "x" }),
    ).toBe("server の置き場を読み書きできませんでした。");
  });

  it("a revocation that could not store the list says the terminal stays valid (#530 owner)", () => {
    const text = operationErrorText("revoke", {
      code: "storage_failed",
      message: "x",
    });
    expect(text).toContain("失効できませんでした。端末は有効のままです");
    expect(text).toContain("書込み権限・空き容量");
    expect(text).toContain("失効させ直して");
    expect(revokeOutcomeUnknown({ code: "storage_failed" })).toBe(false);
  });

  it("a revocation whose answer is unknown is checked against the list, not asserted (#530 owner)", () => {
    for (const known of [
      "unknown_terminal",
      "not_embedded",
      "server_stopped",
      "editorOnly",
    ])
      expect(revokeOutcomeUnknown({ code: known }), known).toBe(false);
    expect(revokeOutcomeUnknown({ code: "unreachable" })).toBe(true);
    expect(revokeOutcomeUnknown("IPC connection lost")).toBe(true);
    expect(revokeOutcomeUnknown(new Error("x"))).toBe(true);
    expect(revokeOutcomeUnknown({ code: "from_the_future" })).toBe(true);

    const row = (revokedAtMs: number | null) => ({
      id: "t-b",
      name: "B 端末",
      registeredAtMs: 0,
      revokedAtMs,
      connections: 0,
    });
    const active = revokeCheckedText("B 端末", "t-b", [row(null)]);
    expect(active).toContain("答えを確かめられませんでした");
    expect(active).toContain("まだ有効で、失効は効いていません");
    const revoked = revokeCheckedText("B 端末", "t-b", [row(Date.now())]);
    expect(revoked).toContain("失効済みです");
    expect(revoked).not.toContain("有効");
    for (const text of [
      revokeCheckedText("B 端末", "t-b", null),
      revokeCheckedText("B 端末", "t-b", []),
    ]) {
      expect(text).toContain("失効が効いたかは分かりません");
      // 成否が分からないまま、もう一度の失効を促さない。
      expect(text).not.toMatch(/失効させ(直|て)/);
    }
  });

  it("lists connected, then idle, then revoked terminals", () => {
    const t = (
      id: string,
      registeredAtMs: number,
      connections: number,
      revokedAtMs?: number,
    ): TerminalInfo => ({
      id,
      name: id,
      registeredAtMs,
      connections,
      revokedAtMs,
    });
    const sorted = sortTerminals([
      t("revoked", 1, 0, 9),
      t("idle-late", 5, 0),
      t("idle", 2, 0),
      t("connected", 8, 1),
    ]);
    expect(sorted.map((x) => x.id)).toEqual([
      "connected",
      "idle",
      "idle-late",
      "revoked",
    ]);
    expect(terminalStateText(t("a", 1, 2))).toBe("接続中（2 本）");
    expect(terminalStateText(t("a", 1, 1))).toBe("接続中");
    expect(terminalStateText(t("a", 1, 0))).toBe("未接続");
    expect(terminalStateText(t("a", 1, 0, Date.UTC(2026, 0, 1)))).toMatch(
      /^失効（2026-01-0[12] \d\d:\d\d）$/,
    );
  });
});

describe("the LAN listener of the server terminal (S9b-4b2)", () => {
  const lan = (l: Partial<LanStatus>): LanStatus => ({
    enabled: true,
    address: "0.0.0.0",
    port: 8740,
    url: "https://0.0.0.0:8740",
    certificateFingerprint: FINGERPRINT,
    ...l,
  });

  it("checks the address and the port before sending", () => {
    expect(
      lanFromDraft({ enabled: true, address: " 0.0.0.0 ", port: "8740" }),
    ).toEqual({ setting: { enabled: true, address: "0.0.0.0", port: 8740 } });
    expect(
      lanFromDraft({ enabled: false, address: "fe80::1", port: "9000" }),
    ).toEqual({ setting: { enabled: false, address: "fe80::1", port: 9000 } });
    for (const address of ["scada-a", "192.168.0.256", "", "1.2.3"])
      expect(lanFromDraft({ enabled: true, address, port: "8740" })).toEqual({
        issue: expect.stringContaining("アドレス"),
      });
    for (const port of ["0", "65536", "87a", ""])
      expect(lanFromDraft({ enabled: true, address: "0.0.0.0", port })).toEqual(
        { issue: expect.stringContaining("ポート") },
      );
  });

  it("words the mDNS advertisement in its states (段階 2 D1)", () => {
    expect(lanAdvertiseText(lan({}))).toBeNull();
    expect(
      lanAdvertiseText(
        lan({ advertise: { state: "advertising", interfaces: 2 } }),
      ),
    ).toBe(
      "広告中（この PC から少なくとも 1 つの口で送信を確認。選んだ口: 2。プライベート・ドメインの網だけ。別の PC から見えるかは確かめていません）",
    );
    const publicOnly = lanAdvertiseText(
      lan({ advertise: { state: "public_only" } }),
    );
    expect(publicOnly).toContain("パブリックだけです");
    expect(publicOnly).toContain("別の端末からは見つかりません");
    expect(
      lanAdvertiseText(lan({ advertise: { state: "unknown_network" } })),
    ).toContain("網の種類が分かりません");
    expect(
      lanAdvertiseText(
        lan({
          enabled: false,
          url: undefined,
          advertise: { state: "not_listening" },
        }),
      ),
    ).toBe("広告していません（LAN の待ち受けが無効）");
    expect(
      lanAdvertiseText(
        lan({ url: undefined, advertise: { state: "not_listening" } }),
      ),
    ).toBe("広告していません（LAN で待ち受けていません）");
    expect(
      lanAdvertiseText(
        lan({ advertise: { state: "failed", message: "port 5353" } }),
      ),
    ).toContain("mDNS を始められないか、誤り・停止がありました");
  });

  it("does not call a registration without a confirmed send advertising (#523 オーナー)", () => {
    const announcing = lanAdvertiseText(
      lan({ advertise: { state: "announcing", interfaces: 1 } }),
    );
    expect(announcing).toBe(
      "広告を始めています（送信を確かめています。選んだ口: 1）",
    );
    expect(announcing).not.toContain("広告中");
    const unconfirmed = lanAdvertiseText(
      lan({
        advertise: {
          state: "unconfirmed",
          interfaces: 1,
          message: "registering again",
        },
      }),
    );
    expect(unconfirmed).toContain("広告を送れていません");
    expect(unconfirmed).toContain("確かめ直します");
    expect(unconfirmed).not.toContain("広告中");
  });

  it("does not offer the all-interfaces URL as the address to connect to (#497 owner)", () => {
    expect(isAllInterfaces("0.0.0.0")).toBe(true);
    expect(isAllInterfaces("::")).toBe(true);
    expect(isAllInterfaces("192.168.0.10")).toBe(false);
    expect(lanConnectUrl(lan({}))).toBeNull();
    expect(lanGuideText(lan({}))).toContain("https://<IP アドレス>:8740");
    expect(lanGuideText(lan({}))).toContain("接続先ではありません");
    // 段階 3 A5: the other terminal pairs; it types no serviceId nor fingerprint.
    expect(lanGuideText(lan({}))).toContain("承認で登録する");
    expect(lanGuideText(lan({}))).not.toContain("指紋を入れ");
    const specific = lan({
      address: "192.168.0.10",
      url: "https://192.168.0.10:8740",
    });
    expect(lanConnectUrl(specific)).toBe("https://192.168.0.10:8740");
    expect(lanConnectUrl(lan({ url: undefined }))).toBeNull();
  });

  it("tells a saved setting that does not listen from one that was not saved", () => {
    expect(lanOutcome(true, { url: "https://0.0.0.0:8740" })).toBe("listening");
    expect(lanOutcome(false, {})).toBe("stopped");
    expect(
      lanOutcome(true, {
        certificateFingerprint: FINGERPRINT,
        listenError: { code: "listen_failed", message: "in use" },
      }),
    ).toBe("not_listening");
    expect(lanOutcomeText("not_listening")).toContain("設定は保存しましたが");
    expect(lanOutcomeText("stopped")).toContain("止めました");
    // Not saved: nothing changed.
    expect(lanErrorText("set", { code: "storage_failed" })).toContain(
      "LAN の設定は変えていません",
    );
    expect(lanErrorText("set", { code: "auth_unavailable" })).toContain(
      "運用のフェーズ",
    );
    expect(lanErrorText("regenerate", { code: "auth_unavailable" })).toContain(
      "証明書は変えていません",
    );
    expect(lanErrorText("set", { code: "odd" })).toContain("（odd）");
  });

  it("tells an unreadable certificate from a port in use (#498)", () => {
    const base = { enabled: true, address: "0.0.0.0", port: 8740 };
    const broken = {
      ...base,
      listenError: { code: "profile_corrupt", message: "x" },
    };
    expect(lanCertificateUnreadable(broken)).toBe(true);
    expect(
      lanCertificateUnreadable({
        ...base,
        certificateFingerprint: FINGERPRINT,
      }),
    ).toBe(false);
    expect(lanCertificateUnreadable({ ...base, enabled: false })).toBe(false);
    expect(lanListenIssueText(broken)).toContain(
      "証明書のファイルを読めません",
    );
    expect(
      lanListenIssueText({
        ...base,
        certificateFingerprint: FINGERPRINT,
        listenError: { code: "listen_failed", message: "in use" },
      }),
    ).toBe(LAN_NOT_LISTENING);
    // The LAN setting file unreadable: read as disabled, fixed by saving.
    const settingBroken = {
      ...base,
      enabled: false,
      listenError: { code: "profile_corrupt", message: "lan-listen.json" },
    };
    expect(lanCertificateUnreadable(settingBroken)).toBe(false);
    expect(lanListenIssueText(settingBroken)).toBe(LAN_SETTING_UNREADABLE);
    expect(LAN_CERTIFICATE_UNREADABLE).not.toContain("待ち受けます");
    expect(lanErrorText("set", { code: "profile_corrupt" })).toContain(
      "承認で登録し直すまで接続しません",
    );
    expect(
      lanErrorText("regenerate", { code: "storage_failed" }),
    ).not.toContain("証明書のファイルを読めません");
  });

  it("refuses a bind address as a shared URL (#498)", () => {
    for (const url of [
      "https://0.0.0.0:8740",
      "https://[::]:8740",
      "http://0.0.0.0",
    ])
      expect(isBindAddressUrl(url)).toBe(true);
    for (const url of ["https://192.168.0.10:8740", "https://[::1]:8740"])
      expect(isBindAddressUrl(url)).toBe(false);
    const built = settingFromDraft({
      mode: "shared",
      url: "https://0.0.0.0:8740",
      serviceId: "0190a0b0-0000-7000-8000-000000000001",
      certificateFingerprint: FINGERPRINT,
    });
    expect(built).toHaveProperty("issue");
    expect((built as { issue: string }).issue).toContain("実際の IP アドレス");
  });
});

describe("the server's writer and relay record (S9b-5c)", () => {
  it("says whether the server can write, and why not", () => {
    expect(writerText("ready").variant).toBe("success");
    expect(writerText("no_writer").text).toContain("書き用キーが無い");
    // Editor で動く server も適用済みの構成で書く（PR-E1）。古い "editor" は
    // 分からないとして出す。
    expect(writerText("editor" as never).variant).toBe("neutral");
    expect(writerText(undefined).variant).toBe("neutral");
    expect(writerText("unknown").text).toContain("分かりません");
  });
  it("words a relay row's outcome with its reason", () => {
    const row = {
      outcome: "refused",
      reason: "hub_unavailable",
    } as RelayRecord;
    expect(relayOutcomeText(row)).toBe("送らずに拒否（hub_unavailable）");
    expect(
      relayOutcomeText({ ...row, outcome: "uncertain", reason: undefined }),
    ).toBe("結果不明");
    expect(
      relayOutcomeText({ ...row, outcome: "pending", reason: undefined }),
    ).toBe("処理中（まだ送っていない場合あり）");
    expect(
      relayOutcomeText({ ...row, outcome: "uncertain", reason: "interrupted" }),
    ).toBe(
      "結果不明（server の再起動で中断。送り直さない。Hub で値を確かめる）",
    );
    expect(relayValueText(true)).toBe("true");
    expect(relayValueText(1.5)).toBe("1.5");
  });
});

describe("hubLinkText", () => {
  const withHub = (
    status: TerminalServerStatus,
    state: NonNullable<
      NonNullable<TerminalServerStatus["server"]>["hub"]
    >["state"],
  ): TerminalServerStatus => ({
    ...status,
    server: { ...status.server!, hub: { state, hubId: null, generation: 1 } },
  });

  it("says the server cannot reach the Hub, as the second step after the server (§3.3)", () => {
    const status = withHub(embedded, "unreachable");
    expect(hubLinkText(status)).toBe("server から Hub に届きません");
    expect(serverBadge(status, false)).toEqual({
      label: "server: この端末（server から Hub に届きません）",
      variant: "warning",
    });
    const shared = withHub(
      {
        mode: "shared",
        state: "connected",
        target: { url: "https://scada-a.local:8740", serviceId: SERVICE_ID },
        server: embedded.server,
      },
      "unreachable",
    );
    expect(serverBadge(shared, false).label).toBe(
      "server: 接続中（server から Hub に届きません）",
    );
    expect(hubLinkText(withHub(embedded, "key_invalid"))).toBe(
      "Hub が server の読み用キーを受け付けません",
    );
    expect(hubLinkText(withHub(embedded, "unsupported"))).toBe(
      "Hub が書込みに対応していません",
    );
  });

  it("says nothing when connected, not checked yet, or the server itself is out of reach", () => {
    expect(hubLinkText(withHub(embedded, "connected"))).toBeNull();
    expect(hubLinkText(withHub(embedded, "unknown"))).toBeNull();
    expect(hubLinkText(embedded)).toBeNull();
    expect(
      hubLinkText({
        mode: "shared",
        state: "disconnected",
        reason: "unreachable",
      }),
    ).toBeNull();
    expect(serverBadge(withHub(embedded, "connected"), false)).toEqual({
      label: "server: この端末",
      variant: "success",
    });
  });
});
