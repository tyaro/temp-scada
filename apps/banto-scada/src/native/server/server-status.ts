/**
 * host 1 の server の状態と接続の設定（docs/design/runtime/scada-server-core.md
 * §3 の 4・6・12、S9b-2b・S9b-3b2）。Tauri の `server_status`・`server_terminals`
 * （両方の窓）と、`server_connection_get`／`server_connection_set`・
 * `server_terminal_revoke`（Editor だけ）の形と、上端の表示・状態の窓の文を決める
 * 純関数。
 *
 * S9b-4b2（§3 の 5・12、§5.1）: server の端末の LAN の待ち受け（`server_status`
 * の `lan`、Editor の `server_lan_set`・`server_lan_certificate_regenerate`）。
 *
 * 段階 3 A5（scada-server-terminal-connection.md §5.4.1 の 2）: 登録の符号の
 * 発行と符号の登録（`server_enrollment_code_issue`・`server_register`）と、接続の
 * 設定の serviceId・証明書の指紋の手入力を外した。共有の端末は承認で登録し、
 * serviceId と指紋は申し込みで受けたものが保存される（設定の画面では読むだけ）。
 *
 * 段階 3 A2（scada-server-terminal-connection.md §5.4.5）: 番号を見比べる登録の
 * 申し込み（`server_pairing_start`・`_state`・`_confirm`・`_cancel`、Editor だけ）
 * の形と呼び出し。画面は A4。webview には番号・server の名前・`serviceId` の
 * 短い形・状態・残りの秒だけが来る（乱数・token・鍵・指紋は来ない）。
 */

import type { DisplayLocale } from "../../lib/localization.svelte";
import * as m from "../../lib/paraglide/messages.js";
import {
  serverSettingsRefusedText,
  type Recovery,
} from "./settings-permission";
import { reasonText, type ServerWriter } from "../../lib/operation";
import {
  createAlarmServerSettingHost,
  type AlarmServerSettingHost,
} from "./alarm-server-setting";
import { createDiscoveryHost, type DiscoveryHost } from "./discovery";
import { createFirewallHost, type FirewallHost } from "./firewall";

import type { PendingPairing } from "./pairing-approval";
import type { ServerFeedListen } from "../../lib/server-alarm-feed";

export type Invoke = <T>(
  command: string,
  args?: Record<string, unknown>,
) => Promise<T>;

export interface ServerStatusResponse {
  serviceId: string;
  instanceId: string;
  version: string;
  uptimeMs: number;
  phase: "commissioning" | "operational";
  listen: string[];
  /** server が今 Hub へ書けるか（S9b-5c）。古い server は送らない。 */
  writer?: ServerWriter;
  /** server と Hub のつながり（Rust の `HubLink`、terminal connection design §3.3）。 */
  hub?: HubLink;
}

/** Rust の `HubLinkState`。知らない値は `unknown`。 */
export type HubLinkState =
  | "connected"
  | "unreachable"
  | "key_invalid"
  | "unsupported"
  | "unidentified"
  | "no_reader"
  | "unknown";

export interface HubLink {
  state: HubLinkState;
  hubId?: string | null;
  generation: number;
}

export type ConnectionMode = "local" | "shared";

/** `server_status` の答え（Rust の `TerminalServerStatus`）。 */
export interface TerminalServerStatus {
  mode?: ConnectionMode | null;
  state: "embedded" | "connected" | "disconnected" | "failed";
  reason?: string;
  message?: string;
  server?: ServerStatusResponse;
  target?: { url: string; serviceId: string };
  /** 共有の端末が server に登録済みのときの端末の id（S9b-3b）。 */
  terminalId?: string;
  /** 埋め込みの server が loopback で待ち受けられなかった理由（S9b-3b）。この端末は使える。 */
  listenError?: { code: string; message: string };
  /** server の端末（埋め込み）だけ: LAN の待ち受け（S9b-4b1）。loopback の `listenError` とは別。 */
  lan?: LanStatus;
}

/** LAN の待ち受けの設定（Rust の `LanListen`）。 */
export interface LanListen {
  enabled: boolean;
  /** この計算機のアドレスか、全インターフェースの `0.0.0.0`（`::`）。 */
  address: string;
  port: number;
}

/** `server_status` の `lan`（Rust の `LanStatus`）。 */
export interface LanStatus extends LanListen {
  /** bind した待ち受けの URL。全インターフェースでは `https://0.0.0.0:8740` のまま。 */
  url?: string;
  /** 有効なときの証明書の指紋（SHA-256、大文字 16 進を `:` で区切った 32 組）。 */
  certificateFingerprint?: string;
  /** 保存したが待ち受けられなかった理由（この端末は使える）。 */
  listenError?: { code: string; message: string };
  /** mDNS の広告（段階 2 D1）。host が広告しないときは無い。 */
  advertise?: LanAdvertise;
  /**
   * ブラウザの入口。認証局を作った後だけ（設計 §6）。LAN が無効でも、入れた証明書は
   * PC に残るので出る（`url` は無い）。
   */
  browser?: LanBrowser;
}

/** ブラウザの入口（Rust の `LanBrowser`）。`error` のときはほかの欄が無い。 */
export interface LanBrowser {
  /** 開く URL。待ち受け中だけ。証明書は名前にだけ有効で、IP アドレスは使えない。 */
  url?: string;
  caFingerprint?: string;
  /** Unix 時刻（秒）。 */
  caNotAfter?: number;
  error?: { code: string; message: string };
}

/** `server_browser_ca_export` の答え。指紋は書いたファイルのもの。 */
export type BrowserCaExport =
  | { status: "cancelled" }
  /** ダイアログの間に認証局が作り直された。何も書いていない。 */
  | { status: "changed" }
  /** 選んだ保存先に書けなかった（server の置き場の誤りは例外で届く）。 */
  | { status: "write_failed"; message: string }
  | { status: "saved"; fileName: string; caFingerprint: string };

/** mDNS の広告の状態（Rust の `AdvertiseStatus`、段階 2 D1）。 */
export interface LanAdvertise {
  state:
    | "not_listening"
    | "announcing"
    | "advertising"
    | "unconfirmed"
    | "public_only"
    | "unknown_network"
    | "failed";
  /** 広告に選んだ口の数（`announcing`・`advertising`・`unconfirmed` のとき）。 */
  interfaces?: number;
  /** 送信を確かめられない・mDNS の誤りや停止の理由（`unconfirmed`・`failed` のとき）。 */
  message?: string;
}

/** `server_lan_set` の答え（Rust の `LanApplied`）。 */
export interface LanApplied {
  url?: string;
  certificateFingerprint?: string;
  listenError?: { code: string; message: string };
}

