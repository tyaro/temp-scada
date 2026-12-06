/**
 * host 1 の server の状態と接続の設定（docs/design/runtime/scada-server-core.md
 * §3 の 4・6・12、S9b-2b・S9b-3b2）。Tauri の `server_status`・`server_terminals`
 * （両方の窓）と、`server_connection_get`／`server_connection_set`・
 * `server_register`・`server_enrollment_code_issue`・`server_terminal_revoke`
 * （Editor だけ）の形と、上端の表示・状態の窓の文を決める純関数。
 */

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
}

export type ConnectionSetting =
  { mode: "local" } | { mode: "shared"; url: string; serviceId: string };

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

/** `server_enrollment_code_issue` の答え。 */
export interface IssuedCode {
  code: string;
  expiresInSecs: number;
}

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
  /**
   * 共有の接続の状態・登録した端末の一覧が変わったときに呼ぶ（S9b-3b2、#486
   * オーナー: 窓を開かなくても上端が追う）。止める関数を返す。
   */
  onChange(handler: () => void): Promise<() => void>;
}

/** Editor だけの操作（接続の設定・登録・符号の発行・失効）。 */
export interface ServerSettingsHost {
  get(): Promise<ConnectionSettingView>;
  set(setting: ConnectionSetting): Promise<void>;
  /** この（共有の）端末を、server の端末で出した符号で登録する。 */
  register(code: string, name: string): Promise<{ terminalId: string }>;
  /** 登録の符号を出す（server の端末）。前の符号は使えなくなる。 */
  issueCode(): Promise<IssuedCode>;
  /** 登録した端末を失効させる（server の端末）。 */
  revoke(id: string): Promise<void>;
}

export function createServerHost(invoke: Invoke, listen: Listen): ServerHost {
  return {
    status: () => invoke<TerminalServerStatus>("server_status"),
    terminals: () => invoke<TerminalInfo[]>("server_terminals"),
    onChange: (handler) => listen(SERVER_STATUS_CHANGED_EVENT, handler),
  };
}

export function createServerSettingsHost(invoke: Invoke): ServerSettingsHost {
  return {
    get: () => invoke<ConnectionSettingView>("server_connection_get"),
    set: async (setting) => {
      await invoke("server_connection_set", { setting });
    },
    register: (code, name) =>
      invoke<{ terminalId: string }>("server_register", { code, name }),
    issueCode: () => invoke<IssuedCode>("server_enrollment_code_issue"),
    revoke: async (id) => {
      await invoke("server_terminal_revoke", { id });
    },
  };
}

export type BadgeVariant = "success" | "warning" | "danger" | "neutral";

/** 上端の表示（設計 §3 の 12: 「server: この端末」「接続中（名前）」「未接続」）。 */
export function serverBadge(
  status: TerminalServerStatus | null,
  failed: boolean,
): { label: string; variant: BadgeVariant } {
  if (failed) return { label: "server: 状態不明", variant: "warning" };
  if (!status) return { label: "server: 確認中", variant: "neutral" };
  switch (status.state) {
    case "embedded":
      return { label: "server: この端末", variant: "success" };
    case "connected":
      return {
        label: `server: 接続中（${targetName(status.target?.url)}）`,
        variant: "success",
      };
    case "disconnected":
      return { label: "server: 未接続", variant: "danger" };
    case "failed":
      return { label: "server: 起動できない", variant: "danger" };
  }
}

