/**
 * 警報サーバーへの人のログインと、その ACK（#480 P6b-3、
 * docs/design/runtime/alarm-server-connection.md §6）。
 *
 * - I8 の ACK は SCADA の共通認証または許可済みの登録端末を使う。定義の適用は警報サーバーへログインする。
 * - トークンは端末の host のメモリだけにあり、webview には名前と権限だけが来る。
 * - ログインの後に ACK を自動で送らない。小窓を閉じたら写しを取り直し、操作員が
 *   もう一度押す。ACK・ログイン・ログアウトは送り直さない。
 */
import type { AlarmAckResult } from "./project-file-service";

/** host の `server_alarm_session` が返すログイン中の人（トークンは無い）。 */
export interface AlarmServerSession {
  readonly viewer?: boolean;
  readonly username: string;
  readonly canAck: boolean;
  readonly canDefine: boolean;
  readonly connectionId: string;
  /** host のログインの番号（ログインごとに増える）。ACK はこの番号を付けて送る。 */
  readonly generation: number;
}

/** ログインに要る権限（`alarm.ack`・`alarm.define`）。 */
export type AlarmLoginNeed = "ack" | "define" | "scada" | "viewer";

/** 警報サーバーのログインの口（server の写しの feed にだけある）。 */
export interface AlarmSessionPort {
  current(): Promise<AlarmServerSession | null>;
  /**
   * ACK の権限が無ければ host がすぐにログアウトし、`alarm_permission_denied` で断る。
   * `connectionId` はログインの小窓を開いたときの写しの接続。接続が変わっていれば
   * host と server が何も送らずに `alarm_connection_changed` で断る（#548 Codex）。
   * `need` は要る権限（ACK は `ack`、定義の適用は `define`。無ければ host が断る）。
   */
  login(
    username: string,
    password: string,
    connectionId: string,
    need?: AlarmLoginNeed,
  ): Promise<AlarmServerSession>;
  logout(): Promise<void>;
  /**
   * この窓がログインを見せ始める（一覧の窓を開いた）。返る関数で見せ終える。host は
   * 見せている窓を数え、最後の窓が閉じたらログアウトする（§6.1 Q3、#548 オーナー）。
   */
  watch(): Promise<() => void>;
  subscribe(
    change: (session: AlarmServerSession | null) => void,
  ): Promise<() => void>;
}

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;
type Listen = <T>(
  event: string,
  handler: (event: { payload: T }) => void,
) => Promise<() => void>;

export function alarmSessionPort(
  invoke: Invoke,
  listen: Listen,
): AlarmSessionPort {
  return {
    current: async () =>
      (await invoke("server_alarm_session")) as AlarmServerSession | null,
    login: async (username, password, connectionId, need = "ack") =>
      (await invoke("server_alarm_login", {
        connectionId,
        username,
        password,
        need,
      })) as AlarmServerSession,
    logout: async () => {
      await invoke("server_alarm_logout");
    },
    watch: async () => {
      const handle = await invoke("server_alarm_session_watch");
      let released = false;
      return () => {
        if (released) return;
        released = true;
        void invoke("server_alarm_session_unwatch", { handle }).catch(() => {});
      };
    },
    subscribe: (change) =>
      listen<AlarmServerSession | null>("server_alarm_session", (event) =>
        change(event.payload ?? null),
      ),
  };
}

/** server の誤り（`{code, message}`）の code。ほかの形は文字列のまま。 */
export function alarmErrorCode(error: unknown): string {
  if (
    error &&
    typeof error === "object" &&
    typeof (error as { code?: unknown }).code === "string"
  )
    return (error as { code: string }).code;
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return String(error);
}

/** 警報サーバーの ACK の 1 項目の結果（上流の名前）。 */
export interface ServerAckItemResult {
  readonly id: string;
  readonly occurrence: string;
  readonly recurrence: number;
  readonly result: string;
}

/** 結果の文（§6.2）。`accepted` は何も出さず写しの変化で示す。 */
const SERVER_ACK_RESULTS: Record<
  string,
  { kind: AlarmAckResult["result"]["kind"]; text: string }