export type ConnectionSetting =
  | { mode: "local" }
  | {
      mode: "shared";
      url: string;
      serviceId: string;
      /** `https://` のとき必須、`http://`（loopback だけ）のときは無し（S9b-4b1）。 */
      certificateFingerprint?: string;
      /**
       * 承認で登録したときの端末の id（段階 3 A2）。鍵の名前 `<serviceId>/<terminalId>`
       * を決める。無ければ（A5 より前に符号で登録した端末）鍵 `<serviceId>` を読む。
       */
      terminalId?: string;
    };

/** `server_connection_get` の答え。読めないときは `error` だけ。 */
export interface ConnectionSettingView {
  setting?: ConnectionSetting;
  error?: { code: string; message: string };
}

/** `server_terminals` の 1 行（Rust の `TerminalInfo`）。 */
export interface TerminalInfo {
  id: string;
  name: string;
  registeredAtMs: number;
  revokedAtMs?: number | null;
  /** いま開いている購読の数。 */
  connections: number;
}

/** `server_terminal_revoke` の答え（Rust の `Revocation`）。 */
export interface Revocation {
  /**
   * 端末の記録がこの失効の確定の行を持つか。`false` でも失効は効いている
   * （#527 オーナー）。
   */
  logged: boolean;
  /**
   * `logged: false` のとき、記録にその端末の未確定の試みの行があると実際に
   * 確かめられ、起動時の照合が確定の行を補うなら `true`。`false` なら
   * `terminals.json` の未記録の印から補う、または補われる予定を確かめられない
   * （A1 より前の版の失効・記録を照会できない）。
   */
  settlesAtStart: boolean;
}

/** `server_relay_records` の 1 行（Rust の `RelayRecord`、S9b-5c）。新しい順。 */
export interface RelayRecord {
  seq: number;
  id: string;
  requestedAtMs: number;
  terminal: { id?: string; name: string };
  correlationId: string;
  user: string;
  projectId: string;
  projectDigest: string;
  equipmentId: string;
  target: string;
  value: boolean | number | string;
  onBehalfOf?: string;
  outcome: "pending" | "accepted" | "refused" | "rejected" | "uncertain";
  reason?: string;
  auditId?: number;
  finishedAtMs?: number;
  /**
   * 自動の処理の書込み（S10b A2-2、Rust の `RelayAutomation`）。このとき
   * `terminal.name` は「自動」、`equipmentId` は空、`user` は `onBehalfOf` と同じ。
   */
  automation?: { id: string; name: string };
}

/** 状態の窓に出す中継の記録の行数（host の上限も 100）。 */
export const RELAY_RECORDS_SHOWN = 100;

/** host が送る「server の見え方が変わったかもしれない」の知らせ（中身は無い）。 */
export const SERVER_STATUS_CHANGED_EVENT = "server_status_changed";

export type Listen = (
  event: string,
  handler: () => void,
) => Promise<() => void>;

export interface ServerHost {
  status(): Promise<TerminalServerStatus>;
  /** server の端末だけ（共有の端末では `not_embedded`）。 */
  terminals(): Promise<TerminalInfo[]>;
  /** server の中継の記録の新しい行（server の端末だけ、読むだけ。S9b-5c）。 */
  relayRecords(limit: number): Promise<RelayRecord[]>;
  /**
   * 承認待ちの申し込み（server の端末だけ、両方の窓。段階 3 A3）。共有の端末では
   * `not_embedded`。
   */
  pairings(): Promise<PendingPairing[]>;
  /**
   * 共有の接続の状態・登録した端末の一覧が変わったときに呼ぶ（S9b-3b2、#486
   * オーナー: 窓を開かなくても上端が追う）。止める関数を返す。
   */
  onChange(handler: () => void): Promise<() => void>;
}

/** Editor だけの操作（接続の設定・失効・承認・LAN・申し込み）。 */
export interface ServerSettingsHost {
  browserMode?: (
    serviceId: string,
    setting?: BrowserMode,
  ) => Promise<BrowserMode>;
  get(): Promise<ConnectionSettingView>;
  /**
   * 手で入れた設定を保存する。`readFrom` は下書きを作った元（読んだ時点の保存の
   * `terminalId`、無ければ null）。今の保存が別の端末の id を指していれば（承認の
   * 登録が保存した）、host は `saved_setting_changed` で断り何も書かない（#532 Codex）。
   */
  set(
    setting: ConnectionSetting,
    readFrom: string | null,
    recovery?: Recovery,
  ): Promise<void>;
  /**
   * 登録した端末を失効させる（server の端末）。記録（`terminal-log.db`）が
   * 使えなくても失効は効き、`logged: false` で答える（#527 オーナー。
   * 画面は `revocationText` で記録の有無を出す、段階 3 A3）。
   */
  revoke(id: string): Promise<Revocation>;
  /**
   * 画面に出した申し込み（`pairingId`）を承認する（server の端末、段階 3 A3）。
   * 終わった・差し替わった申し込みなら何も変えず誤り（`pairing_unknown` など）。
   */
  approvePairing(pairingId: string): Promise<void>;
  /** 画面に出した申し込み（`pairingId`）を拒否する。同上。 */
  refusePairing(pairingId: string): Promise<void>;
  /**
   * LAN の待ち受けを変える（server の端末、すぐ効く）。保存できなければ誤り、
   * 保存したが待ち受けられなければ成功の中の `listenError`。
   */
  setLan(setting: LanListen): Promise<LanApplied>;
  /** LAN の証明書を作り直し、新しい指紋を返す（server の端末）。 */
  regenerateCertificate(): Promise<string>;
  /** 認証局の証明書（鍵は含まない）を、host の保存ダイアログで選んだ所に書く。 */
  exportBrowserCa?(): Promise<BrowserCaExport>;
  /** ブラウザ用の認証局を作り直し、新しい指紋を返す。 */
  regenerateBrowserCa?(): Promise<string>;
  /** LAN の server の探索（共有の端末の接続の設定、段階 2 D2）。無ければ探さない。 */
  discovery?: DiscoveryHost;
  /** 防火壁の許可に要る情報と規則の有無（段階 2 D3、読むだけ）。無ければ出さない。 */
  firewall?: FirewallHost;
  /** 番号を見比べる登録の申し込み（段階 3 A2）。無ければ出さない。 */
  pairing?: PairingHost;
  /** 警報サーバーの接続と警報の元（server の端末、#480 P6b-2a）。無ければ出さない。 */
  previewIdentity?: (
    draft: string,
    tlsPin: string,
    keyPin: string,
  ) => Promise<{ json: string; account: string }>;
  alarmServer?: AlarmServerSettingHost;
}

/** 端末の側の申し込みの段階（Rust の `PairingPhase`）。 */
export type PairingPhase = "comparing" | "confirmed" | "registered" | "failed";

