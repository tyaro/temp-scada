/**
 * DB へ送る前のバッチ記録（S10b B4-5、batch-record-queue 設計 §4）: 待っている件数と
 * 理由、保留の一覧、管理者の操作の文。決めるのは server で、ここは文にするだけ。
 * 型は Rust の `crates/scada-server/src/automation/ledger/batch_{view,restore,decisions}.rs`。
 */
import {
  reasonText,
  timeText,
  type AutomationIssue,
  type AutomationStatus,
} from "./automations";
import type { BatchRow } from "./batch-record";

export type BatchSending =
  /** 復元されたかを、まだ照合していない。`error` は照合できない理由。 */
  | { kind: "notCompared"; error?: string }
  | {
      kind: "stopped";
      stop: {
        id: string;
        reason: "restored" | "number_differs";
        stoppedAtMs: number;
      };
    }
  /** 復元による停止は無い。Hub や DB が動いていることは示さない。 */
  | { kind: "allowed" };

/** DB Command の版ごとの列。先頭から 1 件ずつ送る。 */
export interface BatchLine {
  /** 小文字。 */
  hubId: string;
  command: string;
  contractVersion: string;
  waiting: number;
  /** 待っているうち、まだ送ったことの無い件数。 */
  neverSent: number;
  held: number;
  firstStoredAtMs?: number;
  firstReason?: string;
  stopped?: { reason: string; atMs: number };
  /** 適用中の定義での版。その DB Command が無いか、別の Hub なら無い。 */
  appliedVersion?: string;
}
export interface BatchQueue {
  /** false の間は、控えも送信も操作もしない。 */
  keepsChanges: boolean;
  sending: BatchSending;
  /** どのバッチも今は送れない理由。 */
  notSent?: string;
  limit: number;
  lines: BatchLine[];
}
export interface QueuedBatch {
  automationName: string;
  triggeredAtMs: number;
  hubId: string;
  /** `values` は入らない。 */
  batch: BatchRow;
  /** もう一度送るときの版。無ければ、列が違うので送れない。 */
  resendTo?: string;
}
export interface QueuedBatches {
  /** 古い順に 200 件まで。 */
  held: QueuedBatch[];
  /** 各列の先頭で待っているもの。 */
  first: QueuedBatch[];
}
export interface SameDestination {
  hubId: string;
  revision: number;
  command: string;
  from: string;
  to: string;
}

/**
 * 管理者がバッチについて決めること。`name` は一覧の釦と結果の文に、`target` は
 * 取り違えないよう確かめに出す。
 */
export type BatchChange =
  | {
      kind: "batchResend";
      runId: string;
      name: string;
      target: string;
      command: string;
      /** 控えたときの版。`confirmed` の版と違えば、登録先を確かめさせる。 */
      from: string;
      sent: boolean;
      confirmed: { changes: number; contractVersion: string };
    }
  | {
      kind: "batchDrop" | "batchHold";
      runId: string;
      name: string;
      target: string;
      sent: boolean;
      changes: number;
    }
  | {
      kind: "batchMove";
      name: string;
      target: string;
      count: number;
      same: SameDestination;
    }
  | { kind: "batchSendingResume"; name: string; stopId: string };

/**
 * 今の状態を読めているときだけしてよい操作か。バッチの操作は、取り消せないか、
 * DB への送信を始めるので、前の状態のままではさせない。処理を止めるのは妨げない。
 */
export const needsCurrentState = (change: { kind: string }) =>
  change.kind.startsWith("batch");

/** 一覧に出す、短くした Hub ID。全文は添え書きと確かめに出す。 */
export const shortHub = (hubId: string) =>
  hubId.length > 12 ? `${hubId.slice(0, 8)}…` : hubId;
const lineName = (line: BatchLine) =>
  `${line.command}（版 ${line.contractVersion}、Hub ${shortHub(line.hubId)}）`;

/** 待ちが長いとみなす時間（設計 §4）。 */
export const WAITS_LONG_MS = 5 * 60_000;

const sum = (lines: BatchLine[], of: "waiting" | "held") =>
  lines.reduce((total, line) => total + line[of], 0);
export const waitingCount = (queue: BatchQueue) => sum(queue.lines, "waiting");
export const heldCount = (queue: BatchQueue) => sum(queue.lines, "held");

