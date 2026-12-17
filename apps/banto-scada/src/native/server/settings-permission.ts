/**
 * server の設定の変更の権限（docs/design/runtime/server-settings-permission.md）。
 * 初期設定ではログイン不要、運用では管理者だけ。決めるのは host で、断った理由を
 * 文字列で返す（server 自身の誤りは `{ code, message }` なので区別できる）。
 */

/** 管理者でないときに、変更の欄へ出す案内。 */
export const SERVER_SETTINGS_ADMIN_TEXT =
  "変更できるのは管理者だけです。変更するには、管理者でログインしてください。";

const REFUSED: Record<string, string> = {
  unauthorized:
    "server の設定の変更には、管理者のログインが必要です。変更していません。",
  forbidden: "server の設定を変更できるのは管理者だけです。変更していません。",
  auth_unavailable: "認証の状態を確かめられないため、変更していません。",
  auth_failed: "認証の状態を確かめられないため、変更していません。",
  auth_phase_unavailable:
    "運用への移行が終わっていないため、変更していません。",
  auth_changed:
    "操作の途中でログインの状態が変わったため、変更していません。確かめてから、もう一度操作してください。",
  recovery_server_answers:
    "接続先の server は、この端末の登録を受け付けています。この端末の管理者の確認では変えられません。管理者でログインしてください（ログインできないときは、アプリを起動し直すか、server か Hub の状態を確かめてください）。変更していません。",
  recovery_unclear:
    "接続が壊れているのかを確かめられないため、変更していません。server の状態を確かめてから、もう一度操作してください。",
  recovery_not_shared:
    "server を動かす端末では、この端末の管理者の確認では変えられません。管理者でログインしてください。変更していません。",
  recovery_credentials:
    "この端末の管理者の名前かパスワードが違います（管理者でない利用者も使えません）。変更していません。",
};

/** 権限で断られた理由（何も変えていない）。ほかの誤りなら null。 */
export function serverSettingsRefusedText(error: unknown): string | null {
  return typeof error === "string" ? (REFUSED[error] ?? null) : null;
}

/**
 * 共有の端末が server に届かず、誰もログインできないときの、この端末の管理者の確認
 * （設計 §4）。操作 1 回（申し込みは申請から登録まで）だけに効き、ログインはしない。
 */
export interface Recovery {
  username: string;
  password: string;
}

type Invoke = <T>(
  command: string,
  args?: Record<string, unknown>,
) => Promise<T>;

/**
 * 権限で断られたら `refused` を呼ぶ `invoke`。画面の知っているログインの状態が
 * 古いので、読み直して釦を合わせる。
 */
export function watchRefusals(invoke: Invoke, refused: () => void): Invoke {
  return async <T>(command: string, args?: Record<string, unknown>) => {
    try {
      return await invoke<T>(command, args);
    } catch (error) {
      if (serverSettingsRefusedText(error)) refused();
      throw error;
    }
  };
}