/** server の側の申し込みの状態（Rust の `PairingState`、設計 §5.4.3）。 */
export type PairingServerState =
  | "awaiting_reveal"
  | "awaiting_approval"
  | "approved"
  | "registered"
  | "refused"
  | "expired"
  | "cancelled"
  | "mismatch"
  | "superseded"
  | "failed";

/** `server_pairing_start`・`_state`・`_confirm` の申し込み（Rust の `PairingView`）。 */
export interface PairingView {
  /**
   * 端末の中だけの申し込みの世代（申し込みごとに新しい。server へは送らない）。
   * 一致と中止はこれを渡し、差し替わった申し込みには効かない（`pairing_unknown`）。
   */
  attempt: number;
  phase: PairingPhase;
  /** 0 を前に補った 6 桁。画面は {@link formatPairingNumber} で 3 桁ずつ。 */
  number: string;
  serverName: string;
  /** server の `serviceId` の末尾 8 桁。 */
  serviceShort: string;
  /** server の状態（画面は小さく出すだけ、§5.4.7）。 */
  serverState: PairingServerState;
  /** 端末の時計で数えた残りの秒（終わったら 0）。 */
  secondsLeft: number;
  /**
   * 終わった理由（`pairing_refused`・`pairing_expired`・`pairing_mismatch`・
   * `pairing_protocol`・`certificate_mismatch`・`storage_failed` など）、または
   * 続いている間の直前の読み取りの誤り（`unreachable`）。
   */
  error?: { code: string; message: string; terminalId?: string };
  /** 登録された端末の id（登録の後に保存できなかったときは失効する端末）。 */
  terminalId?: string;
}

/** `server_pairing_state` の答え。 */
export interface PairingSnapshot {
  /** 申し込みが無ければ無い。 */
  pairing?: PairingView;
  /**
   * 前回の起動で保存の途中で止まった登録の端末の id（server で失効する、§5.4.5）。
   */
  unfinished?: string;
}

/** 申し込みの命令（Editor だけ）。 */
export interface PairingHost {
  /** `url` の server に `name` で申し込む。開いている申し込みは先に中止する。 */
  start(url: string, name: string, recovery?: Recovery): Promise<PairingView>;
  /** server の状態を読む（1 秒ごと）。 */
  state(): Promise<PairingSnapshot>;
  /**
   * 利用者が画面の申し込み（`attempt`）で「server の画面と一致」を押した。
   * 申し込みが差し替わっていれば何も変えず `pairing_unknown`。
   */
  confirm(attempt: number): Promise<PairingView>;
  /**
   * 画面の申し込み（`attempt`）の中止・窓を閉じた。差し替わっていれば同上。
   * 先に走っていた読み直しが登録を保存済みなら、何も取り消さず `registered`。
   */
  cancel(attempt: number): Promise<PairingCancelOutcome>;
}

/**
 * `server_pairing_cancel` の答え（Rust の `PairingCancel`）。`registered` は
 * 中止の前に登録が保存されていた（鍵と設定は残る）。鍵・token は含まない。
 */
export type PairingCancelOutcome =
  { outcome: "cancelled" } | ({ outcome: "registered" } & PairingView);

export function createPairingHost(invoke: Invoke): PairingHost {
  return {
    start: (url, name, recovery) =>
      invoke<PairingView>("server_pairing_start", {
        url,
        name,
        ...(recovery ? { recovery } : {}),
      }),
    state: () => invoke<PairingSnapshot>("server_pairing_state"),
    confirm: (attempt) =>
      invoke<PairingView>("server_pairing_confirm", { attempt }),
    cancel: (attempt) =>
      invoke<PairingCancelOutcome>("server_pairing_cancel", { attempt }),
  };
}

/** 6 桁の番号を 3 桁ずつに分ける（「123 456」）。 */
export function formatPairingNumber(number: string): string {
  return number.length === 6
    ? `${number.slice(0, 3)} ${number.slice(3)}`
    : number;
}

/** id（`serviceId`・`terminalId`）の末尾 8 桁（Rust の `short_id`）。 */
export function shortId(id: string): string {
  return id.slice(-8);
}

export function createServerHost(invoke: Invoke, listen: Listen): ServerHost {
  return {
    status: () => invoke<TerminalServerStatus>("server_status"),
    terminals: () => invoke<TerminalInfo[]>("server_terminals"),
    relayRecords: (limit) =>
      invoke<RelayRecord[]>("server_relay_records", { limit }),
    pairings: () => invoke<PendingPairing[]>("server_pairings"),
    onChange: (handler) => listen(SERVER_STATUS_CHANGED_EVENT, handler),
  };
}

export function createServerSettingsHost(
  invoke: Invoke,
  listen?: ServerFeedListen,
): ServerSettingsHost {
  return {
    get: () => invoke<ConnectionSettingView>("server_connection_get"),
    set: async (setting, readFrom, recovery) => {
      await invoke("server_connection_set", {
        setting,
        expectedTerminalId: readFrom,
        ...(recovery ? { recovery } : {}),
      });
    },
    revoke: (id) => invoke<Revocation>("server_terminal_revoke", { id }),
    approvePairing: async (pairingId) => {
      await invoke("server_pairing_approve", { pairingId });
    },
    refusePairing: async (pairingId) => {
      await invoke("server_pairing_refuse", { pairingId });
    },
    browserMode: (serviceId, setting) =>
      invoke<BrowserMode>("server_browser_mode", { serviceId, setting }),
    setLan: (setting) => invoke<LanApplied>("server_lan_set", { setting }),
    regenerateCertificate: () =>
      invoke<string>("server_lan_certificate_regenerate"),
    exportBrowserCa: () => invoke<BrowserCaExport>("server_browser_ca_export"),
    regenerateBrowserCa: () => invoke<string>("server_browser_ca_regenerate"),
    discovery: createDiscoveryHost(invoke),
    firewall: createFirewallHost(invoke),
    pairing: createPairingHost(invoke),
    previewIdentity: (draft, tlsPin, keyPin) =>
      invoke<{ json: string; account: string }>("server_identity_preview", {
        draft,
        tlsPin,
        keyPin,
      }),
    alarmServer: createAlarmServerSettingHost(invoke, listen),
  };
}

export type BadgeVariant = "success" | "warning" | "danger" | "neutral";

/** 上端の短い文。届かないときは §3.3 の文のまま、ほかは「Hub を使えません」。 */
function hubShortText(
  status: TerminalServerStatus,
  locale: DisplayLocale,
): string {
  return status.server?.hub?.state === "unreachable"
    ? m.server_hub_unreachable({}, { locale })
    : m.server_hub_unavailable({}, { locale });
}

