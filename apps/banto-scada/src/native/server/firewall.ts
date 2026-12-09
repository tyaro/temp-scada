/**
 * 段階 2 D3: Windows の防火壁の許可に要る情報と規則の有無
 * （docs/design/runtime/scada-server-terminal-connection.md §4.5）。Tauri の
 * `server_firewall_info`・`server_firewall_status`（Editor だけ）の形と、画面の文を
 * 決める純関数。
 *
 * アプリは防火壁を変えない。規則の値と管理者の PowerShell（追加・削除）を出して写せる
 * ようにし、規則があるかを読むだけで出す。命令は Rust（`scada_server::firewall`）が
 * 組み立てる（パスは PowerShell の単引用符の文字列に入れ、`'` を重ねる）。手本は
 * Banto v11.1.0 の `apps/admin-template/src/routes/(app)/settings/firewallInfo.ts`・
 * `firewallRuleStatus.ts`。規則があることを「つながる」とは出さない（ADR-0021 決定 11）。
 */

import type { Invoke } from "./server-status";

export type FirewallRuleKind = "lanTcp" | "mdns";

/** 規則と、その追加・削除の命令（Rust の `FirewallRuleInfo`）。 */
export interface FirewallRuleInfo {
  kind: FirewallRuleKind;
  name: string;
  group: string;
  displayName: string;
  direction: string;
  action: string;
  protocol: "TCP" | "UDP";
  /** null はポートを指定しない（全てのポート）。 */
  localPort: number | null;
  profiles: string[];
  remoteAddress: string;
  program: string | null;
  /** 実行ファイルのパスが分からなければ null。 */
  addCommand: string | null;
  removeCommand: string | null;
}

export interface FirewallInfo {
  windows: boolean;
  identifier: string;
  executablePath: string | null;
  rules: FirewallRuleInfo[];
}

export type FirewallField =
  | "group"
  | "enabled"
  | "direction"
  | "action"
  | "protocol"
  | "localPort"
  | "profile"
  | "program"
  | "remoteAddress"
  | "edgeTraversalPolicy"
  | "looseSourceMapping"
  | "localOnlyMapping"
  | "owner"
  | "platform"
  | "remoteDynamicKeywordAddresses"
  | "package"
  | "remotePort"
  | "icmpType"
  | "dynamicTarget"
  | "localAddress"
  | "interfaceType"
  | "interfaceAlias"
  | "service"
  | "authentication"
  | "encryption"
  | "overrideBlockRules"
  | "localUser"
  | "remoteUser"
  | "remoteMachine";

export type FirewallUnknownReason =
  | "notWindows"
  | "invalidIdentifier"
  | "launchFailed"
  | "timeout"
  | "queryFailed"
  | "unreadableOutput";

export type FirewallRuleStatus = { kind: FirewallRuleKind; name: string } & (
  | { state: "missing" }
  | { state: "present" }
  | { state: "conflict"; mismatches: FirewallField[] }
  | { state: "unknown"; reason: FirewallUnknownReason }
);

/** 防火壁の窓口（Editor だけ）。どちらも防火壁を変えない。 */
export interface FirewallHost {
  info(): Promise<FirewallInfo>;
  /** 規則の有無を読む（昇格しない。数秒かかる）。 */
  status(): Promise<FirewallRuleStatus[]>;
}

export function createFirewallHost(invoke: Invoke): FirewallHost {
  return {
    info: () => invoke<FirewallInfo>("server_firewall_info"),
    status: () => invoke<FirewallRuleStatus[]>("server_firewall_status"),
  };
}

/**
 * どの端末に出すか。server の端末は待ち受け（TCP）と mDNS の 2 本、共有の端末は
 * 待ち受けないので mDNS（探索の答えを受ける）の 1 本だけ。
 */
export type FirewallScope = "server" | "terminal";

export function firewallRulesFor(
  info: FirewallInfo,
  scope: FirewallScope,
): FirewallRuleInfo[] {
  return scope === "server"
    ? info.rules
    : info.rules.filter((rule) => rule.kind === "mdns");
}

export function firewallRuleTitle(kind: FirewallRuleKind): string {
  return kind === "lanTcp"
    ? "server の LAN の待ち受け（TCP）"
    : "mDNS の広告と探索（UDP 5353）";
}

/** 規則が要る理由。 */
export function firewallRulePurpose(kind: FirewallRuleKind): string {
  return kind === "lanTcp"
    ? "別の端末が、この server の LAN の HTTPS の待ち受けにつなぐため。"
    : "server が mDNS の問いを受けて答え、端末が探索の答えを受けるため（OS 標準の「mDNS (UDP 受信)」の規則は DNS Client サービスだけが対象で、このアプリには効きません）。";
}

export function firewallPortText(rule: FirewallRuleInfo): string {
  return rule.localPort === null
    ? "指定しない（この実行ファイルが待ち受ける全てのポート）"
    : String(rule.localPort);
}

