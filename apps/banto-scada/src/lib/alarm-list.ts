import type { AlarmSnapshot } from "./alarm-mirror";
import { alarmTextOf, type AlarmText } from "./alarm-text";
import { ALARM_SEVERITIES, type AlarmSeverity } from "./alarms";
import { ALARM_VIEW_LABELS, conditionDisplay } from "./alarm-view";
import {
  ALARM_ENGINE_UNAVAILABLE_LABELS,
  ALARM_STATUS_LABELS,
  ALARM_UNAVAILABLE_LABELS,
  SEVERITY_RANK,
  alarmOrderOf,
  engineUnavailableText,
  serverUnmonitored,
  formatAlarmBannerTime,
  labelOf,
  newerFirst,
  severityOf,
} from "./alarm-banner";
import type { DisplayLocale } from "./localization.svelte";
import type {
  AlarmAckResult,
  AlarmEventRead,
  AlarmHistoryQuery,
  UnackedOccurrence,
} from "./project-file-service";

/**
 * アラーム一覧の窓の行の導出（純関数）。仕様: docs/design/graphics/alarm-list.md、
 * docs/design/runtime/alarm-stage3-design.md §5.5・§6・§7。
 * 状態の導出（conditionDisplay）・新しい順・severity の扱い・理由のラベルは小札と帯の
 * モジュールのものを使う。
 */

export type AlarmListFilter = "all" | "unavailable";

/** 行の状態。Normal（発生待ちを含む）は評価不能のときだけ行になる。 */
export type AlarmListRowState =
  "activeUnacked" | "activeAcked" | "returnedUnacked" | "normal";

/** 名前とメッセージは、訳があれば運転の言語（`alarmTextOf`）。 */
export interface AlarmListRow extends AlarmText {
  conditionId: string;
  /** ACK で送る回（§6「見ている回を指す」）。Normal の行は null。 */
  occurrence: string | null;
  recurrence: number;
  state: AlarmListRowState;
  /** 状態の文字（「未確認（発生中）」「発生中」「復帰・未確認」「正常」）。 */
  stateText: string;
  /** 未確認（ActiveUnacked・ReturnedUnacked）で、ACK の対象。 */
  unacked: boolean;
  severity: AlarmSeverity;
  severityText: string;
  limitLabel: string | null;
  /** 発生の時刻 `M/D HH:mm:ss`（無ければ「—」）。 */
  time: string;
  /** condition 単位の評価不能の理由（§4.5）。無ければ null。 */
  unavailable: string | null;
  unavailableText: string;
  /** scada-server の写し: 評価不能の間に変わった（§5.1、change の events の印）。 */
  changedWhileUnavailable: boolean;
}

export interface AlarmListCurrent {
  /** Engine が動いていない・履歴に書けない・revision の違いなどの理由（上から出す）。 */
  notices: string[];
  /** Engine 単位の評価不能の行（先頭に 1 行）。 */
  engineRow: string | null;
  rows: AlarmListRow[];
  /** ACK を送れる（Engine が動いていて、履歴に書ける。共有の写しは最新のときだけ）。 */
  canAck: boolean;
}

export interface AlarmListContext {
  /** 警報の feed がある（デスクトップ版・e2e のモック）。 */
  feed: boolean;
  /** snapshot の取得の失敗。 */
  readError?: string | null;
  projectId: string;
  projectRevision: number;
  /** 名前とメッセージの言語。無ければ原文。 */
  locale?: DisplayLocale | null;
}

const SEVERITY_TEXT = new Map(ALARM_SEVERITIES);

