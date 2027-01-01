/**
 * server の自動の処理（S10b、server-automation 設計 §4.8〜§4.10・§5 の A3-2）の
 * 状態の型・命令と、画面の表示だけの判定。決めるのは server で、ここは文にするだけ。
 * 型は Rust の `crates/scada-server/src/automation/{status,ledger}.rs`。
 */
import type { Automation } from "../../lib/automations";
import type { DisplayLocale } from "../../lib/localization.svelte";
import * as m from "../../lib/paraglide/messages.js";
import { formatTagTime } from "../../lib/tagout";
import { serverSettingsRefusedText } from "../server/settings-permission";
import {
  batchChangeAt,
  batchChangeText,
  batchIssues,
  type BatchChange,
  type BatchQueue,
  type QueuedBatches,
  type SameDestination,
} from "./batch-queue";
import { uncertainBatchText, type AutomationBatch } from "./batch-record";
import { createDatasetHost, type DatasetHost } from "./datasets";

export type ExecutionState =
  "running" | "done" | "ng" | "uncertain" | "clearing" | "clear_failed";
export type ResultWrite =
  "unsent" | "sending" | "accepted" | "rejected" | "unknown";

export interface OpenExecution {
  runId: string;
  automationId: string;
  automationName: string;
  revision: number;
  hubId: string;
  tags: {
    request: string;
    done: string;
    ng?: string;
    errorCode?: string;
    doneId?: string;
  };
  state: ExecutionState;
  resultWrite?: ResultWrite;
  startedAtMs: number;
  updatedAtMs: number;
  reason?: string;
  requestLateAtMs?: number;
  requestFellAtMs?: number;
  requestLostAtMs?: number;
  /** バッチ記録が送る値を控えたとき: 送る印があるか。false なら確かに送っていない。 */
  batchSent?: boolean;
}

export interface RunRecord {
  seq: number;
  id: string;
  automationId: string;
  automationName: string;
  revision: number;
  /** bit は 0／1。タイマには無い。 */
  triggerValue?: number;
  triggeredAtMs: number;
  outcome: "running" | "succeeded" | "failed" | "uncertain" | "skipped";
  writes: number;
  correlationId: string;
  reason?: string;
  finishedAtMs?: number;
  closeNote?: "cleared" | "cleared_after_change" | "hub_changed";
  requestLateAtMs?: number;
  /** バッチ記録が送る値を控えたとき: 送る印があるか。false なら確かに送っていない。 */
  batchSent?: boolean;
}

export interface StoppedAutomation {
  /** この停止の id。止め直すと変わる。 */
  stopId: string;
  automationId: string;
  automationName: string;
  requestTag?: string;
  stoppedAtMs: number;
  starts: number;
  /** 止めた管理者。上限で止まったときは無い。 */
  stoppedBy?: string;
}

export interface StandingRequest {
  automationId: string;
  automationName: string;
  requestTag: string;
  reason: "stopped" | "not_seen_off";
}

export interface AutomationStatus {
  /** 今つながっている Hub（適用先）。つながっていなければ無い。 */
  hubId?: string;
  /** DB 操作専用キーの登録の印。登録のたびに替わる。鍵が無ければ無い。 */
  databaseKey?: string;
  applied?: {
    revision: number;
    appliedAtMs: number;
    appliedBy: string;
    hubId: string;
    projectId: string;
    projectDigest: string;
    automations: Automation[];
  };
  /** 今の Hub が適用した Hub か。Hub につながっていないときは無い。 */
  onAppliedHub?: boolean;
  openExecutions: OpenExecution[];
  stopped: StoppedAutomation[];
  standingRequests: StandingRequest[];
  uncertainRuns: RunRecord[];
  /** DB へ送る前のバッチ記録。前の定義で控えたものも入る。 */
  batches: BatchQueue;
}

type Invoke = <T>(
  command: string,
  args?: Record<string, unknown>,
) => Promise<T>;

/** 再開の確かめに出したもの（Rust の `ResumeConfirmed`）。違っていれば server が断る。 */
export interface ResumeConfirmed {
  /** 適用中の版。何も適用していなければ 0。 */
  revision: number;
  /** 再開で外れる、すべての停止の `stopId`。 */
  stops: string[];
}