/** 接続先の URL のホスト（と既定でないポート）。読めなければ URL のまま。 */
export function targetName(url: string | undefined): string {
  if (!url) return "不明";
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
    "この端末は server に登録されていません。server の端末で出した登録の符号を、Editor の「server」の窓で入れて登録してください。",
  unknown_terminal:
    "server がこの端末の鍵を受け付けません（失効）。server の端末で新しい登録の符号を出し、Editor の「server」の窓で登録し直してください。",
  wrong_service:
    "接続先の server が設定の serviceId と違います。接続の設定を確かめてください。",
  unreachable: "server に届きません。届くようになれば自動で接続し直します。",
  invalid_setting:
    "この接続先には、この版では接続できません（別の PC の server へは TLS の経路の追加後）。",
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

/** 埋め込みの server が待ち受けられなかったとき（この端末では使える）。 */
export function listenErrorText(status: TerminalServerStatus): string | null {
  if (!status.listenError) return null;
  return "この端末の server は、他の端末からの接続を待ち受けていません（ポートが使用中など）。この端末では使えます。";
}

/** 使えない理由の文。知らない理由はコードをそのまま添える。 */
export function serverReasonText(status: TerminalServerStatus): string | null {
  if (status.state === "embedded" || status.state === "connected") return null;
  const reason = status.reason ?? "";
  return REASONS[reason] ?? `server を使えません（${reason || "理由不明"}）。`;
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

export function phaseText(phase: ServerStatusResponse["phase"]): string {
  return phase === "operational" ? "運用" : "開発・初期設定";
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
  serviceId: string;
}

export function draftOf(view: ConnectionSettingView): ConnectionDraft {
  const setting = view.setting;
  if (setting?.mode === "shared")
    return { mode: "shared", url: setting.url, serviceId: setting.serviceId };
  if (setting?.mode === "local")
    return { mode: "local", url: "", serviceId: "" };
  return { mode: null, url: "", serviceId: "" };
}

/**
 * 下書きから保存する設定を作る。host も同じ規則で検査する（URL は host の解析が正）。
 * ここでは空欄と serviceId の形だけを先に示す（serviceId の形が違うと host の
 * 引数の読込みで落ち、理由の文が出せないため）。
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
  if (!UUID.test(serviceId))
    return {
      issue:
        "serviceId は接続先の server の状態の窓に出る UUID（例: 0190a0b0-0000-7000-8000-000000000001）を入れてください。",
    };
  return {
    setting: { mode: "shared", url, serviceId: serviceId.toLowerCase() },
  };
}

/** `server_connection_set`・`server_connection_get` の誤りの文。 */
export function settingErrorText(error: unknown): string {
  const code = errorCode(error);
  switch (code) {
    case "invalid_setting":
      return "URL は http:// か https:// とホスト、任意のポートだけで入れてください（パス・利用者名は付けません）。";
    case "setting_missing":
      return "接続の設定がありません（一度設定した端末で消えています）。設定し直して保存してください。";
    case "setting_corrupt":
      return "接続の設定のファイルを読めません。設定し直して保存すると置き換えます。";
    case "storage_failed":
      return "接続の設定を保存できませんでした。";
    case "editorOnly":
      return "接続の設定は Editor でだけ変えられます。";
    default:
      return `接続の設定を扱えませんでした（${code || String(error)}）。`;
  }
}

/** 共有の端末で登録の欄を出すか（未登録・失効のとき）。 */
export function needsRegistration(
  status: TerminalServerStatus | null,
): boolean {
  return (
    status?.mode === "shared" &&
    status.state === "disconnected" &&
    (status.reason === "not_registered" || status.reason === "unknown_terminal")
  );
}

/** 端末の名前の上限（server の `MAX_TERMINAL_NAME_CHARS`）。 */
export const MAX_TERMINAL_NAME_CHARS = 64;

/** 登録の欄の入力の検査。host も同じ規則で検査する。 */
export function registrationIssue(code: string, name: string): string | null {
  if (!code.trim()) return "server の端末に出た登録の符号を入れてください。";
  const trimmed = name.trim();
  if (!trimmed)
    return "この端末の名前を入れてください（server の一覧と記録に出ます）。";
  if ([...trimmed].length > MAX_TERMINAL_NAME_CHARS)
    return `端末の名前は ${MAX_TERMINAL_NAME_CHARS} 文字までにしてください。`;
  return null;
}

function errorCode(error: unknown): string {
  if (typeof error === "object" && error && "code" in error)
    return String((error as { code: unknown }).code);
  return typeof error === "string" ? error : "";
}

function errorTerminal(error: unknown): string | null {
  if (typeof error === "object" && error && "terminalId" in error) {
    const id = (error as { terminalId: unknown }).terminalId;
    return typeof id === "string" ? id : null;
  }
  return null;
}

/** 登録の試みの文脈（時間切れの案内に、名前と試みた時刻を出す）。 */
export interface RegisterAttempt {
  name: string;
  atMs: number;
}

/**
 * 登録・符号の発行・失効・一覧の誤りの文。
 *
 * 登録の `unreachable` は、server の側で登録が確定して応答だけ失われた場合が
 * あるので「登録されなかった」と断定しない（#486 オーナー）。結果が分からない
 * ときは、この画面の情報（名前・分までの時刻・接続の無さ）を失効の根拠にさせず、
 * 失効させずに登録し直させる（同じ名前・同じ頃の正規の端末がありうる、#487
 * オーナー）。鍵を保存できなかったときは host が端末の id を返すので、その id の
 * 失効を案内する（こちらは server が返した id で断定できる）。
 */
export function operationErrorText(
  operation: "register" | "issue" | "revoke" | "list",
  error: unknown,
  attempt?: RegisterAttempt,
): string {
  const code = errorCode(error);
  const terminal = errorTerminal(error);
  switch (code) {
    case "unreachable":
      if (operation !== "register") return "server に届きませんでした。";
      return [
        "server から応答がありませんでした。server の側では登録が済み、応答だけが失われた場合があります。",
        "この画面の情報だけでは、どの登録が残ったかを決められません。失効させずに、新しい符号で登録してください（残った登録の鍵はどこにも保存されていないので、使われません）。",
        attempt
          ? `server の端末の「登録した端末」に、名前「${attempt.name}」で ${dateTimeText(attempt.atMs)} 頃（この端末の時計）の登録が見えても、同じ名前で同じ頃に登録した別の端末の場合があります（時刻は分まで、時計は端末ごと）。照会の参考に留め、それだけで失効させないでください。`
          : "",
      ].join("");
    case "already_registered":
      return `この端末はすでに登録されています${terminal ? `（端末の id ${terminal}）` : ""}。登録し直すときは、先に server の端末でこの端末を失効させてください。`;
    case "enrollment_refused":
      return "登録の符号が違うか、使用済み・期限切れ・出し直し・誤りの回数超えで使えません。server の端末で新しい符号を出してください。";
    case "invalid_request":
      return `端末の名前は 1〜${MAX_TERMINAL_NAME_CHARS} 文字で、改行などの制御文字を含めないでください。`;
    case "wrong_service":
      return "接続先の server が設定の serviceId と違います。符号は送っていません。接続の設定を確かめてください。";
    case "invalid_setting":
      return "この接続先には、この版では接続できません（符号は送っていません）。";
    case "not_embedded":
      return "この端末は server を動かしていません。登録の符号の発行・端末の一覧・失効は server の端末で行います。";
    case "unknown_terminal":
      return "その端末は server の一覧にありません。";
    case "storage_failed":
      if (operation !== "register")
        return "server の置き場を読み書きできませんでした。";
      return terminal
        ? `server には端末の id ${terminal} で登録されましたが、この端末の鍵を保存できませんでした。server の端末で、この id の端末を失効させてから登録し直してください。`
        : "この端末の鍵を保存できませんでした。server に登録が残ったかは分かりません。断定できないときは失効させず、新しい符号で登録してください。";
    case "server_stopped":
      return "server は停止しました。";
    case "editorOnly":
      return "この操作は Editor でだけできます。";
    default:
      return `操作できませんでした（${code || String(error)}）。`;
  }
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

/** 符号の期限（「14:05 まで（10 分）」）。 */
export function expiryText(issuedAtMs: number, expiresInSecs: number): string {
  const until = new Date(issuedAtMs + expiresInSecs * 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  const minutes = Math.round(expiresInSecs / 60);
  return `${pad(until.getHours())}:${pad(until.getMinutes())} まで（${minutes} 分）`;
}