export const lineKey = (of: {
  hubId: string;
  command: string;
  contractVersion: string;
}) => JSON.stringify([of.hubId, of.command, of.contractVersion]);
const lineOf = ({ hubId, batch }: QueuedBatch) =>
  lineKey({
    hubId,
    command: batch.command,
    contractVersion: batch.contractVersion,
  });

const usesBatches = (status: AutomationStatus) =>
  status.batches.lines.length > 0 ||
  (status.applied?.automations ?? []).some(
    (automation) => automation.action.kind === "batchRecord",
  );

const KEY_REFUSED = ["db_unauthorized", "db_forbidden"];
/** 止まった列を動かすためにすること。 */
function repairText(line: BatchLine): string {
  const { reason } = line.stopped!;
  if (KEY_REFUSED.includes(reason))
    return "DB 操作専用キーを登録し直すと、続きを送ります。";
  if (
    line.appliedVersion !== undefined &&
    line.appliedVersion !== line.contractVersion
  )
    return "新しい版は適用済みです。登録先が前と同じか確かめて、「DB へ送る前のバッチ」から新しい版で送ってください。";
  return "Hub と DB の側を確かめてから、編集モードの「自動の処理」で適用し直してください。";
}

/** 止まったままで困る列か。前の版で、待っているものも無ければ困らない。 */
const stopMatters = (line: BatchLine) =>
  line.stopped !== undefined &&
  (line.waiting > 0 || line.appliedVersion === line.contractVersion);

/** 「確かめること」に出す、バッチの待ち行列のこと。 */
export function batchIssues(
  status: AutomationStatus,
  now: number,
): AutomationIssue[] {
  const queue = status.batches;
  const { sending, lines } = queue;
  const out: AutomationIssue[] = [];
  const stopped = (key: string, text: string, more = {}) =>
    out.push({ key, kind: "batchStopped", name: "", text, ...more });
  if (!queue.keepsChanges && usesBatches(status))
    stopped(
      "batch:keeps",
      "server の処理の台帳（automation.db）が、停電のときに記録を失わない設定か確かめられません。バッチを控えることも、DB へ送ることも止めています。server の PC のディスクを確かめて、アプリを起動し直してください。",
    );
  if (sending.kind === "stopped")
    stopped(
      "batch:restored",
      `${
        sending.stop.reason === "restored"
          ? "台帳を控えから戻したため"
          : "台帳が、この server が前に使っていたものと違うため（控えから戻した、別の PC から写した、など）"
      }、DB への送信を止めています。バッチを控えることと、PLC への応答は続けています。戻した後の確かめが終わったら、再開してください。`,
      {
        atMs: sending.stop.stoppedAtMs,
        action: {
          kind: "batchSendingResume",
          name: "DB への送信",
          stopId: sending.stop.id,
        },
      },
    );
  else if (sending.kind === "notCompared" && sending.error !== undefined)
    stopped(
      "batch:compare",
      `台帳を控えから戻したものか確かめられないため、DB への送信を止めています（${sending.error}）。バッチを控えることは続けています。確かめられれば、自動で送り始めます。`,
    );
  if (waitingCount(queue) + heldCount(queue) >= queue.limit)
    stopped(
      "batch:full",
      `DB へ送る前の控えが上限の ${queue.limit} 件に達しました。新しいバッチを受けられず、PLC に失敗を返しています。`,
    );
  for (const line of lines) {
    if (stopMatters(line))
      stopped(
        `batch:stop:${lineKey(line)}`,
        `DB への送信が止まっています（${reasonText(line.stopped!.reason)}）。待っているバッチは ${line.waiting} 件です。${repairText(line)}`,
        { name: lineName(line), atMs: line.stopped!.atMs },
      );
    else if (
      line.firstStoredAtMs !== undefined &&
      now - line.firstStoredAtMs >= WAITS_LONG_MS
    )
      out.push({
        key: `batch:wait:${lineKey(line)}`,
        kind: "batchWaiting",
        name: lineName(line),
        count: line.waiting,
        text: `DB へまだ送れていないバッチが ${line.waiting} 件あります。${lineStateText(status, line)}。控えてあるので、送れるようになれば古い順に送ります。`,
        atMs: line.firstStoredAtMs,
      });
  }
  const held = heldCount(queue);
  if (held)
    out.push({
      key: "batch:held",
      kind: "batchHeld",
      name: "",
      count: held,
      text: `保留のバッチが ${held} 件あります。自動では送りません。「DB へ送る前のバッチ」で 1 件ずつ、もう一度送るか、送るのをやめるかを決めてください。`,
    });
  return out;
}

