import { describe, expect, it } from "vitest";
import {
  createServerSettingsHost,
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
