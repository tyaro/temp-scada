/**
 * Hub の DB 操作専用キーの登録（S10b B3-2、server-automation 設計 §4.5）。バッチ記録を
 * Hub の DB Command で保存するための鍵で、読み用・書込み用とは別。登録の引数で一度だけ
 * host（`src-tauri/src/db_key.rs`）へ渡し、画面へは戻らない。
 */
import { serverSettingsRefusedText } from "../server/settings-permission";

export interface DbKeyStatus {
  /** 登録済みの鍵の相手。無ければ null。 */
  registered: { endpoint: string; hubId: string } | null;
  /** server が今つながっている Hub。 */
  hubId: string | null;
  /** 今の Hub への記録に使えるか。 */
  usable: boolean;
}

export interface DbKeyRegistered {
  status: DbKeyStatus;
  /** この鍵で読める DB Command の名前。 */
  commands: string[];
}

export interface DbKeyPort {
  read(): Promise<DbKeyStatus>;
  register(secret: string): Promise<DbKeyRegistered>;
  remove(): Promise<DbKeyStatus>;
}

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;

export function dbKeyPort(invoke: Invoke): DbKeyPort {
  return {
    read: () => invoke("server_db_key") as Promise<DbKeyStatus>,
    register: (secret) =>
      invoke("server_db_key_register", { secret }) as Promise<DbKeyRegistered>,
    remove: () => invoke("server_db_key_delete") as Promise<DbKeyStatus>,
  };
}

export function dbKeyStatusText(status: DbKeyStatus): string {
  if (!status.registered) return "未登録（バッチ記録の処理を適用できません）";
  if (status.usable) return "登録済み（今の Hub で使えます）";
  return status.hubId
    ? "登録済みですが、今の Hub のものではありません（今の Hub の鍵を登録し直してください）"
    : "登録済み（Hub につながっていません）";
}

export function dbKeyRegisteredText(commands: readonly string[]): string {
  return commands.length
    ? `登録しました。使える DB Command: ${commands.join("、")}`
    : "登録しましたが、この鍵で使える DB Command がありません。Hub の管理画面で、鍵に許可を付けてください。";
}

const ERRORS: Record<string, string> = {
  not_embedded:
    "この端末は server を動かしていません。鍵は、server を動かす端末の Editor で登録してください。",
  no_hub:
    "server が Hub につながっていないか、途中で切り替わりました。Hub の接続を確かめてください。",
  invalid_secret:
    "DB 操作専用キーの形ではありません。Hub の管理画面で発行した、bdb_ で始まる鍵をそのまま入れてください。",
  db_hub_not_local:
    "Hub が別の PC にあるため、使えません。今の版でバッチ記録ができるのは、Hub と同じ PC で server を動かすときだけです。",
  db_key_changed:
    "Hub に確かめている間に、別の操作で鍵が登録し直されたか削除されたため、登録していません。「読み直す」で今の状態を確かめてください。",
  db_key_refused:
    "Hub がこの鍵を受け付けません。失効していないか、別の Hub の鍵でないかを確かめてください。",
  db_unsupported: "この Hub は DB Command に対応していません。",
  hub_unreachable: "Hub から答えがありません。Hub の接続を確かめてください。",
  db_unavailable:
    "Hub が今は答えられません。Hub の状態を確かめて、もう一度操作してください。",
  key_store: "この PC の資格情報ストアを使えません。",
};

/** `kept` は、断られたときに変わらず残るもの。 */
export function dbKeyErrorText(error: unknown, kept = ""): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code =
    typeof error === "object" && error !== null && "code" in error
      ? String((error as { code: unknown }).code)
      : String(error);
  // 別の操作で変わったときは、何が残っているかを言えない。
  const rest = code === "db_key_changed" ? "" : kept;
  return `${ERRORS[code] ?? `操作できませんでした（${code}）。`}${rest}`;
}
