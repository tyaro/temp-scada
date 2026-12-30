/**
 * バッチ記録を適用する前の確かめ（S10b B4-2、server-automation 設計 §4.5）。保存済みの
 * 定義を DB Command と照らし、タグを本番と同じ組で 1 回だけ読む。PLC にも DB にも書かない。
 * 確かめるのは host と server（`src-tauri/src/automation.rs`）で、ここは文にするだけ。
 */
import { serverSettingsRefusedText } from "../server/settings-permission";
import {
  savedRefusalText,
  type AutomationApplyError,
  type SavedRefusal,
} from "./automation-apply";

export interface BatchTrialGroup {
  tags: string[];
  problem?: string;
}
export interface BatchTrialValue {
  tag: string;
  /** 読めた組に無ければ無い。 */
  value?: number | boolean | string;
  /** 列に入るか。照合が合わないか、値が無ければ無い。 */
  fits?: boolean;
}
export interface BatchTrial {
  hubId: string;
  database:
    | {
        kind: "fits";
        contractVersion: string;
        /** 結果が分からないとき、自動で送り直してよい定義か。 */
        resend: boolean;
        recordName: string;
      }
    | { kind: "differs"; problems: string[] };
  read:
    | {
        kind: "read";
        groups: BatchTrialGroup[];
        batchId: BatchTrialValue;
        /** 定義の値の並び。 */
        values: BatchTrialValue[];
      }
    | { kind: "failed"; reason: string };
}
export type BatchTryAnswer =
  | { kind: "tried"; trial: BatchTrial }
  | { kind: "refused"; reason: SavedRefusal }
  | { kind: "rejected"; error: AutomationApplyError };

/** `projectDigest` は画面が見せた処理のファイル。今と違えば断られる。 */
export type BatchTry = (
  fileId: number,
  projectDigest: string,
  automationId: string,
) => Promise<BatchTryAnswer>;

export function resendText(resend: boolean): string {
  return resend
    ? "無人の送り直し: 認める。記録できたか分からないときは、同じ番号・同じ値で自動で送り直します。"
    : "無人の送り直し: 認めない。記録できたか分からないバッチは保留にし、Hub の DB 登録受付も止まることがあります。無人で続けるには、Hub の DB Command の定義で認めてから、適用し直してください。";
}

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;

export function batchTry(invoke: Invoke): BatchTry {
  return (fileId, projectDigest, automationId) =>
    invoke("server_automation_batch_try", {
      fileId,
      projectDigest,
      automationId,
    }) as Promise<BatchTryAnswer>;
}

const groupTexts: Record<string, string> = {
  read_not_one_request:
    "PLC への 1 回の要求にまとまりません。番地を近づけるか、記録するタグを減らしてください",
  read_not_found: "Hub に無いタグがあります",
  read_forbidden: "Hub の接続キーで読めないタグがあります",
  read_not_supported: "Hub がまとめて読めないタグがあります",
  read_unavailable: "今は PLC から読めません",
  read_failed: "PLC から読めませんでした",
  invalid_tag_selection: "Hub がこのタグの組を受け付けません",
};
export function groupProblemText(problem: string): string {
  return groupTexts[problem] ?? `読めません（${problem}）`;
}

const failedTexts: Record<string, string> = {
  hub_settings_changed:
    "読んでいる間に Hub の設定が変わりました。もう一度確かめてください。",
  hub_changed:
    "読んでいる間に Hub が切り替わりました。もう一度確かめてください。",
  hub_unreachable: "Hub か PLC から答えがありません。接続を確かめてください。",
  read_not_supported:
    "この Hub は、複数のタグを 1 回で読む機能に対応していません。",
};
export function readFailedText(reason: string): string {
  return failedTexts[reason] ?? `タグを読めませんでした（${reason}）。`;
}

export function trialValueText(value: BatchTrialValue["value"]): string {
  if (value === undefined) return "読めていません";
  if (typeof value === "boolean") return value ? "ON（1）" : "OFF（0）";
  return typeof value === "string" ? `「${value}」` : String(value);
}

function rejectedText(error: AutomationApplyError): string {
  switch (error.kind) {
    case "invalid":
      return `${error.message}。`;
    case "types":
      return `Hub のタグと合いません: ${error.message}。`;
    case "hub":
      return `Hub のタグの一覧を読めません（${error.error.code}）。Hub の接続を確かめてください。`;
    case "hubChanged":
      return readFailedText("hub_changed");
    default:
      return `確かめられませんでした（${error.kind}）。`;
  }
}

/** 結果が無いときの文。 */
export function notTriedText(
  answer: Exclude<BatchTryAnswer, { kind: "tried" }>,
): string {
  if (answer.kind === "rejected") return rejectedText(answer.error);
  return answer.reason === "projectChanged"
    ? "Project が保存し直されています。「server への適用」の「読み直す」を押してから、もう一度確かめてください。"
    : savedRefusalText(answer.reason);
}

export function tryErrorText(error: unknown): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code =
    typeof error === "object" && error !== null && "code" in error
      ? String((error as { code: unknown }).code)
      : String(error);
  return code === "not_embedded"
    ? "この端末は server を動かしていません。server を動かす端末の Editor で確かめてください。"
    : `確かめられませんでした（${code}）。`;
}