const PROFILE_NAMES: Record<string, string> = {
  Private: "プライベート",
  Domain: "ドメイン",
  Public: "パブリック",
};

export function firewallProfilesText(rule: FirewallRuleInfo): string {
  return `${rule.profiles.map((p) => PROFILE_NAMES[p] ?? p).join("・")}（パブリックは含めない）`;
}

export function firewallRemoteText(rule: FirewallRuleInfo): string {
  return rule.remoteAddress === "LocalSubnet"
    ? "ローカル サブネット"
    : rule.remoteAddress;
}

/** 必ず出す注意（ADR-0021 決定 1 の代償の表示）。 */
export function firewallRuleWarnings(rule: FirewallRuleInfo): string[] {
  const warnings: string[] = [];
  if (rule.localPort === null)
    warnings.push(
      `この実行ファイルが待ち受ける全ての ${rule.protocol} ポートを、プライベート・ドメインの網から許可します。`,
    );
  warnings.push(
    "接続元の「ローカル サブネット」は、PC に複数のネットワーク アダプターや VPN があると、それぞれのサブネットを含むことがあります。",
  );
  return warnings;
}

const FIELD_NAMES: Record<FirewallField, string> = {
  group: "グループ",
  enabled: "有効",
  direction: "向き",
  action: "動作",
  protocol: "プロトコル",
  localPort: "ポート",
  profile: "網の種類",
  program: "プログラム",
  remoteAddress: "接続元",
  edgeTraversalPolicy: "エッジ トラバーサル",
  looseSourceMapping: "緩いソース マッピング",
  localOnlyMapping: "ローカル限定マッピング",
  owner: "所有者",
  platform: "プラットフォーム",
  remoteDynamicKeywordAddresses: "接続元の動的キーワード",
  package: "パッケージ（アプリ）",
  remotePort: "接続元ポート",
  icmpType: "ICMP の種類",
  dynamicTarget: "動的ターゲット",
  localAddress: "待ち受けのアドレス",
  interfaceType: "インターフェイスの種類",
  interfaceAlias: "インターフェイス",
  service: "サービス",
  authentication: "認証",
  encryption: "暗号化",
  overrideBlockRules: "ブロック規則の上書き",
  localUser: "ローカル ユーザー",
  remoteUser: "接続元ユーザー",
  remoteMachine: "接続元マシン",
};

const REASON_NAMES: Record<FirewallUnknownReason, string> = {
  notWindows: "Windows ではありません",
  invalidIdentifier: "アプリの識別子が使えません",
  launchFailed: "PowerShell を起動できません",
  timeout: "時間内に読めません",
  queryFailed: "防火壁の規則を読めません",
  unreadableOutput: "読んだ答えが分かりません",
};

/** 規則の有無の文。読めないときは「無い」と言わない。 */
export function firewallStatusText(status: FirewallRuleStatus | null): string {
  if (!status) return "確かめています…";
  switch (status.state) {
    case "missing":
      return "規則がありません。";
    case "present":
      return "規則があります（この PC の防火壁の規則を読んだだけです。別の PC から届くかは別に確かめてください）。";
    case "conflict":
      return `同じ名前の違う規則があります（違う項目: ${status.mismatches.map((f) => FIELD_NAMES[f] ?? f).join("・")}）。このアプリの規則とみなしません。管理者が中身を確かめてください。`;
    case "unknown":
      return `確かめられません（${REASON_NAMES[status.reason] ?? status.reason}）。`;
  }
}

/**
 * 削除の命令を出してよいか。命令は実行時にも所有を確かめるが、画面でも「このアプリの規則を
 * 読めた」ときだけ出す。競合・確かめられない・無い・読み取り中は出さず、理由を返す
 * （競合は手順書の「競合の解消」へ誘導する）。
 */
export function firewallRemoveGuard(
  status: FirewallRuleStatus | null,
  statusFailed: boolean,
): { allowed: boolean; reason: string | null } {
  if (statusFailed)
    return {
      allowed: false,
      reason:
        "規則を読めていないため、削除の命令は出しません。確かめ直してください。",
    };
  if (!status)
    return {
      allowed: false,
      reason: "規則を確かめています。しばらくお待ちください。",
    };
  switch (status.state) {
    case "present":
      return { allowed: true, reason: null };
    case "missing":
      return { allowed: false, reason: "規則がないので、削除は要りません。" };
    case "conflict":
      return {
        allowed: false,
        reason:
          "同じ名前の違う規則があるため、削除の命令は出しません（別のインストール先の規則や、管理者が変えた規則を消さないため）。管理者が中身を確かめて手で直します。手順は防火壁の手順書の「競合の解消」を見てください。",
      };
    case "unknown":
      return {
        allowed: false,
        reason:
          "規則を確かめられないため、削除の命令は出しません。確かめ直すか、手順書の「競合の解消」のとおり管理者が中身を確かめてください。",
      };
  }
}
