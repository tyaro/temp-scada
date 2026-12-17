/**
 * server の設定の「警報サーバー」の節（#480 P6b-2a、
 * docs/design/runtime/alarm-server-connection.md §3.4・§7）。Tauri の
 * `server_alarm_setting_get`・`server_alarm_server_save`・`server_alarm_server_remove`・
 * `server_alarm_source_set`・`server_alarm_server_reapply`・`server_alarm_status`（Editor だけ、server の端末だけ）の
 * 形と、画面の文を決める純関数。
 *
 * 読む鍵は保存の引数で一度だけ host へ渡し、webview へは戻らない（`keyStored` だけ）。
 * 保存のたびに接続の id が新しくなるので、URL・指紋を保存するときは毎回鍵を入れる。
 * 「警報の元」だけの切替は鍵を入れずにでき、接続の id と鍵はそのまま。
 */

import { serverSettingsRefusedText } from "./settings-permission";
import type { Invoke } from "./server-status";
import {
  provisionalGatePort,
  type ProvisionalGatePort,
} from "../../lib/provisional-gate";
import type { ServerFeedListen } from "../../lib/server-alarm-feed";

/** 警報の元（Rust の `AlarmSource`）。切替の手順は host（`alarm_gate.rs`、P6b-5a）。 */
export type AlarmSource = "provisional" | "alarmServer";

export interface AlarmServerSetting {
  url: string;
  certificateFingerprint?: string;
  connectionId: string;
}

/** `server_alarm_setting_get` などの答え（鍵は含まない）。 */
export interface AlarmSettingView {
  alarmSource: AlarmSource;
  server?: AlarmServerSetting;
  /** null: 設定は効いているが、資格情報ストアを読めず鍵の有無が分からない。 */
  keyStored: boolean | null;
}

/** server の写しの状態（Rust の `MirrorState`）。 */
export type AlarmMirrorState =
  | "not_configured"
  | "invalid_setting"
  | "connecting"
  | "awaiting_snapshot"
  | "live"
  | "stale"
  | "disconnected"
  | "resyncing"
  | "unreachable"
  | "definitions_mismatch"
  | "certificate_mismatch"
  | "alarm_key_invalid"
  | "alarm_key_missing"
  | "alarm_key_unreadable"
  | "alarm_hub_mismatch";

export interface AlarmMirrorStatus {
  connectionId?: string | null;
  state: AlarmMirrorState;
  hasMirror: boolean;
  current: boolean;
  lastReceivedMs?: number | null;
  reason?: string | null;
}

export interface AlarmServerTls {
  notAfterMs: number;
  expiresSoon: boolean;
  expired: boolean;
}

/** `server_alarm_status` の答え（Rust の `AlarmServerStatus`）。 */
export interface AlarmServerStatusView {
  mirror: AlarmMirrorStatus;
  detail?: {
    version: string;
    hubId?: string | null;
    tls?: AlarmServerTls | null;
  } | null;
  detailError?: { code: string; message: string } | null;
  connectionId?: string | null;
}

export interface AlarmServerSettingHost {
  get(): Promise<AlarmSettingView>;
  /** URL・指紋（https のときだけ）・読む鍵を保存し、新しい接続の id で写しを切り替える。 */
  save(
    url: string,
    certificateFingerprint: string | null,
    readKey: string,
  ): Promise<AlarmSettingView>;
  /** 接続の設定と読む鍵を消す（警報の元は残す）。 */
  remove(): Promise<AlarmSettingView>;
  /** 警報の元だけを保存する（接続の id・鍵はそのまま）。 */
  setSource(source: AlarmSource): Promise<AlarmSettingView>;
  /**
   * 保存した接続の読む鍵を読み直し、同じ接続の id で当て直す（新しい id は取らず、
   * 設定のファイルも書かない）。起動のときに資格情報ストアを読めなかったとき用。
   */
  reapply(): Promise<void>;
  status(): Promise<AlarmServerStatusView>;
  /**
   * 切替の保留から `provisional` へ戻す（`server_alarm_source_revert`、§7 ③）。host は
   * 警報サーバーに未適用と確かめられたときだけ戻し、ほかは
   * `provisional_revert_unconfirmed` で断る。
   */
  revert(): Promise<AlarmSettingView>;
  /** この端末の暫定 Engine の扱い（#480 P6b-5b）。event を聞けない host には無い。 */
  gate?: ProvisionalGatePort;
}

