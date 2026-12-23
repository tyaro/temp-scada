/**
 * scada-server の警報の写しが今の状態でない理由の文（#480 P6b-2c、警報サーバー接続の
 * 設計 §5.1「理由を 2 段に分ける」）。
 *
 * feed（`server-alarm-feed.ts`）は理由を段の接頭辞つきの名前で Engine の `unavailable`・
 * `status` に載せる（暫定 Engine の `disconnected` などと混ざらないため）:
 * - `terminal.*`: この端末が scada-server に届かない・写しを取り直している。
 * - `server.*`: scada-server が警報サーバーに届かない・信用できない（`MirrorState`、
 *   `crates/scada-server/src/alarm_server/mirror.rs`）。最終受信の時刻を添える。
 * - `engine.*`: 警報サーバーの Engine が評価できない（`EngineUnavailableReason`、
 *   `crates/scada-server/src/alarm_server/wire.rs`）。
 * 表に無い名前は名前のまま出す（上流が理由を足したとき）。
 */

import type { DisplayLocale } from "./localization.svelte";
import * as m from "./paraglide/messages.js";

export type ServerAlarmReasonLevel = "terminal" | "sync" | "server" | "engine";

/** 1 段目の文。 */
export const SERVER_ALARM_LEVEL_TEXT: Readonly<
  Record<ServerAlarmReasonLevel, string>
> = {
  terminal: "scada-server に接続できません",
  sync: "この端末で警報の写しを取り直しています",
  server: "scada-server から警報サーバーに届きません",
  engine: "警報サーバーが監視できていません",
};

const LEVEL_TEXT_EN: typeof SERVER_ALARM_LEVEL_TEXT = {
  terminal: "scada-server cannot be reached",
  sync: "this terminal is reading the alarms again",
  server: "scada-server cannot reach the alarm server",
  engine: "the alarm server is not monitoring",
};

/** 2 段目の文（1 段目だけで足りるものは null）。 */
export const SERVER_ALARM_REASONS: Readonly<
  Record<
    string,
    { readonly level: ServerAlarmReasonLevel; readonly detail: string | null }
  >
> = {
  // 端末 → scada-server（端末の host の `connected`・`Awaiting`）。
  "terminal.serverUnreachable": { level: "terminal", detail: null },
  "terminal.connecting": {
    level: "sync",
    detail: "scada-server の写しを待っています",
  },
  "terminal.reconnecting": {
    level: "sync",
    detail: "scada-server とつなぎ直しています",
  },
  "terminal.resyncing": {
    level: "sync",
    detail: "この端末で知らせを取りこぼしたため取り直しています",
  },
  // scada-server → 警報サーバー（`MirrorState`）。
  "server.notConfigured": {
    level: "server",
    detail: "警報サーバーの設定がありません",
  },
  "server.invalidSetting": {
    level: "server",
    detail: "警報サーバーの接続の設定が正しくありません",
  },
  "server.connecting": {
    level: "server",
    detail: "警報サーバーへ接続しています",
  },
  "server.awaitingSnapshot": {
    level: "server",
    detail: "警報サーバーの最初の状態を待っています",
  },
  "server.live": { level: "server", detail: "写しを更新しています" },
  "server.stale": {
    level: "server",
    detail: "警報サーバーからの受信が途絶えました（つなぎ直しています）",
  },
  "server.disconnected": {
    level: "server",
    detail: "警報サーバーとの接続が切れました（つなぎ直しています）",
  },
  "server.resyncing": {
    level: "server",
    detail: "警報サーバーの状態を取り直しています",
  },
  "server.unreachable": {
    level: "server",
    detail: "警報サーバーが応答しません（つなぎ直しています）",
  },
  "server.definitionsMismatch": {
    level: "server",
    detail: "適用中の定義を照らし合わせています",
  },
  "server.certificateMismatch": {
    level: "server",
    detail: "警報サーバーの証明書が変わりました",
  },
  "server.alarmKeyInvalid": {
    level: "server",
    detail: "警報サーバーの読む鍵が無効です",
  },
  "server.alarmKeyMissing": {
    level: "server",
    detail: "警報サーバーの読む鍵がありません（設定を保存し直してください）",
  },
  "server.alarmKeyUnreadable": {
    level: "server",
    detail: "警報サーバーの読む鍵を読み出せません",
  },
  "server.alarmHubMismatch": {
    level: "server",
    detail: "警報サーバーは別の設備（Hub）用です",
  },
  // 警報サーバーの Engine（`EngineUnavailableReason`）。
  "engine.disconnected": {
    level: "engine",
    detail: "警報サーバーが Hub に接続していません",
  },
  "engine.receiveLost": {
    level: "engine",
    detail: "警報サーバーが Hub から受信できていません",
  },
  "engine.hubMismatch": {
    level: "engine",
    detail: "警報サーバーの接続先の Hub が違います",
  },
  "engine.unknown": { level: "engine", detail: null },
};