/** 「現在」タブの行と理由。 */
export function alarmListCurrent(
  snapshot: AlarmSnapshot | null,
  context: AlarmListContext,
  filter: AlarmListFilter = "all",
): AlarmListCurrent {
  const stopped = (notice: string): AlarmListCurrent => ({
    notices: [notice],
    engineRow: null,
    rows: [],
    canAck: false,
  });
  if (!context.feed)
    return stopped(
      "警報の Engine がありません（ブラウザ版）。アラーム一覧はデスクトップ版で使えます。",
    );
  if (context.readError)
    return stopped(`警報の状態を取得できません（${context.readError}）`);
  if (!snapshot) return stopped("警報の状態を受け取っていません");
  if (serverUnmonitored(snapshot))
    return stopped(
      `監視できていません（${engineUnavailableText(snapshot, snapshot.status)}）`,
    );
  if (snapshot.status !== "running" || !snapshot.engine)
    return stopped(
      `警報の Engine が動いていません（${labelOf(ALARM_STATUS_LABELS, snapshot.status)}）`,
    );

  const notices: string[] = [...serverEngineNotices(snapshot)];
  if (snapshot.historyWriteFailure)
    notices.push(
      `履歴に書けません（未記録 ${snapshot.historyWriteFailure.unrecordedEvents} 件）。書けるようになるまで ACK できません。`,
    );
  if (
    snapshot.monitored?.projectId !== context.projectId ||
    (snapshot.applied && snapshot.applied.projectId !== context.projectId)
  )
    notices.push(
      "別の Project を監視中です。一覧は適用中の定義の名前で出します。",
    );
  else if (
    snapshot.applied &&
    snapshot.applied.projectRevision !== context.projectRevision
  )
    notices.push(
      `編集中の Project（revision ${context.projectRevision}）と適用中の定義（revision ${snapshot.applied.projectRevision}）が違います。一覧は適用中の定義で出します。`,
    );

  const engine = snapshot.engine;
  const engineRow = engine.unavailable
    ? `監視できていません（${engineUnavailableText(snapshot, engine.unavailable)}）`
    : null;
  const displays = snapshot.applied?.displays ?? {};
  const rows: (AlarmListRow & { order: ReturnType<typeof alarmOrderOf> })[] =
    [];
  for (const [id, condition] of Object.entries(engine.conditions)) {
    const display = conditionDisplay(condition);
    const normal = display === "normal" || display === "pending";
    // Normal で評価不能なだけの condition は、Engine 単位の評価不能の行にまとめる。
    if (normal && (condition.unavailable === null || engineRow)) continue;
    if (filter === "unavailable" && condition.unavailable === null) continue;
    const info = Object.hasOwn(displays, id) ? displays[id] : undefined;
    const state: AlarmListRowState = normal ? "normal" : display;
    const severity = severityOf(info?.severity);
    rows.push({
      conditionId: id,
      occurrence: normal ? null : condition.occurrence,
      recurrence: condition.recurrence,
      state,
      stateText: ALARM_VIEW_LABELS[state],
      unacked: state === "activeUnacked" || state === "returnedUnacked",
      severity,
      severityText: SEVERITY_TEXT.get(severity) ?? severity,
      ...alarmTextOf(snapshot.applied, id, context.locale ?? null),
      limitLabel: info?.limitLabel ?? null,
      time: normal ? "—" : formatAlarmBannerTime(condition.occurredAtMs),
      unavailable: condition.unavailable,
      unavailableText:
        condition.unavailable === null
          ? ""
          : labelOf(ALARM_UNAVAILABLE_LABELS, condition.unavailable),
      changedWhileUnavailable: condition.changedWhileUnavailable === true,
      order: alarmOrderOf(id, condition),
    });
  }
  // 未確認を上に → severity の高い順 → 新しい順（§4.4）。
  rows.sort(
    (a, b) =>
      Number(b.unacked) - Number(a.unacked) ||
      SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity] ||
      newerFirst(a.order, b.order),
  );
  return {
    notices,
    engineRow,
    rows: rows.map(({ order: _order, ...row }) => row),
    canAck:
      !snapshot.historyWriteFailure &&
      (!snapshot.server || snapshot.server.current),
  };
}

/** 評価不能の間に変わった行の印（§5.1）と、その説明（title）。 */
export const CHANGED_WHILE_UNAVAILABLE = {
  mark: "監視できない間に変化",
  title:
    "評価できない間に状態が変わりました。その間の値の動きは確かめられていません。",
} as const;

/**
 * 警報サーバーの Engine の状態の案内（scada-server の写しだけ、§5.1）。行は残す。
 * - `reconciling`: 再起動などの後、初期値を照らし合わせている。
 * - `store_error`: 警報サーバーが履歴に書けない。
 */
export function serverEngineNotices(snapshot: AlarmSnapshot): string[] {
  const engine = snapshot.server?.engine;
  if (!engine) return [];
  const notices: string[] = [];
  if (engine.state === "reconciling")
    notices.push(
      `警報サーバー: 初期値の照合中${engine.pendingReconcile !== null ? `（残り ${engine.pendingReconcile} 件）` : ""}。照合が終わるまで表示が変わることがあります。`,
    );
  if (engine.storeError !== null)
    notices.push(
      `警報サーバー: 履歴に書けません（${engine.storeError}）。書けるようになるまで記録が残りません。`,
    );
  return notices;
}