/** 窓に出す実行記録の行数（host の上限も 200）。 */
export const AUTOMATION_RUNS_SHOWN = 200;

export interface AutomationHost {
  status(): Promise<AutomationStatus>;
  runs(limit: number): Promise<RunRecord[]>;
  /** その実行のバッチ記録の控え。無いか、もう残っていなければ null。 */
  batch(runId: string): Promise<AutomationBatch | null>;
  stop(automationId: string): Promise<void>;
  /** 止まっていなければ false。 */
  resume(automationId: string, confirmed: ResumeConfirmed): Promise<boolean>;
  retryCleanup(requestTag: string, runId: string): Promise<void>;
  /** 1 件ずつ決めるバッチ。 */
  batches(): Promise<QueuedBatches>;
  resendBatch(
    runId: string,
    confirmed: { changes: number; contractVersion: string },
  ): Promise<void>;
  dropBatch(runId: string, changes: number): Promise<void>;
  holdBatch(runId: string, changes: number): Promise<void>;
  /** 新しい版で送ることにした件数と、列が違って保留にした件数。 */
  moveBatches(same: SameDestination): Promise<{ moved: number; held: number }>;
  resumeBatchSending(stopId: string): Promise<void>;
  /** DB に記録したものの一覧。 */
  datasets: DatasetHost;
}

export function createAutomationHost(invoke: Invoke): AutomationHost {
  return {
    status: () => invoke<AutomationStatus>("server_automations"),
    runs: (limit) => invoke<RunRecord[]>("server_automation_runs", { limit }),
    batch: (runId) =>
      invoke<AutomationBatch | null>("server_automation_batch", { runId }),
    stop: async (automationId) => {
      await invoke("server_automation_stop", { automationId });
    },
    resume: (automationId, confirmed) =>
      invoke<boolean>("server_automation_resume", { automationId, confirmed }),
    retryCleanup: async (requestTag, runId) => {
      await invoke("server_automation_cleanup_retry", { requestTag, runId });
    },
    batches: () => invoke<QueuedBatches>("server_automation_batches"),
    resendBatch: async (runId, confirmed) => {
      await invoke("server_automation_batch_resend", { runId, confirmed });
    },
    dropBatch: async (runId, changes) => {
      await invoke("server_automation_batch_drop", { runId, changes });
    },
    holdBatch: async (runId, changes) => {
      await invoke("server_automation_batch_hold", { runId, changes });
    },
    moveBatches: (same) => invoke("server_automation_batches_move", { same }),
    resumeBatchSending: async (stopId) => {
      await invoke("server_automation_batch_sending_resume", { stopId });
    },
    datasets: createDatasetHost(invoke),
  };
}

/** 答えを待つ長さ。過ぎたら、前に読めたものを今の状態として出さない。 */
export const ANSWER_TIMEOUT_MS = 5000;
/** 答えの無い読みを同時に持つ上限。 */
export const MAX_UNANSWERED = 3;
const NO_ANSWER = { code: "no_answer" };

export interface Reader {
  /** 読み始める。前の読みの答えは、後から届いても採らない。 */
  ask(): void;
  /** 最後に始めた読みの答えを待っているか。 */
  waiting(): boolean;
  /** 待っている読みの答えを採らない。 */
  cancel(): void;
}

/** 期限つきの読み。答え・誤り・期限切れ（`no_answer`）を 1 回だけ知らせる。 */
export function createReader<T>(
  read: () => Promise<T>,
  answered: (answer: { value: T } | { error: unknown }) => void,
  timeoutMs = ANSWER_TIMEOUT_MS,
): Reader {
  let current: object | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let unanswered = 0;
  function cancel() {
    clearTimeout(timer);
    current = null;
  }
  return {
    ask() {
      cancel();
      if (unanswered >= MAX_UNANSWERED) {
        answered({ error: NO_ANSWER });
        return;
      }
      const mine = {};
      current = mine;
      unanswered += 1;
      const settle = (answer: { value: T } | { error: unknown }) => {
        if (current !== mine) return;
        cancel();
        answered(answer);
      };
      timer = setTimeout(() => settle({ error: NO_ANSWER }), timeoutMs);
      read().then(
        (value) => {
          unanswered -= 1;
          settle({ value });
        },
        (error: unknown) => {
          unanswered -= 1;
          settle({ error });
        },
      );
    },
    waiting: () => current !== null,
    cancel,
  };
}