/** 2 段目の文の英語（`SERVER_ALARM_REASONS` で文のある名前すべて）。 */
export const SERVER_ALARM_DETAILS_EN: Readonly<Record<string, string>> = {
  "terminal.connecting": "waiting for the alarms from scada-server",
  "terminal.reconnecting": "reconnecting to scada-server",
  "terminal.resyncing":
    "this terminal missed alarm changes and is reading them again",
  "server.notConfigured": "no alarm server is set",
  "server.invalidSetting": "the alarm server connection setting is not valid",
  "server.connecting": "connecting to the alarm server",
  "server.awaitingSnapshot": "waiting for the first status of the alarm server",
  "server.live": "updating the alarms",
  "server.stale": "nothing received from the alarm server (reconnecting)",
  "server.disconnected":
    "the connection to the alarm server was lost (reconnecting)",
  "server.resyncing": "reading the status of the alarm server again",
  "server.unreachable": "the alarm server does not answer (reconnecting)",
  "server.definitionsMismatch": "checking the applied definitions",
  "server.certificateMismatch": "the certificate of the alarm server changed",
  "server.alarmKeyInvalid": "the read key of the alarm server is not valid",
  "server.alarmKeyMissing":
    "there is no read key for the alarm server (save the settings again)",
  "server.alarmKeyUnreadable":
    "the read key of the alarm server cannot be read",
  "server.alarmHubMismatch":
    "the alarm server is for another installation (Hub)",
  "engine.disconnected": "the alarm server is not connected to the Hub",
  "engine.receiveLost": "the alarm server receives nothing from the Hub",
  "engine.hubMismatch": "the alarm server is connected to another Hub",
};

/** feed の出す理由の名前か（表に無い `server.*` なども含む）。 */
export function isServerAlarmReason(key: string): boolean {
  return /^(terminal|server|engine)\./.test(key);
}

/**
 * 理由の文。`server.*` は最終受信の時刻を添える（§5.1）。表に無い名前は名前のまま。
 */
export function serverAlarmReasonText(
  key: string,
  lastReceivedMs: number | null = null,
  locale: DisplayLocale = "ja",
): string {
  const entry = Object.hasOwn(SERVER_ALARM_REASONS, key)
    ? SERVER_ALARM_REASONS[key]
    : null;
  if (!entry) return key;
  const text = levelText(entry.level, locale);
  const head =
    entry.level === "server" && lastReceivedMs !== null
      ? m.alarm_last_received(
          { text, time: clockOf(lastReceivedMs) },
          { locale },
        )
      : text;
  const detail = locale === "en" ? SERVER_ALARM_DETAILS_EN[key] : entry.detail;
  return detail ? `${head}: ${detail}` : head;
}

const levelText = (level: ServerAlarmReasonLevel, locale: DisplayLocale) =>
  (locale === "en" ? LEVEL_TEXT_EN : SERVER_ALARM_LEVEL_TEXT)[level];

/** 時刻 `HH:mm:ss`（ローカル時刻）。 */
function clockOf(ms: number): string {
  const date = new Date(ms);
  const two = (value: number) => String(value).padStart(2, "0");
  return `${two(date.getHours())}:${two(date.getMinutes())}:${two(date.getSeconds())}`;
}

/** 1 段目の文だけ（上端の短い表示）。表に無い名前は null。 */
export function serverAlarmReasonHeading(
  key: string,
  locale: DisplayLocale = "ja",
): string | null {
  return Object.hasOwn(SERVER_ALARM_REASONS, key)
    ? levelText(SERVER_ALARM_REASONS[key].level, locale)
    : null;
}
