import { describe, expect, it } from "vitest";
import {
  createFirewallHost,
  firewallPortText,
  firewallRemoveGuard,
  firewallProfilesText,
  firewallRemoteText,
  firewallRulesFor,
  firewallRuleTitle,
  firewallRuleWarnings,
  firewallStatusText,
  type FirewallInfo,
  type FirewallRuleInfo,
} from "./firewall";
import { createServerSettingsHost } from "./server-status";

const EXE = "C:\\Program Files\\Banto SCADA\\banto-scada.exe";

const rule = (over: Partial<FirewallRuleInfo> = {}): FirewallRuleInfo => ({
  kind: "lanTcp",
  name: "dev.tyaro.banto-scada.lan.tcp.program",
  group: "dev.tyaro.banto-scada",
  displayName: "dev.tyaro.banto-scada LAN (TCP-In, program)",
  direction: "Inbound",
  action: "Allow",
  protocol: "TCP",
  localPort: null,
  profiles: ["Private", "Domain"],
  remoteAddress: "LocalSubnet",
  program: EXE,
  addCommand: "$n = '…'; New-NetFirewallRule …",
  removeCommand: "Get-NetFirewallRule … | Remove-NetFirewallRule",
  ...over,
});

const mdns = rule({
  kind: "mdns",
  name: "dev.tyaro.banto-scada.lan.udp.mdns",
  protocol: "UDP",
  localPort: 5353,
});

const info: FirewallInfo = {
  windows: true,
  identifier: "dev.tyaro.banto-scada",
  executablePath: EXE,
  rules: [rule(), mdns],
};

describe("firewall host", () => {
  it("calls the two read-only commands", async () => {
    const calls: string[] = [];
    const invoke = async <T>(command: string) => {
      calls.push(command);
      return (command === "server_firewall_info" ? info : []) as T;
    };
    const host = createFirewallHost(invoke);
    await host.info();
    await host.status();
    expect(calls).toEqual(["server_firewall_info", "server_firewall_status"]);
    expect(createServerSettingsHost(invoke).firewall).toBeDefined();
  });
});

describe("firewall rules for a terminal", () => {
  it("gives the server both rules and a shared terminal mDNS only", () => {
    expect(firewallRulesFor(info, "server").map((r) => r.kind)).toEqual([
      "lanTcp",
      "mdns",
    ]);
    expect(firewallRulesFor(info, "terminal").map((r) => r.kind)).toEqual([
      "mdns",
    ]);
  });
});

describe("firewall rule values", () => {
  it("names the rule and its values", () => {
    expect(firewallRuleTitle("lanTcp")).toBe("server の LAN の待ち受け（TCP）");
    expect(firewallRuleTitle("mdns")).toBe("mDNS の広告と探索（UDP 5353）");
    expect(firewallPortText(rule())).toBe(
      "指定しない（この実行ファイルが待ち受ける全てのポート）",
    );
    expect(firewallPortText(mdns)).toBe("5353");
    expect(firewallProfilesText(rule())).toBe(
      "プライベート・ドメイン（パブリックは含めない）",
    );
    expect(firewallRemoteText(rule())).toBe("ローカル サブネット");
  });

  it("always says a program rule allows every port it listens on", () => {
    expect(firewallRuleWarnings(rule())[0]).toBe(
      "この実行ファイルが待ち受ける全ての TCP ポートを、プライベート・ドメインの網から許可します。",
    );
    // The mDNS rule names its port: only the LocalSubnet note.
    expect(firewallRuleWarnings(mdns)).toHaveLength(1);
    expect(firewallRuleWarnings(mdns)[0]).toContain("ローカル サブネット");
  });
});

describe("firewall remove guard", () => {
  const base = { kind: "mdns" as const, name: mdns.name };

  it("allows the remove command only for a rule read as ours", () => {
    expect(firewallRemoveGuard({ ...base, state: "present" }, false)).toEqual({
      allowed: true,
      reason: null,
    });
  });

  it.each([
    [{ ...base, state: "missing" as const }, false, "削除は要りません"],
    [
      { ...base, state: "conflict" as const, mismatches: ["program" as const] },
      false,
      "「競合の解消」",
    ],
    [
      { ...base, state: "unknown" as const, reason: "timeout" as const },
      false,
      "確かめられないため",
    ],
    [null, false, "確かめています"],
    [{ ...base, state: "present" as const }, true, "読めていない"],
  ])("refuses with a reason (%#)", (status, failed, reason) => {
    const guard = firewallRemoveGuard(status, failed);
    expect(guard.allowed).toBe(false);
    expect(guard.reason).toContain(reason);
  });
});

describe("firewall status text", () => {
  const base = { kind: "mdns" as const, name: mdns.name };

  it("tells missing, present, conflict and unknown apart", () => {
    expect(firewallStatusText(null)).toBe("確かめています…");
    expect(firewallStatusText({ ...base, state: "missing" })).toBe(
      "規則がありません。",
    );
    const present = firewallStatusText({ ...base, state: "present" });
    expect(present).toContain("規則があります");
    // Having the rule is never "reachable" (ADR-0021 decision 11).
    expect(present).not.toMatch(/つなが|届きます/);
    expect(present).toContain("別の PC から届くかは別に確かめてください");
    expect(
      firewallStatusText({
        ...base,
        state: "conflict",
        mismatches: ["program", "profile"],
      }),
    ).toBe(
      "同じ名前の違う規則があります（違う項目: プログラム・網の種類）。このアプリの規則とみなしません。管理者が中身を確かめてください。",
    );
    // The scope an administrator narrowed (listening address, port, service...).
    expect(
      firewallStatusText({
        ...base,
        state: "conflict",
        mismatches: ["localAddress", "remotePort", "interfaceType", "service"],
      }),
    ).toBe(
      "同じ名前の違う規則があります（違う項目: 待ち受けのアドレス・接続元ポート・インターフェイスの種類・サービス）。このアプリの規則とみなしません。管理者が中身を確かめてください。",
    );
    expect(
      firewallStatusText({ ...base, state: "unknown", reason: "timeout" }),
    ).toBe("確かめられません（時間内に読めません）。");
    expect(
      firewallStatusText({ ...base, state: "unknown", reason: "queryFailed" }),
    ).not.toContain("ありません。");
  });
});