export function createAlarmServerSettingHost(
  invoke: Invoke,
  listen?: ServerFeedListen,
): AlarmServerSettingHost {
  return {
    ...(listen ? { gate: provisionalGatePort(invoke, listen) } : {}),
    revert: () => invoke<AlarmSettingView>("server_alarm_source_revert"),
    get: () => invoke<AlarmSettingView>("server_alarm_setting_get"),
    save: (url, certificateFingerprint, readKey) =>
      invoke<AlarmSettingView>("server_alarm_server_save", {
        url,
        certificateFingerprint,
        readKey,
      }),
    remove: () => invoke<AlarmSettingView>("server_alarm_server_remove"),
    setSource: (source) =>
      invoke<AlarmSettingView>("server_alarm_source_set", { source }),
    reapply: () => invoke<void>("server_alarm_server_reapply"),
    status: () => invoke<AlarmServerStatusView>("server_alarm_status"),
  };
}

export const ALARM_SOURCE_TEXT: Record<AlarmSource, string> = {
  provisional: "暫定の警報 Engine（この PC）",
  alarmServer: "警報サーバー",
};

/** 写しの状態の短い文。 */
export function alarmMirrorStateText(state: AlarmMirrorState): string {
  switch (state) {
    case "not_configured":
      return "未設定";
    case "invalid_setting":
      return "設定が使えません";
    case "connecting":
      return "接続中";
    case "awaiting_snapshot":
      return "最初の snapshot 待ち";
    case "live":
      return "受信中";
    case "stale":
      return "受信が途絶えています（つなぎ直し中）";
    case "disconnected":
      return "切れました（つなぎ直し中）";
    case "resyncing":
      return "取り直し中";
    case "unreachable":
      return "警報サーバーに届きません";
    case "definitions_mismatch":
      return "定義の版を確かめ直しています";
    case "certificate_mismatch":
      return "証明書が変わりました。警報サーバーの管理者に新しい指紋を確かめてください";
    case "alarm_key_invalid":
      return "読む鍵が無効です。警報サーバーの管理者に鍵を確かめ、入れ直して保存してください";
    case "alarm_key_missing":
      return "読む鍵が保存されていません。鍵を入れて保存し直してください";
    case "alarm_key_unreadable":
      return "読む鍵を資格情報ストアから読めませんでした（何も送っていません）";
    case "alarm_hub_mismatch":
      return "別の設備（Hub）用の警報サーバーです";
    default:
      return `不明な状態（${String(state)}）`;
  }
}

/** 状態の見た目の区分（受信中だけ正常、未設定は中立）。 */
export function alarmMirrorTone(
  state: AlarmMirrorState,
): "success" | "neutral" | "warning" | "danger" {
  switch (state) {
    case "live":
      return "success";
    case "not_configured":
      return "neutral";
    case "connecting":
    case "awaiting_snapshot":
    case "resyncing":
    case "definitions_mismatch":
      return "warning";
    default:
      return "danger";
  }
}

/** 警報サーバーの証明書の期限の注意（無ければ null）。 */
export function alarmTlsText(status: AlarmServerStatusView): string | null {
  const tls = status.detail?.tls;
  if (!tls) return null;
  if (tls.expired)
    return "警報サーバーの証明書の期限が切れています。管理者に更新を頼んでください。";
  if (tls.expiresSoon)
    return "警報サーバーの証明書の期限が近づいています。管理者に更新を頼んでください。";
  return null;
}

/** 状態の欄に出すもの（どちらも null なら「読んでいます…」）。 */
export interface AlarmStatusShown {
  status: AlarmServerStatusView | null;
  issue: string | null;
}

export const ALARM_KEY_REAPPLY_TEXT =
  "起動のときに読む鍵を読めませんでした。資格情報ストアが直ったら「鍵を読み直して当て直す」を押してください（server の再起動か、設定の保存し直しでも直ります）。";

/** 「鍵を読み直して当て直す」を出す状態か（鍵を読めなかった・無かった）。 */
export function offersAlarmKeyReapply(state: AlarmMirrorState): boolean {
  return state === "alarm_key_unreadable" || state === "alarm_key_missing";
}

export const ALARM_STATUS_OTHER_CONNECTION_TEXT =
  "読んだ状態は今の接続のものではありませんでした。「状態を読み直す」を押してください。";

/**
 * 警報サーバーの状態の読み取り（#480 P6b-2a）。出している接続の id と違う接続の
 * 状態（前の接続の「受信中」や証明書の期限）を出さないため、
 * - 接続が変わったら（保存・消す）出している状態を消し、読みかけの答えを捨てる。
 * - 答えは最後に頼んだ読み取りのもので、かつ `connectionId`（と写しの接続の id）が
 *   出している接続の id と同じときだけ出す。
 * - 読めなかったときは誤りを出す（前の状態を残さない）。
 */