/** 画面が最後に読んだもの。 */
export type AutomationSnapshot =
  | { kind: "loading" }
  /** 共有の端末: 処理は server の端末で見る。 */
  | { kind: "absent" }
  /** `stale` は、その後の読み直しに失敗した理由（状態は前のもの）。 */
  | { kind: "loaded"; status: AutomationStatus; stale: string | null }
  | { kind: "failed"; reason: string };

function errorCode(error: unknown): string {
  if (typeof error === "object" && error && "code" in error)
    return String((error as { code: unknown }).code);
  return typeof error === "string" ? error : "";
}

/** `read` は読み、`change` は止める・再開・後始末のやり直し。 */
export function automationErrorText(
  operation: "read" | "change",
  error: unknown,
): string {
  const refused = serverSettingsRefusedText(error);
  if (refused) return refused;
  const code = errorCode(error);
  switch (code) {
    case "record_failed":
    case "profile_corrupt":
      return "server の処理の台帳（automation.db）を読み書きできません。";
    case "storage_failed":
      return "server の置き場のファイル（処理の台帳か、復元の印）を読み書きできません。";
    case "server_stopped":
      return "server は停止しました。";
    case "no_answer":
      return "server から答えがありません。";
    case "not_embedded":
      return "この端末は server を動かしていません。";
    case "invalid_request":
      return "確かめた後に処理の状態が変わっていたため、操作していません。";
    default: {
      const detail = code || String(error);
      return operation === "read"
        ? `server から読めません（${detail}）。`
        : `操作できたか確かめられません（${detail}）。一覧の今の状態を見てください。`;
    }
  }
}

/** 読めた答え・誤りから、次に画面が持つもの。 */
export function nextSnapshot(
  before: AutomationSnapshot,
  answer: { value: AutomationStatus } | { error: unknown },
): AutomationSnapshot {
  if ("value" in answer)
    return { kind: "loaded", status: answer.value, stale: null };
  if (errorCode(answer.error) === "not_embedded") return { kind: "absent" };
  const reason = automationErrorText("read", answer.error);
  return before.kind === "loaded"
    ? { ...before, stale: reason }
    : { kind: "failed", reason };
}

