/**
 * 保存済みの Project の自動の処理を server へ適用する口と、画面の判定・文（S10b A3-3、
 * server-automation 設計 §4.2・§5）。保存済みのファイルを読むのも、型を確かめるのも
 * host と server（`src-tauri/src/automation.rs`）で、ここは比べて文にするだけ。
 */
import type { Automation, AutomationWarning } from "../../lib/automations";
import { sameOwnedJson } from "../../lib/json-equality";
import { serverSettingsRefusedText } from "../server/settings-permission";
import { batchTry, type BatchTry } from "./batch-trial";
import {
  automationErrorText,
  type AutomationStatus,
  type OpenExecution,
} from "./automations";

export interface SavedAutomations {
  projectId: string;
  /** ファイルの SHA-256。適用で送り、違っていれば host が断る。 */
  projectDigest: string;
  automations: Automation[];
}
export type SavedRefusal =
  "unknownFile" | "invalidProject" | "projectChanged" | "notRead";
export type SavedAnswer =
  | { kind: "saved"; saved: SavedAutomations }
  | { kind: "refused"; reason: SavedRefusal };

/** 閉じていない実行（`execution`）が使っているので、新しい定義で使えないタグ。 */
export interface ReservedTag {
  tag: string;
  execution: Pick<OpenExecution, "automationName">;
}
type ServerError = { code: string; message: string };
export type AutomationApplyError =
  | { kind: "invalid"; message: string }
  | { kind: "types"; message: string; hubId: string }
  | { kind: "hub"; error: ServerError }
  | { kind: "reserved"; tags: ReservedTag[] }
  | { kind: "superseded"; revision: number }
  | { kind: "hubChanged"; hubId?: string }
  | { kind: "ledger"; error: ServerError };
export interface AutomationsApplied {
  revision: number;
  hubId: string;
  warnings: AutomationWarning[];
  openExecutions: OpenExecution[];
}
export type ApplyAnswer =
  | { kind: "applied"; applied: AutomationsApplied }
  | { kind: "refused"; reason: SavedRefusal }
  | { kind: "rejected"; error: AutomationApplyError };

/** 画面が読んだもの: server の今と、保存済みのファイル。 */
export interface ApplyView {
  status: AutomationStatus;
  saved: SavedAnswer;
}

export interface AutomationApplyPort {
  read(fileId: number): Promise<ApplyView>;
  /**
   * `revision` は画面が見せた適用中の版（無ければ 0）、`hubId` は確かめた適用先。
   * どちらも、今と違えば断られる。
   */
  apply(
    fileId: number,
    projectDigest: string,
    revision: number,
    hubId: string,
  ): Promise<ApplyAnswer>;
  /** バッチ記録を適用する前に確かめる（B4-2）。何も書かない。 */
  tryBatch: BatchTry;
}

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;

export function automationApplyPort(invoke: Invoke): AutomationApplyPort {
  return {
    async read(fileId) {
      const [status, saved] = await Promise.all([
        invoke("server_automations") as Promise<AutomationStatus>,
        invoke("server_automations_saved", { fileId }) as Promise<SavedAnswer>,
      ]);
      return { status, saved };
    },
    apply: (fileId, projectDigest, revision, hubId) =>
      invoke("server_automations_apply", {
        fileId,
        projectDigest,
        revision,
        hubId,
      }) as Promise<ApplyAnswer>,
    tryBatch: batchTry(invoke),
  };
}

/** 読みの答えを待つ長さ。host が保存済みのファイルを 5 秒待つので、それより長い。 */
export const APPLY_READ_TIMEOUT_MS = 8000;

/** 処理の名前の並びと、適用した後に動く（有効な）処理の数。 */
export interface ApplyDiff {
  added: string[];
  changed: string[];
  removed: string[];
  enabled: number;
}

/** 適用中の定義から、保存済みの定義への違い。 */
export function applyDiff(
  applied: readonly Automation[],
  saved: readonly Automation[],
): ApplyDiff {
  const before = new Map(applied.map((row) => [row.id, row]));
  const after = new Set(saved.map((row) => row.id));
  const names = (rows: readonly Automation[]) => rows.map((row) => row.name);
  return {
    added: names(saved.filter((row) => !before.has(row.id))),
    changed: names(
      saved.filter((row) => {
        const old = before.get(row.id);
        return old !== undefined && !sameOwnedJson(old, row);
      }),
    ),
    removed: names(applied.filter((row) => !after.has(row.id))),
    enabled: saved.filter((row) => row.enabled).length,
  };
}

export type ApplyComparison =
  "notApplied" | "same" | "differs" | "otherProject" | "otherHub";

/** 保存済みのファイルを読めなければ null。 */
export function applyComparison(view: ApplyView): ApplyComparison | null {
  if (view.saved.kind !== "saved") return null;
  const { applied, onAppliedHub } = view.status;
  const { saved } = view.saved;
  if (!applied) return "notApplied";
  if (applied.projectId !== saved.projectId) return "otherProject";
  if (onAppliedHub === false) return "otherHub";
  return sameOwnedJson(applied.automations, saved.automations)
    ? "same"
    : "differs";
}