/** 選んだ行の回（condition id ごと）。選んだ時の回を持つ。 */
export type AlarmAckSelection = ReadonlyMap<
  string,
  { readonly occurrence: string; readonly recurrence: number }
>;

/** 選んだ回が、いま表示している行の回と同じか（再発生・新しい回なら選択は外れる）。 */
export function alarmRowSelected(
  row: AlarmListRow,
  selection: AlarmAckSelection,
): boolean {
  const chosen = selection.get(row.conditionId);
  return (
    !!chosen &&
    row.occurrence === chosen.occurrence &&
    row.recurrence === chosen.recurrence
  );
}

/**
 * ACK で送る回（§6）。画面が持つ最新の snapshot の未確認の行だけを
 * (conditionId, occurrence, recurrence) で返す。`selection` を渡すと、選んだ時の回と
 * 同じ行に絞る（選んで ACK）。選んだ後に再発生・新しい回になった行は送らない。
 */
export function alarmAckTargets(
  rows: readonly AlarmListRow[],
  selection?: AlarmAckSelection,
): UnackedOccurrence[] {
  return rows
    .filter(
      (row) =>
        row.unacked &&
        row.occurrence !== null &&
        (!selection || alarmRowSelected(row, selection)),
    )
    .map((row) => ({
      conditionId: row.conditionId,
      occurrence: row.occurrence!,
      recurrence: row.recurrence,
    }));
}

/** ACK の結果の文字（行ごとに出す）。 */
export function alarmAckResultText(result: AlarmAckResult["result"]): string {
  if (result.text !== undefined) return result.text;
  switch (result.kind) {
    case "accepted":
      return "受理";
    case "otherOccurrence":
      return "別の回（最新の回を表示しています）";
    case "alreadyAcked":
      return "確認済み";
    case "notFound":
      return "無い（適用中の定義にありません）";
    case "historyUnavailable":
      return "履歴に書けない";
    case "engineStopped":
      return result.reason
        ? `Engine 停止中（${labelOf(ALARM_STATUS_LABELS, result.reason)}）`
        : "Engine 停止中";
    default:
      return result.reason ? `失敗（${result.reason}）` : "失敗";
  }
}

/** 要求ごと拒まれた ACK（認可など。§6）の文字。 */
export function alarmAckRefusalText(reason: string): string {
  switch (reason) {
    case "unauthorized":
      return "ACK には管理者または編集者でのログインが必要です。";
    case "forbidden":
      return "ACK は管理者または編集者が行えます。";
    case "auth_unavailable":
    case "auth_failed":
    case "auth_phase_unavailable":
      return "認証を確かめられないため ACK できません。";
    default:
      return `ACK できませんでした（${reason}）。`;
  }
}

/**
 * ブザーの状態の文字（設計§6）。`feed` は警報の host がブザー停止を受けられるか
 * （browser 版は無い）。Engine が動いていない snapshot は鳴らすものなしとして読む。
 */
export function alarmBuzzerText(
  snapshot: AlarmSnapshot | null,
  feed: boolean,
): string {
  if (!feed) return "ブザー: この版では鳴らしません";
  switch (snapshot?.engine ? (snapshot.buzzer ?? "quiet") : "quiet") {
    case "ringing":
      return "ブザー: 鳴っています";
    case "silenced":
      return "ブザー: 停止中（新しい警報・再発生でまた鳴ります）";
    default:
      return "ブザー: 鳴らす警報はありません";
  }
}