/** 上端の表示（設計 §3 の 12: 「server: この端末」「接続中（名前）」「未接続」）。 */
export function serverBadge(
  status: TerminalServerStatus | null,
  failed: boolean,
  locale: DisplayLocale = "ja",
): { label: string; variant: BadgeVariant } {
  const say = { locale };
  if (failed) return { label: m.server_unknown({}, say), variant: "warning" };
  if (!status) return { label: m.server_loading({}, say), variant: "neutral" };
  // server には届くが、server から Hub に届かない（§3.3）。
  const hub = hubLinkText(status);
  switch (status.state) {
    case "embedded":
      return hub
        ? {
            label: m.server_embedded_hub(
              { hub: hubShortText(status, locale) },
              say,
            ),
            variant: "warning",
          }
        : { label: m.server_embedded({}, say), variant: "success" };
    case "connected":
      return hub
        ? {
            label: m.server_connected(
              { name: hubShortText(status, locale) },
              say,
            ),
            variant: "warning",
          }
        : {
            label: m.server_connected(
              { name: targetName(status.target?.url, locale) },
              say,
            ),
            variant: "success",
          };
    case "disconnected":
      // 指紋の違いは接続し直しても直らないので、上端でも分ける（S9b-4b2）。
      if (status.reason === "certificate_mismatch")
        return { label: m.server_certificate({}, say), variant: "danger" };
      return { label: m.server_disconnected({}, say), variant: "danger" };
    case "failed":
      return { label: m.server_failed({}, say), variant: "danger" };
  }
}

/**
 * server から Hub に届かないときの理由（§3.3 の 2 段目）。server に届いて
 * いるときだけ出す（server に届かないのは `serverReasonText`）。つながって
 * いる・まだ確かめていないときは null。文は書込みの理由と同じ（§7.1 の 9）。
 */
export function hubLinkText(
  status: TerminalServerStatus | null,
  locale: DisplayLocale = "ja",
): string | null {
  if (!status || (status.state !== "embedded" && status.state !== "connected"))
    return null;
  const state = status.server?.hub?.state;
  if (!state || state === "connected" || state === "unknown") return null;
  return reasonText(`hub_${state}`, locale);
}