> = {
  accepted: { kind: "accepted", text: "" },
  other_occurrence: {
    kind: "otherOccurrence",
    text: "別の回になっていました。もう一度確かめてください",
  },
  already_acknowledged: { kind: "alreadyAcked", text: "既に確認済みです" },
  not_found: {
    kind: "notFound",
    text: "警報が見つかりません（定義が変わりました）",
  },
  store_error: {
    kind: "historyUnavailable",
    text: "警報サーバーが履歴に書けないため確認できませんでした",
  },
  engine_stopped: {
    kind: "engineStopped",
    text: "定義が未適用か、判定が止まっています",
  },
  hub_mismatch: {
    kind: "failed",
    text: "警報サーバーが別の Hub を検出しています",
  },
  internal_error: { kind: "failed", text: "警報サーバーの内部の誤り" },
};

/** server の ACK の結果を一覧の結果へ。知らない結果は「結果不明」。 */
export function serverAckResultOf(row: ServerAckItemResult): AlarmAckResult {
  const known = Object.hasOwn(SERVER_ACK_RESULTS, row.result)
    ? SERVER_ACK_RESULTS[row.result]
    : { kind: "failed" as const, text: `結果不明（${row.result}）` };
  return {
    conditionId: row.id,
    result: { kind: known.kind, text: known.text },
  };
}

/** 要求ごと断られた ACK の文（§6.2）。 */
export function alarmServerAckRefusalText(code: string): string {
  switch (code) {
    case "alarm_session_expired":
      return "ログインが切れました。もう一度ログインしてから、最新の表示で ACK してください。";
    case "alarm_permission_denied":
      return "この利用者には権限がありません。";
    case "alarm_connection_changed":
      return "警報サーバーの接続が変わりました。表示とログインからやり直してください。";
    case "alarm_session_changed":
      return "ログインしている人が変わりました。表示とログインを確かめてから、もう一度押してください。";
    case "alarm_key_invalid":
      return "警報サーバーの API キーが無効です。管理者にキーの更新を依頼してください。";
    case "alarm_uncertain":
    case "alarm_unreachable":
    case "unreachable":
      return "結果不明です。最新の表示を確かめてから、必要ならもう一度押してください。";
    case "alarm_rejected":
      return "警報サーバーが ACK を受け付けませんでした。";
    case "alarm_not_configured":
      return "警報サーバーが設定されていません。";
    default:
      return `ACK できませんでした（${code}）。`;
  }
}

/** ログインの小窓の誤りの文（§6.1、§3.3）。 */
export function alarmLoginErrorText(
  code: string,
  need: AlarmLoginNeed = "ack",
): string {
  switch (code) {
    case "unknown_terminal":
      return "接続中の登録端末で操作してください。";
    case "invalid_setting":
      return "SCADA の共通認証設定か発行元の応答を確認できません。管理者に連絡してください。";
    case "alarm_login_failed":
      return "利用者名かパスワードが違います。";
    case "alarm_login_locked":
      return "ログインの失敗が続いたため、しばらく待ってからやり直してください。";
    case "alarm_permission_denied":
      if (need === "viewer") return "この端末は閲覧者として ACK できません。";
      return need === "define"
        ? "この利用者には警報の定義を適用する権限がありません。"
        : "この利用者には ACK の権限がありません。";
    case "alarm_session_changed":
      return "このログインの間に別のログインかログアウトがありました。ログインし直してください。";
    case "invalid_request":
      return "利用者名とパスワードを入れてください。";
    case "alarm_not_configured":
      return "警報サーバーが設定されていません。";
    case "alarm_unreachable":
    case "unreachable":
      if (need === "scada")
        return "共通認証に接続できません。接続を確認してから再度ログインしてください。";
      return "警報サーバーに届きませんでした。ログインできたか分からないため、もう一度ログインしてください。";
    case "alarm_certificate_mismatch":
      return "警報サーバーの証明書が設定と違います。";
    default:
      return `ログインできませんでした（${code}）。`;
  }
}

/** 「警報サーバー: ログイン中 〈名前〉」。 */
export function alarmSessionText(session: AlarmServerSession): string {
  return `警報サーバー: ログイン中 ${session.username}`;
}

/**
 * ACK を押したときにすること。ログインの口が無い feed（暫定 Engine）は今のまま送る。
 * ログインが無ければ小窓を出すだけで送らない（ログインの後も送らない）。
 */
export function alarmAckStep(
  port: AlarmSessionPort | undefined,
  session: AlarmServerSession | null,
): "send" | "login" | "denied" {
  if (!port) return "send";
  if (!session) return "login";
  return session.canAck ? "send" : "denied";
}