const reasonTexts: Record<string, string> = {
  interrupted: "server が途中で止まった",
  previous_run_not_finished: "前の実行が終わっていない",
  source_not_good: "元のタグの値を良い品質で読めない",
  unsupported_action: "この版では実行できない処理",
  not_executing: "この server は実行担当でない",
  still_on: "0 を書いても 1 のまま",
  not_read_back: "0 になったことを読み直せない",
  tagged_out: "操作禁止の札が掛かっている",
  tag_unknown: "札を確かめられない",
  write_failed: "Hub が PLC へ書けなかった",
  write_uncertain: "書けたか分からない",
  transport: "Hub との通信が切れた",
  section_timeout: "書込みの順番待ちか Hub の答えが時間切れ",
  request_withdrawn: "送る前に要求が落ちた",
  request_unknown: "要求が立っているか分からない",
  hub_mismatch: "Hub が変わった",
  hub_unavailable: "Hub へ書けない",
  hub_unreachable: "Hub に届かない",
  record_failed: "記録を書けない",
  hub_changed: "途中で Hub との接続が変わった",
  // バッチ記録（設計 §4.5）
  batch_id_changed: "読んでいる間にバッチの識別が変わった",
  batch_tag_moved:
    "バッチの識別か、要求・応答のタグの設定が、Hub で適用したときから変わった。適用し直しが要る",
  batch_id_zero: "バッチの識別が 0（済んだ番号を返す処理では使えない）",
  batch_id_not_exact: "バッチの識別が整数でないか、正確に読めない大きさ",
  batch_value_not_fit: "DB の列に入らない値がある",
  batch_tag_type_changed: "タグの型が適用したときと違う。適用し直しが要る",
  batch_no_key: "使える DB 操作専用キーが無い",
  batch_request_invalid: "送る内容の形が正しくない",
  batch_other_values: "同じ番号のバッチを、違う値で前に受けている",
  batch_kept_before: "同じバッチを前に受けている",
  batch_queue_full: "DB へ送る前の控えが満杯",
  batch_duplicate: "同じ番号のバッチが既に DB にある",
  batch_duplicate_differs: "同じ番号で、中身の違うバッチが DB にある",
  batch_duplicate_unverified:
    "同じ番号のバッチが DB にあり、Hub が中身を比べられない",
  batch_held_by_user: "管理者が保留にした",
  batch_columns_changed: "DB Command の列が控えたときと違う",
  batch_result_unknown: "記録できたか分からないと Hub が答えた",
  batch_answer_lost: "Hub の答えを受け取れなかった",
  hub_settings_changed: "読んでいる間に Hub の設定が変わった",
  read_not_one_request: "タグが PLC への 1 回の要求にまとまらない",
  read_not_found: "Hub に無いタグがある",
  read_forbidden: "Hub の接続キーで読めないタグがある",
  read_not_supported: "Hub がまとめて読めないタグがある",
  read_unavailable: "PLC から読めない状態",
  read_failed: "PLC から読めなかった",
  invalid_tag_selection: "Hub がタグの組を受け付けない",
  db_contract_changed:
    "DB Command の定義が適用したときと違う。適用し直しが要る",
  db_schema_changed: "DB の表が DB Command の定義と違う",
  db_registration_stopped: "Hub の DB 登録受付が止まっている",
  db_unauthorized: "DB 操作専用キーを Hub が受け付けない",
  db_forbidden: "DB 操作専用キーに登録の許可が無い",
  db_invalid_request: "送った値を Hub が受け付けない",
  db_busy: "Hub の DB の処理が混んでいる",
  db_timeout: "DB の処理が時間内に終わらなかった",
  db_database_error: "DB で登録に失敗した",
  db_audit_unavailable: "Hub が監査の記録を書けない",
  db_reflection_pending: "Hub が設定の反映を待っている",
};
export function reasonText(reason: string): string {
  const known = reasonTexts[reason];
  if (known) return known;
  return reason.startsWith("db_")
    ? `Hub が DB への登録を断った: ${reason.slice(3)}`
    : reason;
}

export type IssueKind =
  | "clearFailed"
  | "uncertain"
  | "batchStopped"
  | "batchHeld"
  | "batchWaiting"
  | "otherHub"
  | "stopped"
  | "clearing"
  | "requestLate"
  | "standing";

/** 重い順。上端の並びと一覧の並びに使う。 */
const ISSUE_KINDS: readonly {
  kind: IssueKind;
  label: typeof m.auto_issue_uncertain;
  variant: "danger" | "warning";
}[] = [
  { kind: "clearFailed", label: m.auto_issue_clear_failed, variant: "danger" },
  { kind: "uncertain", label: m.auto_issue_uncertain, variant: "danger" },
  {
    kind: "batchStopped",
    label: m.auto_issue_batch_stopped,
    variant: "danger",
  },
  { kind: "batchHeld", label: m.auto_issue_batch_held, variant: "danger" },
  {
    kind: "batchWaiting",
    label: m.auto_issue_batch_waiting,
    variant: "warning",
  },
  { kind: "otherHub", label: m.auto_issue_other_hub, variant: "warning" },
  { kind: "stopped", label: m.auto_issue_stopped, variant: "warning" },
  { kind: "clearing", label: m.auto_issue_clearing, variant: "warning" },
  { kind: "requestLate", label: m.auto_issue_request_late, variant: "warning" },
  { kind: "standing", label: m.auto_issue_standing, variant: "warning" },
];
export function issueLabel(
  kind: IssueKind,
  locale: DisplayLocale = "ja",
): string {
  return ISSUE_KINDS.find((entry) => entry.kind === kind)!.label(
    {},
    { locale },
  );
}

/** 管理者がその行からできること。 */
export type IssueAction =
  | {
      kind: "resume";
      automationId: string;
      name: string;
      confirmed: ResumeConfirmed;
    }
  | { kind: "cleanup"; requestTag: string; runId: string; name: string }
  | Extract<BatchChange, { kind: "batchSendingResume" }>;

