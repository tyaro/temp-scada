/** Deleting the records past the retention period (historian-retention-
 * compaction design §5): what the host says can be deleted, the request that
 * names exactly what was confirmed, and the run "stop, delete, resume". */
import type {
  RecordingControlResult,
  RecordingManagementService,
  ResumeResult,
} from "./service";
import { controlErrorLabel } from "./labels";

interface RetentionReach {
  readonly nowMs: number;
  /** The records before this time are deleted already. */
  readonly fenceMs: number | null;
  readonly oldestMs: number | null;
  readonly latestMs: number | null;
  readonly policyId: string | null;
  readonly retainForMs: number | null;
}
/** `recording_retention_preview`. */
export type RetentionPreview = Readonly<
  | (RetentionReach & {
      kind: "new";
      /** null while the DB has no retention period. */
      cutoffMs: number | null;
    })
  | (RetentionReach & {
      kind: "resume";
      jobId: string;
      /** The unfinished deletion's own cutoff. */
      cutoffMs: number;
      deletedTicks: number;
    })
>;
export type RetentionRequest = Readonly<
  | {
      kind: "new";
      confirmedCutoffMs: number;
      expectedFenceMs: number | null;
    }
  | { kind: "resume"; jobId: string; cutoffMs: number }
>;
/** The end of an accepted `recording_retention_run`. */
export interface RetentionOutcome {
  readonly outcome: "completed" | "remaining" | "failed";
  readonly reason: string | null;
  readonly deletedTicks: number;
  readonly fenceMs: number | null;
  /** An unfinished deletion is left: recording cannot resume before it ends. */
  readonly jobPending: boolean;
}
export type RetentionStage = "stop" | "delete" | "resume";

const TEST_POLICY_ID = "retention:test";

const field = (value: unknown, key: string): unknown =>
  value !== null && typeof value === "object"
    ? Object.getOwnPropertyDescriptor(value, key)?.value
    : undefined;
const isMs = (value: unknown): value is number => Number.isSafeInteger(value);
const isMsOrNull = (value: unknown): value is number | null =>
  value === null || isMs(value);

/** The host's preview, or undefined when it is not one. */
export function parseRetentionPreview(
  value: unknown,
): RetentionPreview | undefined {
  const nowMs = field(value, "nowMs");
  const fenceMs = field(value, "fenceMs");
  const oldestMs = field(value, "oldestMs");
  const latestMs = field(value, "latestMs");
  const retainForMs = field(value, "retainForMs");
  const policyId = field(value, "policyId");
  const cutoffMs = field(value, "cutoffMs");
  if (
    !isMs(nowMs) ||
    !isMsOrNull(fenceMs) ||
    !isMsOrNull(oldestMs) ||
    !isMsOrNull(latestMs) ||
    !isMsOrNull(retainForMs) ||
    !(policyId === null || typeof policyId === "string") ||
    !isMsOrNull(cutoffMs)
  )
    return undefined;
  const reach = { nowMs, fenceMs, oldestMs, latestMs, retainForMs, policyId };
  const kind = field(value, "kind");
  if (kind === "new") return Object.freeze({ ...reach, kind, cutoffMs });
  const jobId = field(value, "jobId");
  const deletedTicks = field(value, "deletedTicks");
  if (
    kind === "resume" &&
    cutoffMs !== null &&
    typeof jobId === "string" &&
    isMs(deletedTicks)
  )
    return Object.freeze({ ...reach, kind, jobId, cutoffMs, deletedTicks });
  return undefined;
}

/** The host's answer to a run. Anything unexpected reads as a failure that
 * may have left an unfinished deletion. */
export function retentionOutcome(value: unknown): RetentionOutcome {
  const outcome = field(value, "outcome");
  const reason = field(value, "reason");
  const deletedTicks = field(value, "deletedTicks");
  const fenceMs = field(value, "fenceMs");
  const jobPending = field(value, "jobPending");
  if (
    (outcome === "completed" ||
      outcome === "remaining" ||
      outcome === "failed") &&
    isMs(deletedTicks) &&
    isMsOrNull(fenceMs) &&
    typeof jobPending === "boolean"
  )
    return {
      outcome,
      reason: typeof reason === "string" ? reason : null,
      deletedTicks,
      fenceMs,
      jobPending,
    };
  return {
    outcome: "failed",
    reason: "invalid_response",
    deletedTicks: 0,
    fenceMs: null,
    jobPending: true,
  };
}

/** Whether there is anything to ask the host for, and if not, why. */
export function retentionBlocked(
  preview: RetentionPreview,
): string | undefined {
  if (preview.kind === "resume") return undefined;
  if (preview.cutoffMs === null)
    return "保持期間がまだ決まっていません。初回設定のときに決まります";
  if (preview.oldestMs === null) return "記録がありません";
  if (preview.oldestMs >= preview.cutoffMs)
    return "保持期間を過ぎた記録はありません";
  // A clock set back: the records before the fence are gone already.
  if (preview.fenceMs !== null && preview.cutoffMs <= preview.fenceMs)
    return "今消せる期限が、前に消した期限より前です。端末の時計を確かめてください";
  return undefined;
}

