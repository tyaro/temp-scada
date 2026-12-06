import { describe, expect, it } from "vitest";
import {
  createServerHost,
  createServerSettingsHost,
  expiryText,
  needsRegistration,
  operationErrorText,
  registrationIssue,
  SERVER_STATUS_CHANGED_EVENT,
  sortTerminals,
  terminalStateText,
  type TerminalInfo,
  draftOf,
  serverBadge,
  serverReasonText,
  settingErrorText,
  settingFromDraft,
  targetName,
  uptimeText,
  type TerminalServerStatus,
} from "./server-status";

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
    ).toEqual({ mode: "shared", url: "https://a", serviceId: SERVICE_ID });
    expect(draftOf({ setting: { mode: "local" } }).mode).toBe("local");
    // Unreadable: no mode until the user chooses one (#484 owner).
    expect(
      draftOf({ error: { code: "setting_missing", message: "m" } }),
    ).toEqual({ mode: null, url: "", serviceId: "" });
  });

  it("builds the setting and refuses blanks and a malformed serviceId", () => {
    expect(
      settingFromDraft({ mode: null, url: "", serviceId: "" }),
    ).toHaveProperty("issue");
    expect(
      settingFromDraft({ mode: "local", url: "x", serviceId: "y" }),
    ).toEqual({ setting: { mode: "local" } });
    expect(
      settingFromDraft({
        mode: "shared",
        url: " https://a:8740 ",
        serviceId: SERVICE_ID.toUpperCase(),
      }),
    ).toEqual({
      setting: { mode: "shared", url: "https://a:8740", serviceId: SERVICE_ID },
    });
    expect(
      settingFromDraft({ mode: "shared", url: "", serviceId: SERVICE_ID }),
    ).toHaveProperty("issue");
    expect(
      settingFromDraft({ mode: "shared", url: "https://a", serviceId: "x" }),
    ).toHaveProperty("issue");
  });

  it("words the host's errors", () => {
    expect(
      settingErrorText({ code: "invalid_setting", message: "m" }),
    ).toContain("http://");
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
    await host.set({ mode: "local" });
    expect(calls).toEqual([
      ["server_connection_set", { setting: { mode: "local" } }],
    ]);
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
      return (command === "server_register" ? { terminalId: "t" } : null) as T;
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
    const editor = createServerSettingsHost(invoke);
    expect(await editor.register("ABCD", "B")).toEqual({ terminalId: "t" });
    await editor.issueCode();
    await editor.revoke("id-1");
    expect(calls).toEqual([
      ["server_terminals", undefined],
      ["server_register", { code: "ABCD", name: "B" }],
      ["server_enrollment_code_issue", undefined],
      ["server_terminal_revoke", { id: "id-1" }],
    ]);
  });

  it("offers registration only to a shared terminal without a usable key", () => {
    const shared = (reason: string) =>
      ({ mode: "shared", state: "disconnected", reason }) as const;
    expect(needsRegistration(shared("not_registered"))).toBe(true);
    expect(needsRegistration(shared("unknown_terminal"))).toBe(true);
    expect(needsRegistration(shared("unreachable"))).toBe(false);
    expect(needsRegistration({ mode: "local", state: "embedded" })).toBe(false);
    expect(needsRegistration(null)).toBe(false);
  });

  it("checks the code and the name before sending", () => {
    expect(registrationIssue(" ", "B")).toContain("符号");
    expect(registrationIssue("ABCD", "  ")).toContain("名前");
    expect(registrationIssue("ABCD", "x".repeat(65))).toContain("64");
    expect(registrationIssue("ABCD", "端".repeat(64))).toBeNull();
  });

  it("does not claim a timed-out registration failed (#486 owner)", () => {
    const at = new Date(2026, 11, 7, 9, 5).getTime();
    const text = operationErrorText(
      "register",
      { code: "unreachable", message: "timed out" },
      { name: "B 端末", atMs: at },
    );
    expect(text).toContain("登録が済み");
    expect(text).toContain("登録した端末");
    // An unknown outcome never grounds a revocation on what this window shows
    // (#487 owner): name and time are only a reference.
    expect(text).toContain("失効させずに、新しい符号で登録");
    expect(text).toContain("「B 端末」");
    expect(text).toContain("2026-12-07 09:05");
    expect(text).toContain("それだけで失効させないでください");
    expect(text).not.toContain("残った登録と見られます");
    // A key that could not be kept names the terminal to revoke.
    expect(
      operationErrorText("register", {
        code: "storage_failed",
        message: "x",
        terminalId: "0190a0b0-0000-7000-8000-0000000000bb",
      }),
    ).toContain("端末の id 0190a0b0-0000-7000-8000-0000000000bb");
    expect(
      operationErrorText("register", { code: "storage_failed", message: "x" }),
    ).toContain("断定できないときは失効させず");
    expect(
      operationErrorText("register", {
        code: "already_registered",
        terminalId: "t-1",
      }),
    ).toContain("先に server の端末でこの端末を失効");
    expect(operationErrorText("list", { code: "unreachable" })).not.toContain(
      "登録が済み",
    );
    expect(
      operationErrorText("register", { code: "enrollment_refused" }),
    ).toContain("新しい符号");
    expect(operationErrorText("issue", "editorOnly")).toContain("Editor");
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

  it("words when a code expires", () => {
    const at = new Date(2026, 11, 7, 13, 55).getTime();
    expect(expiryText(at, 600)).toBe("14:05 まで（10 分）");
  });
});