export interface AutomationIssue {
  key: string;
  kind: IssueKind;
  /** 処理の名前。定義の全体のことなら空。 */
  name: string;
  text: string;
  atMs?: number;
  action?: IssueAction;
  /** 上端に出す件数。無ければ 1。 */
  count?: number;
  /** 控えた内容を開ける、バッチ記録の実行。 */
  batch?: { runId: string; sent: boolean };
}

/** 完了の応答を PLC に返せなかったか（設計 §4.9 の 2）。 */
function resultNotGiven(open: OpenExecution): boolean {
  return (
    (open.state === "done" || open.state === "ng") &&
    (open.resultWrite === "rejected" || open.resultWrite === "unknown")
  );
}
const withReason = (text: string, reason?: string) =>
  reason ? `${text}（${reasonText(reason)}）` : text;

/** ハンドシェイク付きの処理の要求のタグ。 */
function requestTag(automation: Automation | undefined): string | undefined {
  return automation?.handshake && "tag" in automation.trigger
    ? automation.trigger.tag
    : undefined;
}

/** 処理を止めている記録。id か要求のタグで当たる（設計 §4.10）。 */
function stopsOf(
  status: AutomationStatus,
  automationId: string,
): StoppedAutomation[] {
  const request = requestTag(
    status.applied?.automations.find((a) => a.id === automationId),
  );
  return status.stopped.filter(
    (row) =>
      row.automationId === automationId ||
      (request !== undefined && row.requestTag === request),
  );
}

function resumeOf(
  status: AutomationStatus,
  automationId: string,
  name: string,
): IssueAction {
  return {
    kind: "resume",
    automationId,
    name,
    confirmed: {
      revision: status.applied?.revision ?? 0,
      stops: stopsOf(status, automationId).map((row) => row.stopId),
    },
  };
}

const keptBatch = (runId: string, sent?: boolean) =>
  sent === undefined ? undefined : { runId, sent };

/** 結果不明の文（やり直さないことの前まで）。 */
function uncertainText(sent: boolean | undefined, reason?: string): string {
  return sent === undefined
    ? `${withReason("書込みが設備に届いたか分かりません", reason)}。設備の値を確かめてください。`
    : `${uncertainBatchText(sent, reason, withReason("", reason))}${sent ? "「調べ方」を見て確かめてください。" : ""}`;
}

/** 人が確かめることの一覧。重い順、その中は server の順。 */
/** 要求が落ちてからこれだけ経っても後始末が終わらなければ知らせる。 */
const CLEARING_LONG_MS = 30_000;

