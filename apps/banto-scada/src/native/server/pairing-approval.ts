/**
 * server の端末の承認の画面（段階 3 A3、server と端末の接続の設計 §5.3・§5.4.7）の
 * 表示の形と文。Tauri の `server_pairings`（両方の窓）・`server_pairing_approve`・
 * `server_pairing_refuse`（Editor だけ）の答えを、画面の文に替える。
 *
 * 承認・拒否は画面に出した申し込みの `pairingId` を渡す。core はその申し込みだけに
 * 効かせ、終わった・差し替わった申し込みなら何も変えずに誤りで答える（古い画面の
 * 操作が別の申し込みに効かない）。
 */
import type { DisplayLocale } from "../../lib/localization.svelte";
import * as m from "../../lib/paraglide/messages.js";
import { serverSettingsRefusedText } from "./settings-permission";
import {
  formatPairingNumber,
  type PairingServerState,
  type Revocation,
} from "./server-status";

/** `server_pairings` の 1 行（Rust の `PendingPairing`）。 */
export interface PendingPairing {
  pairingId: string;
  terminalName: string;
  /** 接続元のアドレス（loopback は `127.0.0.1`）。 */
  peer: string;
  /** 0 を前に補った 6 桁。明かしの前は空。 */
  number: string;
  state: PairingServerState;
  /** 端末の利用者が「一致」を押したか。 */
  terminalConfirmed: boolean;
  /** 読んだ時点の残りの秒。 */
  secondsLeft: number;
  /** 同じ名前の有効な端末が既に登録されている（作り直しの古い登録）。 */
  nameRegistered: boolean;
}

/** 読んだ時刻を添えた一覧の 1 行（残りの秒を画面の時計で数え直す）。 */
export interface ShownPairing extends PendingPairing {
  readAtMs: number;
}

export function shownPairings(
  list: PendingPairing[],
  readAtMs: number,
): ShownPairing[] {
  return list.map((p) => ({ ...p, readAtMs }));
}

/** 読んだ時刻から数えた、今の残りの秒（0 未満にしない）。 */
export function secondsLeftAt(p: ShownPairing, nowMs: number): number {
  const passed = Math.floor(Math.max(0, nowMs - p.readAtMs) / 1000);
  return Math.max(0, p.secondsLeft - passed);
}

/** 残りの秒の文（「残り 1:05」）。0 なら「時間切れ」。 */
export function secondsLeftText(seconds: number): string {
  if (seconds <= 0) return "時間切れ";
  const m = Math.floor(seconds / 60);
  const s = String(seconds % 60).padStart(2, "0");
  return `残り ${m}:${s}`;
}

/**
 * 画面に出す番号（「123 456」）。明かし待ち（番号がまだ決まらない）なら null で、
 * 番号を出さない。
 */
export function pairingNumberShown(p: PendingPairing): string | null {
  if (p.state === "awaiting_reveal" || !/^\d{6}$/.test(p.number)) return null;
  return formatPairingNumber(p.number);
}

/**
 * 承認を押せるか: 承認待ちで、番号を出せて、時間が残っている。明かし待ち・承認済み・
 * 時間切れは押せない。
 */
export function canApprove(p: PendingPairing, secondsLeft: number): boolean {
  return (
    p.state === "awaiting_approval" &&
    pairingNumberShown(p) !== null &&
    secondsLeft > 0
  );
}

/** 拒否を押せるか（承認済みでも、端末の一致の前なら拒否できる）。 */
export function canRefuse(p: PendingPairing, secondsLeft: number): boolean {
  return (
    (p.state === "awaiting_approval" || p.state === "approved") &&
    secondsLeft > 0
  );
}

/** 一覧の状態の欄。 */
export function pairingStateText(p: PendingPairing): string {
  const terminal = p.terminalConfirmed
    ? "端末は一致を確認済み"
    : "端末の一致の確認待ち";
  switch (p.state) {
    case "awaiting_reveal":
      return "番号の準備中（承認できません）";
    case "awaiting_approval":
      return `承認待ち（${terminal}）`;
    case "approved":
      return `承認済み（${terminal}）`;
    default:
      return p.state;
  }
}

/** 同じ名前の端末が登録済みのときの注意（§5.4.7）。 */
export const NAME_REGISTERED_TEXT =
  "同じ名前の端末が登録済みです（作り直しなら古い方を失効してください）。";

/** 承認の小窓の問い（§5.3: 番号を見比べずに押させない）。 */
export const PAIRING_QUESTION = "端末の画面の番号と同じですか";

/**
 * 上端の「承認待ち n 件」。無ければ null。Runtime の窓では承認できないので
 * 「Editor で承認してください」と添える（§5.4.7）。
 */
export function pairingsWaitingText(
  count: number,
  editor: boolean,
  locale: DisplayLocale = "ja",
): string | null {
  if (count <= 0) return null;
  return editor
    ? m.server_pairings({ count }, { locale })
    : m.server_pairings_runtime({ count }, { locale });
}

/** 上端で数える申し込み（承認の判断を待つもの）。 */
export function waitingCount(list: PendingPairing[]): number {
  return list.filter((p) => p.state === "awaiting_approval").length;
}

function errorCode(error: unknown): string {
  if (typeof error === "string") return error;
  if (error && typeof error === "object" && "code" in error)
    return String((error as { code: unknown }).code);
  return "";
}

/** 承認・拒否・一覧の誤りの文。 */
export function pairingErrorText(
  operation: "approve" | "refuse" | "list",
  error: unknown,
): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  switch (code) {
    case "pairing_unknown":
      return "この申し込みはもうありません（端末の中止・申し込み直し・拒否の後）。一覧を確かめてください。";
    case "pairing_expired":
      return "時間切れです。端末で申し込み直すと新しい番号になります。";
    case "pairing_refused":
      return "この申し込みは拒否済みです。";
    case "pairing_mismatch":
      return "端末の確かめで証明書が合いませんでした。この申し込みは終わりました。";
    case "invalid_request":
      return operation === "approve"
        ? "この申し込みはまだ承認できる段階ではありません。"
        : "この申し込みは今は拒否できません。";
    case "record_failed":
      return "端末の記録（terminal-log.db）に書けないため、承認できません。server の置き場を確かめてください。";
    case "auth_unavailable":
      return "運用のフェーズでは承認・拒否できません（認証の再開までは開発・初期設定のフェーズでだけ行えます）。";
    case "storage_failed":
      return "server の置き場を読み書きできませんでした。";
    case "not_embedded":
      return "この端末は server を動かしていません。承認は server の端末で行います。";
    case "server_stopped":
      return "server は停止しました。";
    case "editorOnly":
      return "承認・拒否は Editor でだけできます。";
    default:
      return `操作できませんでした（${code || String(error)}）。`;
  }
}

/**
 * 失効の答えの文（#527・#530 オーナー）。失効はどれでも効いている。
 * `settlesAtStart` は、記録が確定の無い試みの行を実際に持つと確かめられた
 * ときだけで、次の起動の照合の対象になる（照合が成功するまでは保証しない）。
 * それ以外の `logged: false`（未記録の印つき・A1 より前の版での失効・記録を
 * 照会できない）は見分けられないので、確認できないとだけ言う。
 */
export function revocationText(r: Revocation): string {
  if (r.logged) return "失効しました。";
  return r.settlesAtStart
    ? "失効しました。監査記録は次の起動で照合します。"
    : "失効しました。監査記録は確認できません。";
}