export function createAlarmStatusReader(
  read: () => Promise<AlarmServerStatusView>,
  show: (shown: AlarmStatusShown) => void,
) {
  let request = 0;
  // undefined: 設定をまだ読めていない（比べる id が無い）。
  let connectionId: string | null | undefined;
  const clear = () => show({ status: null, issue: null });
  return {
    /** 出している接続の id を伝える。変わったら状態を消す。 */
    setConnection(id: string | null) {
      if (id === connectionId) return;
      connectionId = id;
      request += 1;
      clear();
    },
    /** 節を閉じたとき。読みかけの答えも捨てる。 */
    reset() {
      connectionId = undefined;
      request += 1;
      clear();
    },
    async read(): Promise<void> {
      const mine = ++request;
      const expected = connectionId;
      try {
        const next = await read();
        if (mine !== request) return;
        if (
          expected !== undefined &&
          ((next.connectionId ?? null) !== expected ||
            (next.mirror.connectionId ?? null) !== expected)
        ) {
          show({ status: null, issue: ALARM_STATUS_OTHER_CONNECTION_TEXT });
          return;
        }
        show({ status: next, issue: null });
      } catch (error) {
        if (mine !== request) return;
        show({ status: null, issue: alarmSettingErrorText(error) });
      }
    },
  };
}

export interface AlarmServerDraft {
  url: string;
  fingerprint: string;
  readKey: string;
}

export function alarmServerDraftOf(view: AlarmSettingView): AlarmServerDraft {
  return {
    url: view.server?.url ?? "",
    fingerprint: view.server?.certificateFingerprint ?? "",
    readKey: "",
  };
}

/** https の URL か（指紋の欄を出す・求める）。 */
export function needsFingerprint(url: string): boolean {
  return url.trim().toLowerCase().startsWith("https:");
}

/**
 * 下書きから保存の引数を作る。URL の細かい規則（IP アドレス・loopback）は host が
 * 確かめる。http のときは指紋を送らない。
 */
export function alarmServerFromDraft(
  draft: AlarmServerDraft,
):
  | { issue: string }
  | { url: string; certificateFingerprint: string | null; readKey: string } {
  const url = draft.url.trim();
  if (!url) return { issue: "警報サーバーの URL を入れてください。" };
  const https = needsFingerprint(url);
  const fingerprint = draft.fingerprint.trim();
  if (https && !fingerprint)
    return {
      issue:
        "別の PC の警報サーバー（https）は証明書の指紋が要ります。管理者に `banto-alarm-server tls-fingerprint` の値を聞いて入れてください。",
    };
  if (!draft.readKey)
    return {
      issue:
        "読む鍵を入れてください（保存のたびに接続の id が新しくなるので、毎回入れます）。",
    };
  return {
    url,
    certificateFingerprint: https ? fingerprint : null,
    readKey: draft.readKey,
  };
}

function errorCode(error: unknown): string {
  if (typeof error === "object" && error && "code" in error)
    return String((error as { code: unknown }).code);
  return typeof error === "string" ? error : "";
}

/** 「鍵を読み直して当て直す」の誤りの文（設定は変えていない）。 */
export function alarmKeyReapplyErrorText(error: unknown): string {
  if (errorCode(error) === "storage_failed")
    return "まだ読む鍵を資格情報ストアから読めません。ストアが直ってからもう一度押してください。設定は変えていません。";
  return alarmSettingErrorText(error);
}

/** 警報サーバーの設定の操作の誤りの文（どれも何も変えていない）。 */
export function alarmSettingErrorText(error: unknown): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  switch (code) {
    case "invalid_setting":
      return "URL は、同じ PC なら http://127.0.0.1:<ポート>、別の PC なら https://<IP アドレス>:<ポート> と証明書の指紋で入れてください（ホスト名・localhost は使えません）。読む鍵は空白を含まない文字です。";
    case "storage_failed":
      return "保存できませんでした（資格情報ストアか server の置き場に書けません）。設定は変えていません。";
    case "profile_corrupt":
      return "警報サーバーの設定のファイルを読めません。server の置き場の alarm-server.json を確かめてください。";
    case "not_embedded":
      return "この端末は server を動かしていません。警報サーバーの設定は server の端末で行います。";
    case "server_stopped":
      return "server は停止しました。";
    case "editorOnly":
      return "警報サーバーの設定は Editor でだけ変えられます。";
    default:
      return `警報サーバーの設定を扱えませんでした（${code || String(error)}）。`;
  }
}