/** 履歴の種類（`alarm_history` の kind）と日本語ラベル。先頭は絞り込みの選択肢に出す。 */
export const ALARM_EVENT_KINDS: readonly [string, string][] = [
  ["occurred", "発生"],
  ["reoccurred", "再発生"],
  ["returned", "復帰"],
  ["acked", "確認（ACK）"],
  ["autoAcked", "自動確認"],
  ["unavailableStarted", "評価不能の開始"],
  ["unavailableEnded", "評価不能の終了"],
  ["engineUnavailableStarted", "監視不能の開始"],
  ["engineUnavailableEnded", "監視不能の終了"],
  ["ended", "終了"],
  ["definitionsApplied", "定義の適用"],
  ["engineStarted", "Engine 開始"],
  ["engineStopped", "Engine 停止"],
  ["projectSwitched", "Project の切替"],
  ["definitionChanged", "定義の変更で終了"],
  ["definitionDeleted", "定義の削除で終了"],
  ["connectionChanged", "接続先の変更で終了"],
  ["unrecordedPeriod", "記録できなかった期間"],
  ["unknownPeriod", "記録の無い期間"],
  ["previousSessionState", "前回の終わりの状態"],
  ["previousEngineUnavailable", "前回の監視不能"],
  ["stoppedState", "停止時の状態"],
  ["stoppedEngineUnavailable", "停止時の監視不能"],
];
const EVENT_KIND_TEXT: Readonly<Record<string, string>> =
  Object.fromEntries(ALARM_EVENT_KINDS);
const END_REASON_TEXT: Readonly<Record<string, string>> = {
  definitionChanged: "定義の変更",
  definitionDeleted: "定義の削除",
  connectionChanged: "接続先の変更",
};

export interface AlarmHistoryRow {
  seq: number;
  time: string;
  kind: string;
  kindText: string;
  name: string;
  message: string;
  limitLabel: string;
  /** 判定の限界（数値）。無ければ空。 */
  limit: string;
  /** 判定の値。無ければ空。 */
  value: string;
  /** 値の source timestamp。無ければ空。 */
  sourceTime: string;
  /** 確認者・理由など。 */
  note: string;
  /** 行の警報の id（無ければ空）。 */
  alarmId: string;
  /** scada-server の履歴で、行の Project が今の適用と違う・不明（§5.3）。 */
  otherProject: boolean;
}

/** §5.3 の「別の Project／不明」。 */
export const OTHER_PROJECT_TEXT = "別の Project／不明";

/**
 * 履歴の行を出す文脈（scada-server の履歴だけ）。今の適用の Project と、その表示の情報
 * （行に表示の情報が無いので、同じ Project の行は今の名前で引く）。
 */
export interface AlarmHistoryContext {
  readonly projectId: string | null;
  readonly displays?: Readonly<
    Record<string, import("./alarm-mirror").AlarmConditionDisplay>
  >;
}

function formatValue(value: unknown): string {
  if (typeof value === "boolean") return value ? "ON" : "OFF";
  if (typeof value === "number" || typeof value === "string")
    return String(value);
  return "";
}

/** 履歴の 1 件の行。 */
export function alarmHistoryRow(
  read: AlarmEventRead,
  context: AlarmHistoryContext | null = null,
): AlarmHistoryRow {
  const { event } = read;
  // scada-server の行（projectId を持つ）: Project が今の適用と同じときだけ今の名前で引く。
  // 警報の行は Project が不明（null）でも印を付ける。警報の id の無い行（適用・Engine の
  // 監視不能など）は、別の Project と分かるときだけ。
  const serverRow = read.projectId !== undefined;
  const otherProject =
    serverRow &&
    (read.projectId === null
      ? event.conditionId !== null
      : read.projectId !== (context?.projectId ?? null));
  const display =
    read.display ??
    (serverRow && !otherProject && event.conditionId !== null
      ? (context?.displays?.[event.conditionId] ?? null)
      : null);
  const detail = (event.detail ?? {}) as Record<string, unknown>;
  const judgement =
    detail.judgement && typeof detail.judgement === "object"
      ? (detail.judgement as Record<string, unknown>)
      : {};
  const reason = typeof detail.reason === "string" ? detail.reason : "";
  const notes: string[] = [];
  if (typeof detail.user === "string") notes.push(`確認者 ${detail.user}`);
  if (reason)
    notes.push(
      event.kind === "ended"
        ? labelOf(END_REASON_TEXT, reason)
        : event.kind.startsWith("engineUnavailable")
          ? labelOf(ALARM_ENGINE_UNAVAILABLE_LABELS, reason)
          : event.kind.startsWith("unavailable")
            ? labelOf(ALARM_UNAVAILABLE_LABELS, reason)
            : labelOf(ALARM_STATUS_LABELS, reason),
    );
  if (detail.unacked === true) notes.push("未確認のまま");
  if (otherProject) notes.push(OTHER_PROJECT_TEXT);
  const source =
    typeof judgement.sourceTimestampMs === "number"
      ? formatAlarmBannerTime(judgement.sourceTimestampMs)
      : "";
  return {
    seq: read.seq,
    time: formatAlarmBannerTime(event.atMs),
    kind: event.kind,
    kindText: labelOf(EVENT_KIND_TEXT, event.kind),
    name: display?.name ?? event.conditionId ?? "",
    message: display?.message ?? "",
    limitLabel: display?.limitLabel ?? "",
    limit: formatValue(judgement.limit),
    value: formatValue(judgement.value),
    sourceTime: source,
    note: notes.join("・"),
    alarmId: event.conditionId ?? "",
    otherProject,
  };
}