/** The request for exactly what the preview shows. */
export function retentionRequest(
  preview: RetentionPreview,
): RetentionRequest | undefined {
  if (retentionBlocked(preview) !== undefined || preview.cutoffMs === null)
    return undefined;
  return preview.kind === "resume"
    ? { kind: "resume", jobId: preview.jobId, cutoffMs: preview.cutoffMs }
    : {
        kind: "new",
        confirmedCutoffMs: preview.cutoffMs,
        expectedFenceMs: preview.fenceMs,
      };
}

export function retentionTime(ms: number): string {
  return new Date(ms).toLocaleString("ja-JP");
}

const units: readonly [number, string][] = [
  [86_400_000, "日"],
  [3_600_000, "時間"],
  [60_000, "分"],
  [1000, "秒"],
];
export function retentionPeriod(preview: RetentionPreview): string {
  const ms = preview.retainForMs;
  if (ms === null) return "なし";
  const unit = units.find(([size]) => ms % size === 0);
  const text = unit ? `${ms / unit[0]}${unit[1]}` : `${ms}ミリ秒`;
  return preview.policyId === TEST_POLICY_ID
    ? `${text}（試験用の保持期間）`
    : text;
}

/** What each stage of one run answered; absent when it was not reached. */
export interface RetentionReport {
  readonly recording: boolean;
  readonly stop?: RecordingControlResult<object>;
  readonly run?: RecordingControlResult<RetentionOutcome>;
  readonly resume?: ResumeResult;
}

/** Stops the confirmed recording (`sessionId`, null when none ran), deletes, and resumes what it stopped. A
 * failed stop deletes nothing. A failed deletion resumes too, unless an
 * unfinished one is left, with which the host refuses to record. Runs to its
 * end whatever happens to the screen that started it. */
export async function runRetention(
  service: Pick<RecordingManagementService, "stop" | "resume" | "retentionRun">,
  request: RetentionRequest,
  sessionId: string | null,
  onstage: (stage: RetentionStage) => void,
): Promise<RetentionReport> {
  const { stop, resume, retentionRun } = service;
  const recording = sessionId !== null;
  if (!retentionRun || (recording && !(stop && resume)))
    return { recording, run: { ok: false, error: "forbidden" } };
  let stopped: RecordingControlResult<object> | undefined;
  if (recording) {
    onstage("stop");
    stopped = await stop!(sessionId);
    if (!stopped.ok) return { recording, stop: stopped };
  }
  onstage("delete");
  const run = await retentionRun(request);
  if (!recording || (run.ok && run.jobPending))
    return { recording, stop: stopped, run };
  onstage("resume");
  return { recording, stop: stopped, run, resume: await resume!() };
}

const failures: Record<string, string> = {
  clock_unstable:
    "端末の時計が大きく動いたので、削除を止めました。時計を確かめてから、やり直してください",
  step_limit: "一度に処理できる量を超えたので、削除を止めました",
  store_failed: "記録DBの処理に失敗したので、削除を止めました",
  invalid_response: "削除の結果を確認できませんでした",
};

/** The report as the screen shows it. */
export function retentionReportText(report: RetentionReport): {
  failed: boolean;
  lines: string[];
} {
  const { stop, run, resume } = report;
  if (stop && !stop.ok)
    return {
      failed: true,
      lines: [controlErrorLabel("stop", stop.error), "何も消していません"],
    };
  const lines: string[] = [];
  let failed = false;
  if (run && !run.ok) {
    failed = true;
    lines.push(controlErrorLabel("retention", run.error));
  } else if (run) {
    const count = `${run.deletedTicks.toLocaleString("ja-JP")} 回分の記録を消しました`;
    const until =
      run.fenceMs === null ? "" : `（${retentionTime(run.fenceMs)} より前）`;
    if (run.outcome === "completed") lines.push(count + until);
    else if (run.outcome === "remaining")
      lines.push(
        count + until,
        "時間がかかるので途中で区切りました。続きを消すには、もう一度実行してください",
      );
    else {
      failed = true;
      lines.push(
        failures[run.reason ?? ""] ??
          `削除を続けられませんでした（${run.reason ?? "理由不明"}）`,
      );
      if (run.deletedTicks > 0) lines.push(`そこまでに ${count}`);
    }
    if (run.jobPending)
      lines.push(
        "削除が途中で止まっています。「前の削除を終える」で終えるまで、記録を再開できません",
      );
  }
  if (resume && !resume.ok) {
    failed = true;
    const reason = controlErrorLabel("resume", resume.error);
    // Refused as it is: something else may be recording already.
    lines.push(
      resume.error === "not_allowed"
        ? `${reason}。記録しているかどうかは、状態を照会して確かめてください`
        : `記録は止まったままです。${reason}`,
    );
  } else if (resume) {
    lines.push(
      resume.phase === "running"
        ? "記録を再開しました"
        : "記録の再開を受け付けましたが、まだ始まっていません。少し待ってから状態を照会し、記録中になったことを確かめてください",
    );
    if (resume.owner !== "installed")
      lines.push(
        "記録操作の受付を準備できませんでした（registryの変更は使えません）",
      );
  } else if (!report.recording && run?.ok && !run.jobPending)
    lines.push("記録は止まったままです。「記録を再開」で開始します");
  return { failed, lines };
}