const comparisonTexts: Record<ApplyComparison, string> = {
  notApplied: "まだ何も適用していません",
  same: "同じ",
  differs: "違う（未適用の変更あり）",
  otherProject: "別の Project の処理が適用されています",
  otherHub:
    "今の Hub は、適用したときの Hub と違います（適用し直すまで、どの処理も動きません）",
};
export function comparisonText(comparison: ApplyComparison): string {
  return comparisonTexts[comparison];
}

const refusalTexts: Record<SavedRefusal, string> = {
  unknownFile:
    "保存した Project のファイルがありません。保存してから適用してください。",
  invalidProject: "保存した Project を読めません。保存し直してください。",
  projectChanged:
    "確かめた後に Project が保存し直されたため、適用していません。読み直した内容を確かめてから、もう一度適用してください。",
  notRead:
    "保存したファイルの読み込みに時間がかかり、読めていません。保存先（共有フォルダーなど）を確かめてください。",
};
export function savedRefusalText(reason: SavedRefusal): string {
  return refusalTexts[reason];
}

/**
 * 処理が同じでも適用し直せるか。バッチ記録は、適用のときに Hub から取った DB Command
 * の版と型に固定されるので、Hub の側が変わったら取り直す。
 */
export function reappliesBatches(view: ApplyView): boolean {
  return (
    view.saved.kind === "saved" &&
    applyComparison(view) === "same" &&
    view.saved.saved.automations.some(
      (row) => row.action.kind === "batchRecord",
    )
  );
}

/** 適用を押せない理由（押せるなら null）。 */
export function applyBlocked(view: ApplyView | null): string | null {
  if (!view) return "状態を読めていません";
  if (view.saved.kind === "refused") return savedRefusalText(view.saved.reason);
  const comparison = applyComparison(view);
  if (comparison === "same" && !reappliesBatches(view))
    return "適用済みと同じです";
  if (comparison === "notApplied" && !view.saved.saved.automations.length)
    return "適用する処理がありません";
  if (!view.status.hubId)
    return "Hub につながっていないため、適用できません。接続を確かめて「読み直す」を押してください。";
  return null;
}

function codeOf(error: unknown): string | undefined {
  return typeof error === "object" && error !== null && "code" in error
    ? String((error as { code: unknown }).code)
    : undefined;
}

export function readErrorText(error: unknown): string {
  return codeOf(error) === "not_embedded"
    ? "この端末は server を動かしていません。自動の処理は、server を動かす端末の Editor で適用してください。"
    : automationErrorText("read", error);
}

export interface ApplyMessage {
  tone: "success" | "error";
  text: string;
}

const NOT_APPLIED = "適用していません。";

function rejectedText(error: AutomationApplyError): string {
  switch (error.kind) {
    case "invalid":
      return `${error.message}。${NOT_APPLIED}`;
    case "types":
      return `Hub のタグと合いません: ${error.message}。${NOT_APPLIED}`;
    case "hub":
      return `Hub のタグの一覧を読めないため、タグの型を確かめられません（${error.error.code}）。${NOT_APPLIED}Hub の接続を確かめてください。`;
    case "reserved": {
      const tags = error.tags
        .map((row) => `${row.tag}（${row.execution.automationName}）`)
        .join("、");
      return `受付中の実行が使っているタグがあります: ${tags}。${NOT_APPLIED}要求が落ちて実行が閉じてから、適用してください。`;
    }
    case "superseded":
      return `確かめた後に別の適用（版 ${error.revision}）があったため、適用していません。読み直した内容を確かめてから、もう一度適用してください。`;
    case "hubChanged":
      return error.hubId
        ? `確かめた後に Hub が切り替わったため（今の Hub: ${error.hubId}）、適用していません。適用先を確かめてから、もう一度適用してください。`
        : `適用先の Hub を確かめられないため、適用していません。Hub の接続を確かめて「読み直す」を押してください。`;
    case "ledger":
      return `server の処理の台帳（automation.db）に書けません（${error.error.code}）。${NOT_APPLIED}`;
  }
}

export function applyAnswerMessage(answer: ApplyAnswer): ApplyMessage {
  switch (answer.kind) {
    case "applied": {
      const open = answer.applied.openExecutions.length;
      const kept = `受付中の実行 ${open} 件は、前の定義のまま最後まで続けます。`;
      return {
        tone: "success",
        text: `版 ${answer.applied.revision} を適用しました。${open ? kept : ""}`,
      };
    }
    case "refused":
      return { tone: "error", text: savedRefusalText(answer.reason) };
    case "rejected":
      return { tone: "error", text: rejectedText(answer.error) };
  }
}

/** 答えを受け取れなかったときは、適用していないとは言わない。 */
export function applyErrorMessage(error: unknown): ApplyMessage {
  const refused = serverSettingsRefusedText(error);
  const detail = codeOf(error) ?? String(error);
  return {
    tone: "error",
    text:
      refused ??
      `適用できたか確かめられません（${detail}）。読み直した今の状態を見てください。`,
  };
}