/** 接続先の URL のホスト（と既定でないポート）。読めなければ URL のまま。 */
export function targetName(
  url: string | undefined,
  locale: DisplayLocale = "ja",
): string {
  if (!url) return m.server_name_unknown({}, { locale });
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

const REASONS: Record<string, string> = {
  not_connected:
    "server へ接続しています（接続を始めた直後か、切れて接続し直すところです）。",
  not_registered:
    "この端末は server に登録されていません。Editor の「server」の窓の「承認で登録する」で申し込み、server の端末で承認してもらってください。",
  unknown_terminal:
    "server がこの端末の鍵を受け付けません（失効）。Editor の「server」の窓の「承認で登録する」で申し込み直してください。",
  wrong_service:
    "接続先の server が設定の serviceId と違います。接続の設定を確かめてください。",
  unreachable: "server に届きません。届くようになれば自動で接続し直します。",
  invalid_setting:
    "この接続先の設定では接続できません（URL は IP アドレスで、別の計算機の server へは https:// で承認の登録が要ります）。Editor の「server」で接続の設定を確かめてください。",
  certificate_mismatch:
    "接続先の証明書が違います（何も送っていません）。server の証明書が替わったときは、Editor の「server」の窓の「承認で登録する」で登録をやり直してください。",
  setting_missing:
    "server の接続の設定がありません。Editor の「server」で設定し直すまで、この端末は server を起動しません。",
  setting_unreadable:
    "server の接続の設定を読めません。Editor の「server」で設定し直すまで、この端末は server を起動しません。",
  service_undetermined:
    "この端末の server のサービスの状態を判定できないため、server を起動していません。",
  already_running:
    "同じ置き場の server が別に動いています（別の利用者・セッションのアプリ）。",
  profile_corrupt: "server の置き場のファイルを読めません。",
  storage_failed: "server の置き場か接続の設定を保存できません。",
  server_stopped: "server は停止しました。",
};

const REASONS_EN: Record<string, string> = {
  not_connected:
    "Connecting to the server (the connection has just started, or is being made again).",
  not_registered:
    "This terminal is not registered with the server. Ask for approval in the server window of Editor, and have it approved on the server's terminal.",
  unknown_terminal:
    "The server no longer accepts this terminal's key. Ask for approval again in the server window of Editor.",
  wrong_service:
    "This is not the server in the settings (its serviceId differs). Check the connection settings.",
  unreachable:
    "The server cannot be reached. It reconnects automatically when it can be reached.",
  invalid_setting:
    "This connection setting cannot be used (the URL needs an IP address, and a server on another computer needs https:// and an approved registration). Check the server settings in Editor.",
  certificate_mismatch:
    "The server's certificate is different (nothing was sent). If the certificate was replaced, register again in the server window of Editor.",
  setting_missing:
    "There is no server connection setting. This terminal does not start a server until it is set in Editor.",
  setting_unreadable:
    "The server connection setting could not be read. This terminal does not start a server until it is set again in Editor.",
  service_undetermined:
    "The server was not started because the state of this terminal's server service is unknown.",
  already_running:
    "Another server is already running on the same data (an app of another user or session).",
  profile_corrupt: "The server's data files could not be read.",
  storage_failed: "The server's data or connection setting could not be saved.",
  server_stopped: "The server has stopped.",
};

/** 埋め込みの server が待ち受けられなかったとき（この端末では使える）。 */
export function listenErrorText(status: TerminalServerStatus): string | null {
  if (!status.listenError) return null;
  return "この端末の server は、他の端末からの接続を待ち受けていません（ポートが使用中など）。この端末では使えます。";
}

/** 使えない理由の文。知らない理由はコードをそのまま添える。 */
export function serverReasonText(
  status: TerminalServerStatus,
  locale: DisplayLocale = "ja",
): string | null {
  if (status.state === "embedded" || status.state === "connected") return null;
  const reason = status.reason ?? "";
  return (
    (locale === "en" ? REASONS_EN : REASONS)[reason] ??
    m.server_reason_unknown(
      { reason: reason || m.server_reason_none({}, { locale }) },
      { locale },
    )
  );
}

export function modeText(mode: ConnectionMode | null | undefined): string {
  switch (mode) {
    case "local":
      return "この端末で動かす（ローカル）";
    case "shared":
      return "別の端末の server に接続する（共有）";
    default:
      return "不明（設定を読めない）";
  }
}

/**
 * server 自身のフェーズ（今の版では常に開発・初期設定）。認証を運用へ移しても
 * 変わらないので、移行が済んでいないと読まれないように断る。
 */
export function phaseText(phase: ServerStatusResponse["phase"]): string {
  return phase === "operational"
    ? "運用"
    : "開発・初期設定（認証の運用への移行とは別です）";
}

/** 起動からの経過（「1 時間 2 分」など）。 */
export function uptimeText(ms: number): string {
  const minutes = Math.floor(ms / 60_000);
  if (minutes < 1) return "1 分未満";
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days > 0) return `${days} 日 ${hours % 24} 時間`;
  if (hours > 0) return `${hours} 時間 ${minutes % 60} 分`;
  return `${minutes} 分`;
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/**
 * 設定の画面の下書き。`mode` が null なのは、保存した設定を読めなかったとき
 * （欠落・破損・IPC の失敗）で、利用者がモードを選ぶまで保存しない（#484 オーナー:
 * 共有のつもりの端末を既定のローカルで上書きしない）。
 */
export interface ConnectionDraft {
  mode: ConnectionMode | null;
  url: string;
  /**
   * 保存した設定の serviceId と証明書の指紋（`https://` のとき）。承認の申し込みで
   * 受けたもので、画面では読むだけ（段階 3 A5: 手入力の欄は無い）。共有の設定を
   * 読んでいなければ空で、手では保存できない（承認で登録すると保存される）。
   */
  serviceId: string;
  certificateFingerprint: string;
  /**
   * 保存した設定の `terminalId`（承認の登録、段階 3 A2）と、その登録の
   * `serviceId`。同じ server の設定を保存し直すときだけ保ち、`serviceId` を
   * 別の server に変えたら落とす（鍵の名前 `<serviceId>/<terminalId>` が別の
   * server の鍵を指さないように。#529 Codex）。
   */
  terminal?: { serviceId: string; terminalId: string };
}

export const EMPTY_DRAFT: ConnectionDraft = {
  mode: null,
  url: "",
  serviceId: "",
  certificateFingerprint: "",
};

/** 保存した（保存できた）設定の、承認で登録した端末（下書きの `terminal`）。 */
export function terminalOf(
  setting: ConnectionSetting | undefined,
): ConnectionDraft["terminal"] {
  return setting?.mode === "shared" && setting.terminalId
    ? { serviceId: setting.serviceId, terminalId: setting.terminalId }
    : undefined;
}

/**
 * 下書きを作った元（読んだ・保存できた設定の `terminalId`、無ければ null）。手での
 * 保存に添え、host が今の保存と照らす（承認の登録が後から保存した設定を、古い
 * 下書きで上書きしない。#532 Codex）。
 */
export function draftReadFrom(draft: ConnectionDraft): string | null {
  return draft.terminal?.terminalId ?? null;
}

export function draftOf(view: ConnectionSettingView): ConnectionDraft {
  const setting = view.setting;
  if (setting?.mode === "shared") {
    const terminal = terminalOf(setting);
    return {
      mode: "shared",
      url: setting.url,
      serviceId: setting.serviceId,
      certificateFingerprint: setting.certificateFingerprint ?? "",
      ...(terminal ? { terminal } : {}),
    };
  }
  if (setting?.mode === "local") return { ...EMPTY_DRAFT, mode: "local" };
  return { ...EMPTY_DRAFT };
}

/**
 * 接続先が指紋を要るか: 平文の `http://`（この計算機の server だけ）では要らず、
 * 送らない。それ以外（`https://`・入れる途中）では要る。
 */
export function wantsFingerprint(url: string): boolean {
  return !/^http:\/\//i.test(url.trim());
}

/** URL のホストが全インターフェースの待ち受けのアドレス（`0.0.0.0`・`::`）か。 */
export function isBindAddressUrl(url: string): boolean {
  const m = /^[a-z][a-z0-9+.-]*:\/\/(\[[^\]]*\]|[^/:?#]*)/i.exec(url.trim());
  if (!m) return false;
  const host = m[1].replace(/^\[|\]$/g, "");
  return host === "0.0.0.0" || (host.includes(":") && /^[0:]+$/.test(host));
}

/**
 * 下書きから保存する設定を作る。host も同じ規則で検査する（URL は host の解析が正）。
 * 共有の設定は、保存した（承認で登録した）設定の serviceId・指紋を保ったまま URL
 * だけを変えて保存できる（段階 3 A5: serviceId と指紋は手で入れない）。共有の設定を
 * 読んでいない下書きは保存せず、承認の申し込みへ案内する。接続方式（https:// と
 * http://）は変えられない（どちらの向きも、今の設定を残して登録し直させる）。URL の規則（IP アドレス
 * だけ、平文は loopback だけ）は host の `invalid_setting` に任せる。
 */
export function settingFromDraft(
  draft: ConnectionDraft,
): { setting: ConnectionSetting } | { issue: string } {
  if (draft.mode === null)
    return {
      issue:
        "保存した設定を読めなかったため、この端末で動かすか、別の端末の server に接続するかを選んでください。",
    };
  if (draft.mode === "local") return { setting: { mode: "local" } };
  const url = draft.url.trim();
  const serviceId = draft.serviceId.trim();
  if (!url) return { issue: "接続先の URL を入れてください。" };
  if (isBindAddressUrl(url))
    return {
      issue:
        "URL のアドレスは待ち受けのアドレスです。server の計算機の実際の IP アドレスを入れてください（0.0.0.0・:: は入れません）。",
    };
  if (!UUID.test(serviceId)) return { issue: PAIR_FIRST_TEXT };
  const setting: ConnectionSetting = {
    mode: "shared",
    url,
    serviceId: serviceId.toLowerCase(),
    ...(draft.terminal &&
    draft.terminal.serviceId.toLowerCase() === serviceId.toLowerCase()
      ? { terminalId: draft.terminal.terminalId }
      : {}),
  };
  const fingerprint = draft.certificateFingerprint.trim();
  // 指紋を受けた https:// の登録を平文へ替えると指紋が消え、手では戻せない
  // （#533 オーナー）。方式の変更は保存せず、今の設定を残して登録し直させる。
  if (!wantsFingerprint(url))
    return fingerprint ? { issue: KEEP_TLS_TEXT } : { setting };
  if (!fingerprint) return { issue: PAIR_FOR_TLS_TEXT };
  return { setting: { ...setting, certificateFingerprint: fingerprint } };
}

/** 共有の設定を読んでいない（未登録の）下書きを保存しようとした。 */
export const PAIR_FIRST_TEXT =
  "共有の server へは、「承認で登録する」で申し込んでください。登録が済むと、接続の設定（URL・serviceId・証明書の指紋）がこの端末に保存されます。";

/** 指紋の無い設定（この計算機の server の登録）を https:// に替えて保存しようとした。 */
export const PAIR_FOR_TLS_TEXT =
  "https:// の接続先へは、「承認で登録する」で登録し直してください（証明書の指紋は申し込みのときに受け取ります）。";

/** 指紋を受けた https:// の設定を http:// に替えて保存しようとした（#533 オーナー）。 */
export const KEEP_TLS_TEXT =
  "https:// で登録した接続先を http:// には替えられません（証明書の指紋が消え、手では戻せません）。今の設定はそのまま残します。別の接続方式で使うときは「承認で登録する」で登録し直してください。";

/** 手での保存を host が断った（読んだ後に承認の登録が設定を保存した。#532 Codex）。 */
export const SAVED_SETTING_CHANGED_TEXT =
  "接続の設定が別の操作（承認の登録）で変わったため、保存しませんでした。保存した設定を読み直してから、入れ直して保存してください。";

/** 手での保存の誤りが `saved_setting_changed` か（読み直しの導線を出す）。 */
export function savedSettingChanged(error: unknown): boolean {
  return errorCode(error) === "saved_setting_changed";
}

/** `server_connection_set`・`server_connection_get` の誤りの文。 */
export function settingErrorText(error: unknown): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  switch (code) {
    case "invalid_setting":
      return "接続先の URL は https://<IP アドレス>:<ポート> で入れてください（ホスト名・パス・利用者名は使えません。証明書の指紋は承認の登録で受け取ります）。平文の http:// は、この計算機の server（127.0.0.1 など）にだけ使えます。";
    case "setting_missing":
      return "接続の設定がありません（一度設定した端末で消えています）。設定し直して保存してください。";
    case "setting_corrupt":
      return "接続の設定のファイルを読めません。設定し直して保存すると置き換えます。";
    case "storage_failed":
      return "接続の設定を保存できませんでした。";
    case "saved_setting_changed":
      return SAVED_SETTING_CHANGED_TEXT;
    case "editorOnly":
      return "接続の設定は Editor でだけ変えられます。";
    default:
      return `接続の設定を扱えませんでした（${code || String(error)}）。`;
  }
}

/** 端末の名前の上限（server の `MAX_TERMINAL_NAME_CHARS`）。 */
export const MAX_TERMINAL_NAME_CHARS = 64;

function errorCode(error: unknown): string {
  if (typeof error === "object" && error && "code" in error)
    return String((error as { code: unknown }).code);
  return typeof error === "string" ? error : "";
}

/**
 * 失効・一覧の誤りの文。共有の端末の登録は承認の申し込みで行い、その文は
 * `pairing-request.ts` が決める（段階 3 A5 で符号の登録を外した）。
 */
export function operationErrorText(
  operation: "revoke" | "list",
  error: unknown,
): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  switch (code) {
    case "unreachable":
      return "server に届きませんでした。";
    case "not_embedded":
      return "この端末は server を動かしていません。端末の一覧・承認・失効は server の端末で行います。";
    case "unknown_terminal":
      return "その端末は server の一覧にありません。";
    case "storage_failed":
      // 失効の `storage_failed` は `terminals.json` の保存の失敗で、失効は
      // 効いていない（メモリも戻る。設計 §5.4.6「失効が効かないときの復旧」、
      // #530 オーナー）。
      if (operation === "revoke")
        return "失効できませんでした。端末は有効のままです（server の置き場に端末の一覧を保存できませんでした）。すぐ遮断するときは、アプリを閉じて server を止めてください（LAN の待ち受けとすべての接続が閉じます）。server の置き場の書込み権限・空き容量を確かめて書けるように直し、起動し直してから失効させ直してください。";
      return "server の置き場を読み書きできませんでした。";
    case "server_stopped":
      return "server は停止しました。";
    case "editorOnly":
      return "この操作は Editor でだけできます。";
    default:
      return `操作できませんでした（${code || String(error)}）。`;
  }
}