/** 履歴の 1 回の取得の件数。返った件数がこれと同じなら続きがある。 */
export const ALARM_HISTORY_PAGE = 100;

/**
 * 履歴の照会の条件。期間は `datetime-local` の値（ローカル時刻）で、空なら制限しない。
 * 開始が終了より後なら issue を返す。
 */
export function alarmHistoryQuery(
  input: { from: string; to: string; kind: string },
  beforeSeq: number | null = null,
): { query: AlarmHistoryQuery } | { issue: string } {
  const parse = (value: string): number | null | undefined => {
    if (!value) return null;
    const ms = new Date(value).getTime();
    return Number.isFinite(ms) ? ms : undefined;
  };
  const fromMs = parse(input.from),
    toMs = parse(input.to);
  if (fromMs === undefined || toMs === undefined)
    return { issue: "期間の日時を正しく入れてください。" };
  if (fromMs !== null && toMs !== null && fromMs > toMs)
    return { issue: "開始は終了より前にしてください。" };
  return {
    query: {
      beforeSeq,
      fromMs,
      toMs,
      kind: input.kind || null,
      limit: ALARM_HISTORY_PAGE,
    },
  };
}

/**
 * 続きをたどる間に警報サーバーの履歴が作り直された案内（§5.3）。`reading` は先頭から
 * 読み直している（失敗したら失敗の文は別に出す）、`reread` は読み直せた。
 */
export type AlarmHistoryReplaced = "reading" | "reread" | null;

export function alarmHistoryReplacedText(
  state: AlarmHistoryReplaced,
): string | null {
  if (!state) return null;
  const base = "警報サーバーの履歴が作り直されました（復元など）。";
  return state === "reread" ? `${base}先頭から読み直しました。` : base;
}

/**
 * この端末の取りこぼしの案内（オーナーの依頼、P6b-2c）。消すか履歴を開くまで残す。
 * 新しい取りこぼし（`id` が進んだ）は、出している案内の間に足す（始まりは早い方）。
 */
export interface AlarmMissedNotice {
  readonly seenId: number;
  readonly shown: { readonly fromMs: number; readonly toMs: number } | null;
}

export function nextAlarmMissedNotice(
  notice: AlarmMissedNotice,
  missed:
    | readonly {
        readonly id: number;
        readonly fromMs: number;
        readonly toMs: number;
      }[]
    | null
    | undefined,
): AlarmMissedNotice {
  // まだ見ていない間（`id` が進んだもの）をすべて足す。
  const fresh = (missed ?? []).filter((gap) => gap.id > notice.seenId);
  if (fresh.length === 0) return notice;
  const fromMs = Math.min(...fresh.map((gap) => gap.fromMs));
  const toMs = Math.max(...fresh.map((gap) => gap.toMs));
  return {
    seenId: Math.max(...fresh.map((gap) => gap.id)),
    shown: notice.shown
      ? {
          fromMs: Math.min(notice.shown.fromMs, fromMs),
          toMs: Math.max(notice.shown.toMs, toMs),
        }
      : { fromMs, toMs },
  };
}

export function alarmMissedText(shown: {
  readonly fromMs: number;
  readonly toMs: number;
}): string {
  // 時刻はこの端末の時計。履歴の時刻は警報サーバーの時計で、ずれを確かめられないので
  // 期間で絞らずに案内する（#547 オーナー）。
  return `この端末で警報の知らせを取りこぼしました（この端末の時計で ${formatAlarmBannerTime(shown.fromMs)}〜${formatAlarmBannerTime(shown.toMs)}）。取りこぼした間の発生・復帰は「警報履歴を開く」で確かめてください。履歴は新しい順で、多いときは「続きを読む」でさかのぼれます（履歴の時刻は警報サーバーの時計です）。`;
}
