/**
 * host 1 の server の状態と接続の設定（docs/design/runtime/scada-server-core.md
 * §3 の 4・12、S9b-2b）。Tauri の `server_status`（両方の窓）と
 * `server_connection_get`／`server_connection_set`（Editor だけ）の形と、上端の
 * 表示・状態の窓の文を決める純関数。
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

export interface ServerHost {
  status(): Promise<TerminalServerStatus>;
}

export interface ServerSettingsHost {
  get(): Promise<ConnectionSettingView>;
  set(setting: ConnectionSetting): Promise<void>;
}

export function createServerHost(invoke: Invoke): ServerHost {
  return { status: () => invoke<TerminalServerStatus>("server_status") };
}

export function createServerSettingsHost(invoke: Invoke): ServerSettingsHost {
  return {
    get: () => invoke<ConnectionSettingView>("server_connection_get"),
    set: async (setting) => {
      await invoke("server_connection_set", { setting });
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
    "server へ接続しています。server のサービスへの接続は、この版ではまだできません。",
  not_registered:
    "この端末は server に登録されていません。server の端末で出した登録の符号で登録してください。",
  unknown_terminal:
    "server がこの端末の鍵を受け付けません（失効）。server の端末で新しい登録の符号を出し、登録し直してください。",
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
  const code =
    typeof error === "object" && error && "code" in error
      ? String((error as { code: unknown }).code)
      : typeof error === "string"
        ? error
        : "";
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