/**
 * 失効の誤りのうち、失効が効いていないと断定できる符号（#530 オーナー）。
 * どれも `revokedAtMs` を保存する前に止まるか（`unknown_terminal`・
 * `not_embedded`・`server_stopped`・`editorOnly`）、保存に失敗してメモリも
 * 戻す（`storage_failed`）。これ以外（符号の無い誤り・`unreachable`・知らない
 * 符号）は答えを確かめられないので、成否を断定せず一覧を読み直して確かめる。
 */
const REVOKE_NOT_APPLIED = new Set([
  "storage_failed",
  "unknown_terminal",
  "not_embedded",
  "server_stopped",
  "editorOnly",
]);

/** 失効の誤りから、失効が効いたかが分からないか（一覧で確かめる）。 */
export function revokeOutcomeUnknown(error: unknown): boolean {
  return (
    serverSettingsRefusedText(error) === null &&
    !REVOKE_NOT_APPLIED.has(errorCode(error))
  );
}

/**
 * 失効の答えを確かめられなかった後に、読み直した一覧で見た端末の状態の文
 * （#530 オーナー）。`list` が `null` なら一覧も読めなかった。成否を断定
 * できないときは、もう一度の失効を促さない。
 */
export function revokeCheckedText(
  name: string,
  id: string,
  list: TerminalInfo[] | null,
): string {
  const head = `「${name}」の失効の答えを確かめられませんでした。`;
  if (list === null)
    return `${head}端末の一覧も読めないため、失効が効いたかは分かりません。一覧を読めるようになってから、この端末の状態を確かめてください。`;
  const t = list.find((t) => t.id === id);
  if (!t)
    return `${head}端末の一覧にこの端末は見当たりません。失効が効いたかは分かりません。`;
  if (t.revokedAtMs != null)
    return `${head}端末の一覧では失効済みです（${dateTimeText(t.revokedAtMs)}）。監査記録は確認できません。`;
  return `${head}端末の一覧ではまだ有効で、失効は効いていません。`;
}

/** 一覧の並び: 接続中、未接続、失効の順。同じ中は登録の順。 */
export function sortTerminals(terminals: TerminalInfo[]): TerminalInfo[] {
  const rank = (t: TerminalInfo) =>
    t.revokedAtMs != null ? 2 : t.connections > 0 ? 0 : 1;
  return [...terminals].sort(
    (a, b) => rank(a) - rank(b) || a.registeredAtMs - b.registeredAtMs,
  );
}

export function terminalStateText(t: TerminalInfo): string {
  if (t.revokedAtMs != null) return `失効（${dateTimeText(t.revokedAtMs)}）`;
  if (t.connections > 1) return `接続中（${t.connections} 本）`;
  if (t.connections === 1) return "接続中";
  return "未接続";
}

