/**
 * Editor から保存済みの Hub の記録を運用（server）に適用する操作（PR-E2、
 * docs/design/runtime/scada-server-terminal-connection.md §7.1 の 5「E2 で
 * 決めたこと」）。Tauri の `server_hub_applied`・`server_hub_apply`（Editor
 * だけ）の形と、Hub の接続の窓に出す文を決める純関数。
 *
 * Editor の「接続」は Hub を試して記録を保存するだけで、server の読み手・
 * 書き手は前に適用した Hub のまま（PR-R3・PR-E1）。保存済みと適用済みが
 * 違うときだけ「運用に適用」を出す。鍵は受け取らない（接続先だけ）。
 */

import type { Invoke } from "./server-status";

/** server が今使っている Hub と、保存済みの Hub（接続先だけ）。 */
export interface HubApplyView {
  /** server の読み手・書き手の先。適用していなければ null。 */
  appliedEndpoint: string | null;
  /** 保存済みの記録の接続先。無ければ null。 */
  savedEndpoint: string | null;
  /** 登録済みの書き用キーの接続先。無ければ null。 */
  writeKeyEndpoint: string | null;
  /**
   * 保存済みの記録（接続先と読み用キー）が server の使う写しと同じか。鍵は
   * Rust の中で比べ、ここには真偽だけが届く。
   */
  savedMatchesApplied: boolean;
  /**
   * 保存済みの記録の不透明な印（接続先と読み用キーから Rust の中で作る。
   * 鍵は含まず、鍵を推測できない）。無ければ null。適用の命令に添えて、
   * 確かめた記録のまま適用する。
   */
  savedToken: string | null;
}

export interface HubApplyHost {
  applied(): Promise<HubApplyView>;
  /** 確認を開いたときの `savedToken` を渡す（違えば `saved_hub_changed`）。 */
  apply(savedToken: string): Promise<HubApplyView>;
}

export function createHubApplyHost(invoke: Invoke): HubApplyHost {
  return {
    applied: () => invoke<HubApplyView>("server_hub_applied"),
    apply: (savedToken) =>
      invoke<HubApplyView>("server_hub_apply", { savedToken }),
  };
}

/** 保存済みの記録があり、適用済みと違う（「運用に適用」を出す）。 */
export function hubApplyNeeded(view: HubApplyView | null | undefined): boolean {
  return !!view && !!view.savedEndpoint && !view.savedMatchesApplied;
}

/** 接続先は同じで、読み用キーなどの記録だけが違う（番地は替わらない）。 */
export function hubApplyKeyOnly(view: HubApplyView): boolean {
  return (
    !!view.savedEndpoint &&
    !view.savedMatchesApplied &&
    view.savedEndpoint === view.appliedEndpoint
  );
}

/**
 * 適用の後に書けなくなる見込み: 登録済みの書き用キーが保存済みの接続先の
 * ものでない（server の書き手が作れず `no_writer`）。書込みの止め
 * （stopped など）はここでは見ない。
 */
export function writeKeyMissing(view: HubApplyView): boolean {
  return !!view.savedEndpoint && view.writeKeyEndpoint !== view.savedEndpoint;
}

export const WRITE_KEY_MISSING_TEXT =
  "この Hub に合う書き用キーが登録されていません。適用の後は、Runtime の端末設定で書き用キーを登録するまで書けません（no_writer）。";

/** 差の説明（窓の中）。 */
export function hubApplyDiffText(view: HubApplyView): string {
  if (hubApplyKeyOnly(view))
    return `保存済みの記録（読み用キー）が運用に適用済みのものと違います。接続先は同じ ${view.savedEndpoint} ですが、運用（server）は前の記録のまま読んでいます。`;
  const applied = view.appliedEndpoint ?? "なし";
  return `運用（server）は ${applied} を使っています。保存済みの接続先 ${view.savedEndpoint ?? "なし"} はまだ運用に適用されていません。`;
}

/** 確認の小窓の本文。 */
export function hubApplyConfirmText(view: HubApplyView): string {
  const lines = [
    hubApplyKeyOnly(view)
      ? "server の読取りと書込みの先は同じ Hub のまま、新しい記録で読み直します。"
      : `server の読取りと書込みの先が ${view.savedEndpoint ?? ""} に替わります。`,
    "共有の端末の表示と書込みもこの Hub に替わります。",
    "切替の間は書けません。確かめ中の書込みの確認は閉じます（R5）。",
  ];
  if (writeKeyMissing(view)) lines.push("", WRITE_KEY_MISSING_TEXT);
  return lines.join("\n");
}

/**
 * Hub の変更（接続先の変更・読み用キーの取り直し・運用への適用）を権限で
 * 断られた理由と、接続先が応答しないので始めなかった理由。どちらも今の接続は
 * そのまま続く。ほかの理由なら null。
 */
export function hubChangeRefusedText(reason: unknown): string | null {
  switch (reason) {
    case "unauthorized":
      return "Hub の変更には、管理者のログインが必要です。変更していません。";
    case "forbidden":
      return "Hub を変更できるのは管理者だけです。変更していません。";
    case "auth_unavailable":
    case "auth_failed":
      return "認証の状態を確かめられないため、Hub を変更していません。";
    case "auth_phase_unavailable":
      return "運用への移行が終わっていないため、Hub を変更していません。";
    case "auth_changed":
      return "操作の途中でログインの状態が変わったため、Hub を変更していません。確かめてから、もう一度操作してください。";
    case "hub_no_answer":
      return "入力した接続先から応答がないため、変更していません。今の接続はそのままです。";
    default:
      return null;
  }
}

/** 管理者でないときに、Hub の接続の窓へ出す案内。 */
export const HUB_CHANGE_ADMIN_TEXT =
  "接続先の変更・キーの取り直し・運用への適用は、管理者だけが行えます。「接続」は、保存済みの接続先とキーで接続します。";

/** 適用しなかった理由（命令の答え）。 */
export function hubApplyReasonText(reason: unknown): string {
  const refused = hubChangeRefusedText(reason);
  if (refused) return refused;
  switch (reason) {
    case "no_server":
      return "この端末は server を持たないため、運用に適用できません。";
    case "no_saved_hub":
      return "保存済みの Hub の接続先が無いため、適用しませんでした。";
    case "saved_hub_unreadable":
      return "保存済みの Hub の記録を読めないため、適用しませんでした。";
    case "saved_hub_changed":
      return "確認の間に保存済みの Hub の記録が替わりました。適用していません。表示を確かめ直してください。";
    case "editorOnly":
      return "運用への適用は Editor だけで行えます。";
    default:
      return `運用に適用できませんでした（${String(reason)}）。`;
  }
}

/** 適用した結果の文。 */
export function hubAppliedText(view: HubApplyView): string {
  const done = `運用に適用しました: ${view.appliedEndpoint ?? "なし"}`;
  return writeKeyMissing(view)
    ? `${done}。書き用キーが無いため、書込みはできません。`
    : done;
}