export function automationIssues(
  status: AutomationStatus,
  now = Date.now(),
): AutomationIssue[] {
  const out: AutomationIssue[] = [];
  const uncertainOpen = new Set<string>();
  for (const open of status.openExecutions) {
    const name = open.automationName;
    const request = open.tags.request;
    if (open.state === "clear_failed")
      out.push({
        key: `clear:${open.runId}`,
        kind: "clearFailed",
        name,
        text: `${withReason("PLC へ返した完了の bit を落とせませんでした", open.reason)}。落とすまで ${request} の次の要求を受けません。`,
        atMs: open.updatedAtMs,
        action: {
          kind: "cleanup",
          requestTag: request,
          runId: open.runId,
          name,
        },
      });
    if (
      open.state === "clearing" &&
      open.requestFellAtMs !== undefined &&
      now - open.requestFellAtMs >= CLEARING_LONG_MS
    )
      out.push({
        key: `clearing:${open.runId}`,
        kind: "clearing",
        name,
        text: `${withReason("PLC へ返した完了の bit を、まだ落とせていません", open.reason)}。自動でやり直しています。落とすまで ${request} の次の要求を受けません。Hub と PLC の通信を確かめてください。`,
        atMs: open.requestFellAtMs,
      });
    if (open.state === "uncertain" || resultNotGiven(open)) {
      uncertainOpen.add(open.runId);
      const what = resultNotGiven(open)
        ? `${withReason("処理は終わりましたが、完了の応答を PLC に返せたか分かりません", open.reason)}。`
        : uncertainText(open.batchSent, open.reason);
      out.push({
        key: `uncertain:${open.runId}`,
        kind: "uncertain",
        name,
        text: `${what}やり直しません。${request} が落ちるのを待っています。`,
        atMs: open.updatedAtMs,
        batch: keptBatch(open.runId, open.batchSent),
      });
    }
    if (
      open.requestLateAtMs !== undefined &&
      open.state !== "clearing" &&
      open.state !== "clear_failed"
    )
      out.push({
        key: `late:${open.runId}`,
        kind: "requestLate",
        name,
        text: `PLC の要求 ${request} が、待ち時間を過ぎても落ちません。PLC の側を確かめてください。`,
        atMs: open.requestLateAtMs,
      });
  }
  for (const run of status.uncertainRuns)
    if (!uncertainOpen.has(run.id))
      out.push({
        key: `uncertain:${run.id}`,
        kind: "uncertain",
        name: run.automationName,
        text: `${uncertainText(run.batchSent, run.reason)}やり直しません。この表示は、この処理が次に成功するまで残ります。`,
        atMs: run.finishedAtMs ?? run.triggeredAtMs,
        batch: keptBatch(run.id, run.batchSent),
      });
  out.push(...batchIssues(status, now));
  if (status.applied && status.onAppliedHub === false)
    out.push({
      key: "hub",
      kind: "otherHub",
      name: "",
      text: "今の Hub は、処理を適用したときの Hub と違います。適用し直すまで、どの処理も動きません。",
    });
  for (const stopped of status.stopped)
    out.push({
      key: `stopped:${stopped.automationId}`,
      kind: "stopped",
      name: stopped.automationName,
      text:
        stopped.stoppedBy === undefined
          ? `1 分に ${stopped.starts} 回起動して上限に達したため、止まりました。`
          : `${stopped.stoppedBy} が止めました。`,
      atMs: stopped.stoppedAtMs,
      action: resumeOf(status, stopped.automationId, stopped.automationName),
    });
  for (const standing of status.standingRequests)
    out.push({
      key: `standing:${standing.requestTag}`,
      kind: "standing",
      name: standing.automationName,
      text:
        standing.reason === "stopped"
          ? `PLC の要求 ${standing.requestTag} が立っていますが、処理が止まっているため受けません。`
          : `PLC の要求 ${standing.requestTag} は、適用か再開の前から立っているため受けません。PLC が一度落としてから立て直すと受けます。`,
    });
  const order = ISSUE_KINDS.map((entry) => entry.kind);
  return out.sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind));
}

export interface AutomationBadge {
  variant: "neutral" | "warning" | "danger";
  label: string;
  title: string;
}

/**
 * 上端の表示。共有の端末・まだ読めていないとき・何も適用していない（残った行も
 * 無い）ときは出さない。
 */
export function automationBadge(
  snapshot: AutomationSnapshot,
  locale: DisplayLocale = "ja",
): AutomationBadge | null {
  const say = { locale };
  if (snapshot.kind === "loading" || snapshot.kind === "absent") return null;
  const unknown = snapshot.kind === "failed" ? snapshot.reason : snapshot.stale;
  if (snapshot.kind === "failed" || unknown !== null)
    return {
      variant: "danger",
      label: m.auto_unknown({}, say),
      // The reason is in Japanese only: the English text leaves it to the list.
      title: m.auto_unknown_title({ reason: unknown ?? "" }, say),
    };
  const { status } = snapshot;
  const issues = automationIssues(status);
  if (issues.length) {
    const kinds = ISSUE_KINDS.map((entry) => ({
      ...entry,
      count: issues
        .filter((issue) => issue.kind === entry.kind)
        .reduce((total, issue) => total + (issue.count ?? 1), 0),
    })).filter((entry) => entry.count);
    const labels = kinds.map((entry) =>
      entry.kind === "otherHub"
        ? issueLabel(entry.kind, locale)
        : `${issueLabel(entry.kind, locale)} ${entry.count}`,
    );
    const lines = issues.map((issue) =>
      [issueLabel(issue.kind, locale), issue.name].filter(Boolean).join(": "),
    );
    return {
      variant: kinds.some((entry) => entry.variant === "danger")
        ? "danger"
        : "warning",
      label: m.auto_issues(
        { issues: labels.join(locale === "ja" ? "・" : ", ") },
        say,
      ),
      title: m.auto_issues_title({ lines: lines.join("\n") }, say),
    };
  }
  if (!status.applied && !status.openExecutions.length) return null;
  const enabled = (status.applied?.automations ?? []).filter(
    (automation) => automation.enabled,
  ).length;
  return {
    variant: "neutral",
    label: m.auto_count({ count: enabled }, say),
    title: m.auto_count_title({ count: enabled }, say),
  };
}