export function dateTimeText(ms: number): string {
  const d = new Date(ms);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

// ---- LAN の待ち受け（S9b-4b2、設計 §3 の 5・§5.1） ----

/** LAN の欄の下書き（ポートは入力のまま）。 */
export interface LanDraft {
  enabled: boolean;
  address: string;
  port: string;
}

export function lanDraftOf(lan: LanListen): LanDraft {
  return { enabled: lan.enabled, address: lan.address, port: String(lan.port) };
}

const IPV4 =
  /^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/;

function isIpv6(text: string): boolean {
  if (!text.includes(":") || /[^0-9a-f:.]/i.test(text)) return false;
  try {
    new URL(`http://[${text}]/`);
    return true;
  } catch {
    return false;
  }
}

/**
 * 下書きから保存する設定を作る。アドレスとポートの形だけを先に示す（形が違うと
 * host の引数の読込みで落ちるため）。そのアドレスがこの計算機にあるかは bind で
 * 分かる（`listenError`）。
 */
export function lanFromDraft(
  draft: LanDraft,
): { setting: LanListen } | { issue: string } {
  const address = draft.address.trim();
  if (!IPV4.test(address) && !isIpv6(address))
    return {
      issue:
        "アドレスは、この計算機の IP アドレスか、すべてのアドレスで待ち受ける 0.0.0.0 を入れてください。",
    };
  const text = draft.port.trim();
  const port = Number(text);
  if (!/^\d+$/.test(text) || port < 1 || port > 65535)
    return { issue: "ポートは 1〜65535 の数で入れてください（既定は 8740）。" };
  return { setting: { enabled: draft.enabled, address, port } };
}

/** 全インターフェース（`0.0.0.0`・`::`）での待ち受けか。 */
export function isAllInterfaces(address: string): boolean {
  const a = address.trim();
  return a === "0.0.0.0" || /^[0:]+$/.test(a);
}

/**
 * 別の端末に入れる接続先の例。特定のアドレスで待ち受けているときだけ、その URL を
 * 返す。全インターフェースの待ち受けの URL（`https://0.0.0.0:8740`）は待ち受けの
 * 表示で、接続先ではないので null（#497 オーナー）。
 */
export function lanConnectUrl(lan: LanStatus): string | null {
  if (!lan.url || isAllInterfaces(lan.address)) return null;
  return lan.url;
}

/**
 * 別の端末の登録の案内（段階 3 A5: serviceId と指紋は手で入れず、申し込みで受ける）。
 */
export function lanGuideText(lan: LanStatus): string {
  const pair =
    "「承認で登録する」で申し込み、この窓の承認待ちで両方の画面の番号を見比べて承認します（serviceId と証明書の指紋は申し込みで受け取ります）。";
  return isAllInterfaces(lan.address)
    ? `上の待ち受けは、この計算機のすべてのアドレスで待つという意味で、別の端末に入れる接続先ではありません。別の端末の Editor の「server」で、この計算機の IP アドレスとポート ${lan.port} の https://<IP アドレス>:${lan.port} を入れて${pair}`
    : `別の端末の Editor の「server」で、この接続先の URL を入れて${pair}`;
}

/** 保存したが待ち受けていないとき（この端末は使える）。 */
export const LAN_NOT_LISTENING =
  "設定は保存しましたが、LAN で待ち受けていません（ポートが使用中か、この計算機に無いアドレスなど）。この端末では使えます。アドレスとポートを見直して保存し直してください。";

/** 有効なのに証明書の指紋が無い: 証明書のファイルを読めていない。 */
export function lanCertificateUnreadable(lan: LanStatus): boolean {
  return lan.enabled && !lan.certificateFingerprint;
}

/**
 * 証明書を読めないとき。作り直すと host は待ち受けを試し直すが、待ち受けたかは
 * 作り直しの後の状態で示す（必ず戻るとは言わない、#498 オーナー）。
 */
export const LAN_CERTIFICATE_UNREADABLE =
  "証明書のファイルを読めません。証明書を作り直すと、新しい証明書で待ち受けを試し直します（待ち受けたかは作り直しの後の表示で確かめてください。各端末は承認で登録し直すまで接続しません）。";

/**
 * LAN の設定のファイル（`lan-listen.json`）を読めないとき。host は無効として
 * 扱い、保存し直すとファイルを置き換える（読み込まずに書く）。
 */
export const LAN_SETTING_UNREADABLE =
  "LAN の設定のファイルを読めません（今は LAN で待ち受けていません）。Editor の状態の窓で LAN の設定を入れ直して保存すると、ファイルを置き換えます。";

/**
 * 待ち受けていない理由の文。証明書を読めない（有効で指紋なし）、LAN の設定を
 * 読めない（無効と読んだうえで `profile_corrupt`）、ポートの使用中などを分ける
 * （#498 オーナー）。
 */
export function lanListenIssueText(lan: LanStatus): string {
  if (lanCertificateUnreadable(lan)) return LAN_CERTIFICATE_UNREADABLE;
  if (lan.listenError?.code === "profile_corrupt")
    return LAN_SETTING_UNREADABLE;
  return LAN_NOT_LISTENING;
}

/**
 * mDNS の広告の状態の文（段階 2 D1、端末の接続の設計 §4.2）。広告するのは
 * プライベートとドメインの網の口だけで、パブリックの網では別の端末から見つから
 * ないことを知らせる。host が広告しない（`advertise` が無い）ときは null。
 *
 * 「広告中」は mDNS のデーモンがこの PC から送信したと知らせたときだけ（§4.3）。
 * 登録しただけの間は「始めています」、送信を確かめられないときは「送れていません」
 * とする。送信の確認は別の PC から見えることを意味しない。
 */
export function lanAdvertiseText(lan: LanStatus): string | null {
  const advertise = lan.advertise;
  if (!advertise) return null;
  switch (advertise.state) {
    case "announcing":
      return `広告を始めています（送信を確かめています。選んだ口: ${advertise.interfaces ?? 0}）`;
    case "advertising":
      return `広告中（この PC から少なくとも 1 つの口で送信を確認。選んだ口: ${advertise.interfaces ?? 0}。プライベート・ドメインの網だけ。別の PC から見えるかは確かめていません）`;
    case "unconfirmed":
      return `広告を送れていません（選んだ口: ${advertise.interfaces ?? 0} に登録しましたが送信を確かめられません。登録し直して確かめ直します）。別の端末からは見つからないことがあります（手入力の URL ではつなげます）。`;
    case "public_only":
      return "広告していません: この計算機の網はパブリックだけです。パブリックの網では広告しないので、別の端末からは見つかりません（手入力の URL ではつなげます）。";
    case "unknown_network":
      return "広告していません: 網の種類が分かりません（プライベートかドメインと確かめられた口がありません）。別の端末からは見つかりません（手入力の URL ではつなげます）。";
    case "failed":
      return "広告していません: mDNS を始められないか、誤り・停止がありました（作り直して確かめ直します）。別の端末からは見つかりません（手入力の URL ではつなげます）。";
    case "not_listening":
      return lan.enabled
        ? "広告していません（LAN で待ち受けていません）"
        : "広告していません（LAN の待ち受けが無効）";
  }
}

/** `server_lan_set` の成功の分類。 */
export type LanOutcome = "listening" | "stopped" | "not_listening";

export function lanOutcome(enabled: boolean, applied: LanApplied): LanOutcome {
  if (applied.listenError) return "not_listening";
  if (enabled && applied.url) return "listening";
  return enabled ? "not_listening" : "stopped";
}

export function lanOutcomeText(outcome: LanOutcome): string {
  switch (outcome) {
    case "listening":
      return "保存しました。LAN で待ち受けています。";
    case "stopped":
      return "保存しました。LAN の待ち受けを止めました（他の端末からは接続できません）。";
    case "not_listening":
      return LAN_NOT_LISTENING;
  }
}

/** 運用のフェーズでは変えられない（認証の再開まで、設計 §3 の 5）。 */
export const LAN_OPERATIONAL =
  "運用のフェーズでは LAN の待ち受けと証明書を変えられません（認証の再開までは、開発・初期設定のフェーズでだけ変えられます）。";

/** 名前の制約が効くかはブラウザと信頼ストアによる（設計 §6 の配備前の受入条件）。 */
export const BROWSER_CA_ACCEPTANCE =
  "認証局の証明書を入れてよいのは、次の 2 つを確かめ終えた PC だけです。(1) その PC と同じ OS・ブラウザ・信頼ストア（証明書を入れる場所）の組み合わせで、認証局の名前の制約が効くこと。別の信頼ストアで確かめた結果は使えません。(2) server の鍵ファイルを読める人が限られていること。確かめていない PC には入れず、すでに入れた証明書は削除してください。";

/** 広告していない間は、ブラウザの PC が URL の名前を引けない。 */
export function browserNameIssueText(lan: LanStatus): string | null {
  if (!lan.browser?.url || lan.browser.error) return null;
  return lan.advertise?.state === "advertising"
    ? null
    : "この名前の広告を確かめられていないので、ブラウザの PC から URL を開けないことがあります。上の「mDNS の広告」を確かめてください。";
}

/** 作り直しのボタンを出さないときの案内。 */
export const BROWSER_CA_OPERATIONAL =
  "運用のフェーズでは認証局を作り直せません（開発・初期設定のフェーズでだけ作り直せます）。";

const CA_SOON_MS = 180 * 24 * 60 * 60 * 1000;

/** 認証局の期限。入れ直しに手間がかかるので、半年前から知らせる。 */
export function browserCaExpiryText(
  notAfter: number | undefined,
  now: number,
): { text: string; soon: boolean } | null {
  if (notAfter === undefined) return null;
  const at = notAfter * 1000;
  const day = new Date(at).toLocaleDateString("ja-JP");
  if (at <= now)
    return {
      text: `${day}（期限切れ。認証局を作り直してください）`,
      soon: true,
    };
  return at - now < CA_SOON_MS
    ? {
        text: `${day}（期限が近づいています。認証局の作り直しを計画してください）`,
        soon: true,
      }
    : { text: day, soon: false };
}

/** 書き出せなかった答えの文。保存したか、取り消したときは null。 */
export function browserCaExportIssueText(
  answer: BrowserCaExport,
): string | null {
  switch (answer.status) {
    case "changed":
      return "証明書を保存していません。保存先を選ぶ間に認証局が作り直されました。画面の指紋を確かめて、もう一度保存してください。";
    case "write_failed":
      return `選んだ保存先に証明書を書けませんでした（${answer.message}）。別の場所を選んでください。`;
    default:
      return null;
  }
}

/** `server_browser_ca_export`・`server_browser_ca_regenerate` の誤り。 */
export function browserCaErrorText(
  operation: "export" | "regenerate",
  error: unknown,
): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  const what =
    operation === "export"
      ? "証明書を保存できませんでした"
      : "認証局を作り直せませんでした";
  switch (code) {
    case "auth_unavailable":
      return `${what}。運用のフェーズでは認証局を変えられません。`;
    case "profile_corrupt":
      return `${what}。認証局のファイルを読めないか、期限が切れています。`;
    case "storage_failed":
      return `${what}。server の置き場を読み書きできません。`;
    case "not_embedded":
      return `${what}。この操作は server の端末で行います。`;
    default:
      return `${what}（${code || String(error)}）。`;
  }
}