/** 列の今の様子。送れない理由は、列の外のことから順に見る。 */
export function lineStateText(
  status: AutomationStatus,
  line: BatchLine,
): string {
  const { keepsChanges, sending, notSent } = status.batches;
  if (line.stopped)
    return `止まっています（${reasonText(line.stopped.reason)}）`;
  if (!line.waiting) return "待っているものはありません";
  if (!keepsChanges) return "台帳の設定を確かめられず、止めています";
  if (sending.kind === "stopped") return "復元の確かめを待っています";
  if (
    status.hubId !== undefined &&
    status.hubId.trim().toLowerCase() !== line.hubId
  )
    return `控えたときの Hub（${line.hubId}）につながるのを待っています`;
  if (notSent !== undefined) return `送れません（${reasonText(notSent)}）`;
  if (sending.kind === "notCompared") return "送る前の確かめを待っています";
  return line.firstReason === undefined
    ? "順番に送ります"
    : `間を空けて送り直します（${reasonText(line.firstReason)}）`;
}

const batchName = ({ automationName, hubId, batch }: QueuedBatch) =>
  `${automationName} のバッチ ${batch.batchId}（${batch.recordName}、Hub ${shortHub(hubId)}）`;
const batchTarget = ({ hubId, batch }: QueuedBatch) =>
  `対象: 記録の名前 ${batch.recordName}、バッチの識別 ${batch.batchId}、DB Command ${batch.command}（版 ${batch.contractVersion}）、Hub ${hubId}。`;
const mayBeRecorded = (batch: BatchRow) => batch.sentAtMs !== undefined;

export const resendPlace = (runId: string) => `batch-resend:${runId}`;
export const dropPlace = (runId: string) => `batch-drop:${runId}`;
export const holdPlace = (line: BatchLine) => `batch-hold:${lineKey(line)}`;
export const movePlace = (line: BatchLine) => `batch-move:${lineKey(line)}`;

/** 列が違って送れなければ null。 */
export function resendOf(queued: QueuedBatch): BatchChange | null {
  const { batch, resendTo } = queued;
  if (resendTo === undefined) return null;
  return {
    kind: "batchResend",
    runId: batch.runId,
    name: batchName(queued),
    target: batchTarget(queued),
    command: batch.command,
    from: batch.contractVersion,
    sent: mayBeRecorded(batch),
    confirmed: { changes: batch.changes, contractVersion: resendTo },
  };
}
export const dropOf = (queued: QueuedBatch): BatchChange => ({
  kind: "batchDrop",
  runId: queued.batch.runId,
  name: batchName(queued),
  target: batchTarget(queued),
  sent: mayBeRecorded(queued.batch),
  changes: queued.batch.changes,
});
/** 列の先頭を保留にする。答えを待っている間はできない。 */
export function holdOf(
  line: BatchLine,
  batches: QueuedBatches | null,
): BatchChange | null {
  const first = batches?.first.find((row) => lineOf(row) === lineKey(line));
  if (!first || first.batch.sending) return null;
  return {
    kind: "batchHold",
    runId: first.batch.runId,
    name: batchName(first),
    target: batchTarget(first),
    sent: mayBeRecorded(first.batch),
    changes: first.batch.changes,
  };
}
/** 前の版で控え、まだ送ったことの無いものを、適用中の版で送る。 */
export function moveOf(
  status: AutomationStatus,
  line: BatchLine,
): BatchChange | null {
  const to = line.appliedVersion;
  if (
    !status.applied ||
    to === undefined ||
    to === line.contractVersion ||
    !line.neverSent
  )
    return null;
  return {
    kind: "batchMove",
    name: lineName(line),
    target: `対象: DB Command ${line.command}（版 ${line.contractVersion}）、Hub ${line.hubId}。`,
    count: line.neverSent,
    same: {
      hubId: status.applied.hubId,
      revision: status.applied.revision,
      command: line.command,
      from: line.contractVersion,
      to,
    },
  };
}