export function triggerText(trigger: Automation["trigger"]): string {
  switch (trigger.kind) {
    case "risingEdge":
      return `${trigger.tag} の立ち上がり`;
    case "fallingEdge":
      return `${trigger.tag} の立ち下がり`;
    case "valueChanged":
      return `${trigger.tag} の変化`;
    case "timer":
      return "at" in trigger
        ? `毎日 ${trigger.at}`
        : `${trigger.periodMs / 1000} 秒ごと`;
  }
}

export function executionText(open: OpenExecution): string {
  const waits = `${open.tags.request} が落ちるのを待っています`;
  switch (open.state) {
    case "running":
      return "処理中";
    case "done":
    case "ng": {
      const result = open.state === "done" ? "成功" : "失敗";
      if (resultNotGiven(open))
        return `${result}。応答を返せたか不明。${waits}`;
      if (open.resultWrite === "accepted")
        return `${result}を返しました。${waits}`;
      if (
        open.requestLostAtMs !== undefined ||
        open.requestFellAtMs !== undefined
      )
        return `${result}。同じ要求が続いているか分からないため、応答は返しません。${waits}`;
      return `${result}。応答を返すところ`;
    }
    case "uncertain":
      return `結果不明。${waits}`;
    case "clearing":
      return "完了の bit を落としています";
    case "clear_failed":
      return "後始末の失敗";
  }
}

export interface AutomationRow {
  id: string;
  name: string;
  trigger: string;
  state: string;
  stopped: boolean;
  change: AutomationChange;
}

/**
 * 今の定義の処理が受けた実行か。id が同じでもハンドシェイクのタグを変えて適用した
 * 後は、前の実行と新しい実行が並ぶので、タグも比べる。
 */
function takenBy(automation: Automation, open: OpenExecution): boolean {
  const own = automation.handshake;
  return (
    own !== undefined &&
    open.automationId === automation.id &&
    open.tags.request === requestTag(automation) &&
    open.tags.done === own.done &&
    open.tags.ng === own.ng &&
    open.tags.errorCode === own.errorCode &&
    open.tags.doneId === own.doneId
  );
}

/** 適用中の処理の一覧。定義の順。 */
export function automationRows(status: AutomationStatus): AutomationRow[] {
  return (status.applied?.automations ?? []).map((automation) => {
    const stopped = stopsOf(status, automation.id).length > 0;
    const open = status.openExecutions.find((row) => takenBy(automation, row));
    const idle = stopped
      ? "止まっています"
      : !automation.enabled
        ? "無効"
        : status.onAppliedHub === false
          ? "動きません（別の Hub）"
          : status.onAppliedHub === undefined
            ? "Hub の接続待ち"
            : "合図を待っています";
    return {
      id: automation.id,
      name: automation.name,
      trigger: triggerText(automation.trigger),
      state: open
        ? `${stopped ? "止まっています。受付中の 1 回: " : ""}${executionText(open)}`
        : idle,
      stopped,
      change: stopped
        ? resumeOf(status, automation.id, automation.name)
        : {
            kind: "stop",
            automationId: automation.id,
            name: automation.name,
            revision: status.applied!.revision,
          },
    };
  });
}

/** 適用中の定義のどの処理にも当たらない、閉じていない実行（定義の変更の前に受けたもの）。 */
export function orphanExecutions(status: AutomationStatus): OpenExecution[] {
  const automations = status.applied?.automations ?? [];
  return status.openExecutions.filter(
    (open) => !automations.some((automation) => takenBy(automation, open)),
  );
}

const outcomeTexts: Record<RunRecord["outcome"], string> = {
  running: "処理中",
  succeeded: "成功",
  failed: "失敗",
  uncertain: "結果不明",
  skipped: "実行せず",
};
const closeTexts: Record<NonNullable<RunRecord["closeNote"]>, string> = {
  cleared: "",
  cleared_after_change: "定義が変わった後に閉じた",
  hub_changed: "Hub が変わったので閉じた",
};