/** `server_lan_set`・`server_lan_certificate_regenerate` の誤り（何も変えていない）。 */
export function lanErrorText(
  operation: "set" | "regenerate",
  error: unknown,
): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  const nothing =
    operation === "set"
      ? "LAN の設定は変えていません。"
      : "証明書は変えていません。";
  switch (code) {
    case "auth_unavailable":
      return `${LAN_OPERATIONAL}${nothing}`;
    case "profile_corrupt":
      return `${LAN_CERTIFICATE_UNREADABLE}${nothing}`;
    case "storage_failed":
      return `server の置き場を読み書きできませんでした。${nothing}`;
    case "invalid_setting":
      return `この設定では待ち受けられません。${nothing}`;
    case "not_embedded":
      return "この端末は server を動かしていません。LAN の待ち受けは server の端末で変えます。";
    case "server_stopped":
      return "server は停止しました。";
    case "editorOnly":
      return "この操作は Editor でだけできます。";
    default:
      return `${operation === "set" ? "LAN の設定を保存" : "証明書を作り直"}できませんでした（${code || String(error)}）。${nothing}`;
  }
}

/**
 * server が今書けるかの文（S9b-5c、状態の窓）。共有の端末も server の答えを
 * そのまま出す。server が Editor で動いている間も、適用済みの構成で書く
 * （PR-E1）。
 */
export function writerText(writer: ServerWriter | undefined): {
  text: string;
  variant: BadgeVariant;
} {
  switch (writer) {
    case "ready":
      return {
        text: "書ける（server が Hub の書き用キーを持っています。キーが Hub に認められるかは書込みのときに分かります）",
        variant: "success",
      };
    case "no_writer":
      return {
        text: "書けません: server に Hub の書き用キーが無いか、キーが server に適用した Hub の接続先のものではありません（server の端末の「書込みの端末設定」で登録します。Editor で試した Hub は、次の起動か Runtime の Hub の接続で適用されます）",
        variant: "warning",
      };
    default:
      return {
        text: "分かりません（この server は書けるかを知らせません）",
        variant: "neutral",
      };
  }
}

const relayOutcomeTexts: Record<RelayRecord["outcome"], string> = {
  pending: "処理中（まだ送っていない場合あり）",
  accepted: "Hub が受理",
  refused: "送らずに拒否",
  rejected: "Hub が拒否",
  uncertain: "結果不明",
};

/** 中継の記録の結果の文。理由があれば添える。 */
export function relayOutcomeText(record: RelayRecord): string {
  const text = relayOutcomeTexts[record.outcome] ?? record.outcome;
  if (record.outcome === "uncertain" && record.reason === "interrupted") {
    return `${text}（server の再起動で中断。送り直さない。Hub で値を確かめる）`;
  }
  return record.reason ? `${text}（${record.reason}）` : text;
}

/** 中継の記録の値の文。 */
export function relayValueText(value: RelayRecord["value"]): string {
  return typeof value === "string" ? value : String(value);
}

export type BrowserMode = "loginRequired" | "fullOperationWithoutLogin";