/** その場所で今できる操作。無ければ undefined。 */
export function batchChangeAt(
  status: AutomationStatus,
  batches: QueuedBatches | null,
  at: string,
): BatchChange | null | undefined {
  for (const line of status.batches.lines) {
    if (at === holdPlace(line)) return holdOf(line, batches);
    if (at === movePlace(line)) return moveOf(status, line);
  }
  for (const row of batches?.held ?? []) {
    if (at === resendPlace(row.batch.runId)) return resendOf(row);
    if (at === dropPlace(row.batch.runId)) return dropOf(row);
  }
  return undefined;
}

const UNKNOWN_BEFORE = "前に送った分が DB に記録されたかは、分かっていません。";
const sameTable = (command: string, from: string, to: string) =>
  `Hub の DB Command「${command}」の登録先の DB と表が、版 ${from} のときと同じことを、先に確かめてください。違う表へ送ると、別の場所に記録されます。`;

export function batchChangeText(change: BatchChange): {
  open: string;
  confirm: string;
  yes: string;
  done: string;
} {
  const name = `「${change.name}」`;
  switch (change.kind) {
    case "batchResend": {
      const to = change.confirmed.contractVersion;
      return {
        open: "もう一度送る…",
        confirm: [
          change.target,
          `${name}を、控えた値のまま、もう一度 DB へ送ります。`,
          to === change.from
            ? ""
            : `控えたときの版 ${change.from} ではなく、適用中の版 ${to} で送ります。${sameTable(change.command, change.from, to)}`,
          change.sent
            ? `${UNKNOWN_BEFORE}同じ番号の行が DB にあれば、2 行にはならず、また保留になります。`
            : "原因が残っていれば、また保留になります。",
        ].join(""),
        yes: "もう一度送る",
        done: `${name}を、もう一度送ることにしました。DB に記録できたかは、実行記録の「バッチの内容」で確かめてください。`,
      };
    }
    case "batchDrop":
      return {
        open: "送るのをやめる…",
        confirm: `${change.target}${name}を DB へ送るのをやめます。${change.sent ? UNKNOWN_BEFORE : "この server からは DB に記録されません。"}取り消せません。控えた値は実行記録と一緒に残りますが、古くなると消えます。PLC が同じ番号・同じ値で要求し直しても、送りません。`,
        yes: "送るのをやめる",
        done: `${name}を送るのをやめました。`,
      };
    case "batchHold":
      return {
        open: "先頭を保留にする…",
        confirm: `${change.target}${name}を保留にして、次のバッチから送ります。保留にしたものは、もう一度送ると決めるまで送りません。`,
        yes: "保留にする",
        done: `${name}を保留にしました。`,
      };
    case "batchMove": {
      const { command, from, to } = change.same;
      return {
        open: "新しい版で送る…",
        confirm: `${change.target}版 ${from} で控え、まだ送ったことの無い ${change.count} 件を、適用中の版 ${to} で送ります。${sameTable(command, from, to)}列が違うものは保留になります。前に送った印のあるものは変えません。`,
        yes: "登録先は同じ。送る",
        done: `${name}を新しい版で送ることにしました。`,
      };
    }
    case "batchSendingResume":
      return {
        open: "送信を再開…",
        confirm:
          "台帳に残っているバッチを、古い順に DB へ送り始めます。控えを取った後に送ったものは、DB に既にあるため、重複として保留になります。控えを取った後に受けて、この台帳に無いバッチは戻りません。先に DB の記録と PLC の側の記録を突き合わせてください。前の PC から替えたときは、前の PC のアプリが止まっていることも確かめてください。",
        yes: "確かめた。再開する",
        done: "DB への送信を再開しました。",
      };
  }
}

const decisionTexts: Record<NonNullable<BatchRow["decision"]>["kind"], string> =
  {
    resent: "もう一度送ると決めた",
    moved: "新しい版で送ると決めた",
    held: "保留にした",
    dropped: "送るのをやめた",
  };
/** 管理者が最後に決めたこと。 */
export function decisionText({ decision }: BatchRow): string | null {
  return decision
    ? `${decision.user} が${decisionTexts[decision.kind]}（${timeText(decision.atMs)}）`
    : null;
}

/** 保留の理由。 */
export function heldText(queued: QueuedBatch): string {
  const { batch, resendTo } = queued;
  return [
    batch.reason ? reasonText(batch.reason) : "理由の記録がありません",
    mayBeRecorded(batch) ? "DB に記録されたか分かりません" : "",
    resendTo === undefined ? "適用中の版とは列が違うため、送れません" : "",
  ]
    .filter(Boolean)
    .join("。");
}