export function runOutcomeText(run: RunRecord): string {
  const notes = [
    run.reason ? reasonText(run.reason) : "",
    run.requestLateAtMs !== undefined ? "要求が落ちるのが遅れた" : "",
    run.closeNote ? closeTexts[run.closeNote] : "",
  ].filter(Boolean);
  const text = outcomeTexts[run.outcome] ?? run.outcome;
  return notes.length ? `${text}（${notes.join("、")}）` : text;
}

export function runTriggerText(run: RunRecord): string {
  return run.triggerValue === undefined ? "タイマ" : String(run.triggerValue);
}

export const timeText = formatTagTime;

/** 確かめてから送る操作。 */
export type AutomationChange =
  | { kind: "stop"; automationId: string; name: string; revision: number }
  | IssueAction
  | BatchChange;

export function changeKey(change: AutomationChange): string {
  switch (change.kind) {
    case "stop":
    case "resume":
      return `${change.kind}:${change.automationId}`;
    case "batchMove":
      return `${change.kind}:${change.name}`;
    case "batchSendingResume":
      return change.kind;
    default:
      return `${change.kind}:${change.runId}`;
  }
}

/**
 * 確かめに出した操作が、その場所の今の操作と同じか。版・停止の記録・実行が
 * 変わっていれば違う。
 */
export function stillAsked(
  status: AutomationStatus,
  at: string,
  change: AutomationChange,
  batches: QueuedBatches | null = null,
): boolean {
  const now =
    batchChangeAt(status, batches, at) ??
    automationIssues(status).find((issue) => issue.key === at)?.action ??
    automationRows(status).find((row) => rowPlace(row.id) === at)?.change;
  return JSON.stringify(now) === JSON.stringify(change);
}
/** 処理の一覧の行の、確かめを出す場所。 */
export const rowPlace = (id: string) => `row:${id}`;

export function changeText(change: AutomationChange): {
  open: string;
  confirm: string;
  yes: string;
  done: string;
} {
  const name = `「${change.name}」`;
  switch (change.kind) {
    case "stop":
      return {
        open: "止める…",
        confirm: `${name}を止めます。新しい合図を受けなくなります。実行中の 1 回は最後まで終え、PLC への応答の後始末も続けます。再開するまで、server を起動し直しても止まったままです。`,
        yes: "止める",
        done: `${name}を止めました。`,
      };
    case "resume":
      return {
        open: "再開…",
        confirm: `${name}を再開します。次の合図から、設備への書込みが自動で始まります。止まっている間に来た合図は実行しません。上限で止まった処理は、原因が残っていればまた止まります。`,
        yes: "再開する",
        done: `${name}を再開しました。`,
      };
    case "cleanup":
      return {
        open: "後始末をやり直す…",
        confirm: `${name}が PLC へ返した完了の bit に、もう一度 0 を書きます（設備への書込みです）。処理はやり直しません。`,
        yes: "0 を書く",
        done: `${name}の後始末を始めました。終わるとこの一覧から消えます。`,
      };
    default:
      return batchChangeText(change);
  }
}

/** 操作を送り、結果の文を返す。 */
export async function runChange(
  host: AutomationHost,
  change: AutomationChange,
): Promise<string> {
  switch (change.kind) {
    case "stop":
      await host.stop(change.automationId);
      break;
    case "resume":
      if (!(await host.resume(change.automationId, change.confirmed)))
        return `「${change.name}」は止まっていませんでした。`;
      break;
    case "cleanup":
      await host.retryCleanup(change.requestTag, change.runId);
      break;
    case "batchResend":
      await host.resendBatch(change.runId, change.confirmed);
      break;
    case "batchDrop":
      await host.dropBatch(change.runId, change.changes);
      break;
    case "batchHold":
      await host.holdBatch(change.runId, change.changes);
      break;
    case "batchMove": {
      const { moved, held } = await host.moveBatches(change.same);
      return `${moved} 件を新しい版で送ることにしました。${held ? `${held} 件は列が違うため、保留にしました。` : ""}`;
    }
    case "batchSendingResume":
      await host.resumeBatchSending(change.stopId);
  }
  return changeText(change).done;
}
