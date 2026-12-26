import type { AlarmSnapshot } from "./alarm-mirror";
import { alarmTextOf, type AlarmText } from "./alarm-text";
import { alarmLabelsUnsupported } from "./alarm-labels";
import {
  ALARM_ROW_KINDS,
  MAX_LABEL_CONDITIONS,
  alarmLabelConditions,
  type AlarmLabelChoice,
  type AlarmLabels,
  type AlarmTableTab,
} from "./alarm-tables";
import type { AlarmSeverity } from "./alarms";
import { alarmStateText, conditionDisplay } from "./alarm-view";
import {
  SEVERITY_RANK,
  alarmOrderOf,
  alarmStatusText,
  alarmUnavailableText,
  engineUnavailableText,
  serverUnmonitored,
  formatAlarmBannerTime,
  labelOf,
  newerFirst,
  severityOf,
} from "./alarm-banner";
import type { DisplayLocale } from "./localization.svelte";
import * as m from "./paraglide/messages.js";
import { serverAckResultText } from "./alarm-server-session";
import type {
  AlarmAckBy,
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
  /** 適用中の定義の種別と区分（server の写しだけ）。 */
  labels?: AlarmLabels;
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
  /** 表示の言語。無ければ、名前とメッセージは原文、ほかの文は日本語。 */
  locale?: DisplayLocale | null;
}

/** 重要度の文字。 */
export function alarmSeverityText(
  severity: AlarmSeverity,
  locale: DisplayLocale = "ja",
): string {
  switch (severity) {
    case "high":
      return m.alarm_severity_high({}, { locale });
    case "medium":
      return m.alarm_severity_medium({}, { locale });
    case "low":
      return m.alarm_severity_low({}, { locale });
  }
}

/** 「現在」タブの行と理由。 */
export function alarmListCurrent(
  snapshot: AlarmSnapshot | null,
  context: AlarmListContext,
  filter: AlarmListFilter = "all",
): AlarmListCurrent {
  const locale = context.locale ?? "ja";
  const stopped = (notice: string): AlarmListCurrent => ({
    notices: [notice],
    engineRow: null,
    rows: [],
    canAck: false,
  });
  const unmonitored = (key: string) =>
    m.alarm_list_unmonitored(
      { reason: engineUnavailableText(snapshot, key, locale) },
      { locale },
    );
  if (!context.feed) return stopped(m.alarm_list_no_feed({}, { locale }));
  if (context.readError)
    return stopped(
      m.alarm_list_read_error({ reason: context.readError }, { locale }),
    );
  if (!snapshot) return stopped(m.alarm_list_no_snapshot({}, { locale }));
  if (serverUnmonitored(snapshot)) return stopped(unmonitored(snapshot.status));
  if (snapshot.status !== "running" || !snapshot.engine)
    return stopped(
      m.alarm_list_not_running(
        { reason: alarmStatusText(snapshot.status, locale) },
        { locale },
      ),
    );

  const notices: string[] = [...serverEngineNotices(snapshot, locale)];
  if (alarmLabelsUnsupported(snapshot))
    notices.push(m.alarm_list_labels_unsupported({}, { locale }));
  if (snapshot.historyWriteFailure)
    notices.push(
      m.alarm_list_history_error(
        { count: snapshot.historyWriteFailure.unrecordedEvents },
        { locale },
      ),
    );
  if (
    snapshot.monitored?.projectId !== context.projectId ||
    (snapshot.applied && snapshot.applied.projectId !== context.projectId)
  )
    notices.push(m.alarm_list_other_project({}, { locale }));
  else if (
    snapshot.applied &&
    snapshot.applied.projectRevision !== context.projectRevision
  )
    notices.push(
      m.alarm_list_other_revision(
        {
          project: context.projectRevision,
          applied: snapshot.applied.projectRevision,
        },
        { locale },
      ),
    );

  const engine = snapshot.engine;
  const engineRow = engine.unavailable ? unmonitored(engine.unavailable) : null;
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
      stateText: alarmStateText(state, locale),
      unacked: state === "activeUnacked" || state === "returnedUnacked",
      severity,
      severityText: alarmSeverityText(severity, locale),
      ...alarmTextOf(snapshot.applied, id, context.locale ?? null),
      limitLabel: info?.limitLabel ?? null,
      time: normal ? "—" : formatAlarmBannerTime(condition.occurredAtMs),
      unavailable: condition.unavailable,
      unavailableText:
        condition.unavailable === null
          ? ""
          : alarmUnavailableText(condition.unavailable, locale),
      changedWhileUnavailable: condition.changedWhileUnavailable === true,
      ...(condition.labels ? { labels: condition.labels } : {}),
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

/**
 * 警報サーバーの Engine の状態の案内（scada-server の写しだけ、§5.1）。行は残す。
 * - `reconciling`: 再起動などの後、初期値を照らし合わせている。
 * - `store_error`: 警報サーバーが履歴に書けない。
 */
export function serverEngineNotices(
  snapshot: AlarmSnapshot,
  locale: DisplayLocale = "ja",
): string[] {
  const engine = snapshot.server?.engine;
  if (!engine) return [];
  const notices: string[] = [];
  if (engine.state === "reconciling")
    notices.push(
      engine.pendingReconcile !== null
        ? m.alarm_list_server_reconciling_left(
            { count: engine.pendingReconcile },
            { locale },
          )
        : m.alarm_list_server_reconciling({}, { locale }),
    );
  if (engine.storeError !== null)
    notices.push(
      m.alarm_list_server_store_error(
        { reason: engine.storeError },
        { locale },
      ),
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

/** ACK の結果の文字（行ごとに出す）。空なら何も出さない。 */
export function alarmAckResultText(
  result: AlarmAckResult["result"],
  locale: DisplayLocale = "ja",
): string {
  if (result.server !== undefined)
    return serverAckResultText(result.server, locale);
  switch (result.kind) {
    case "accepted":
      return m.alarm_ack_accepted({}, { locale });
    case "otherOccurrence":
      return m.alarm_ack_other_occurrence({}, { locale });
    case "alreadyAcked":
      return m.alarm_ack_already({}, { locale });
    case "notFound":
      return m.alarm_ack_not_found({}, { locale });
    case "historyUnavailable":
      return m.alarm_ack_history_unavailable({}, { locale });
    case "engineStopped":
      return result.reason
        ? m.alarm_ack_engine_stopped_reason(
            { reason: alarmStatusText(result.reason, locale) },
            { locale },
          )
        : m.alarm_ack_engine_stopped({}, { locale });
    default:
      return result.reason
        ? m.alarm_ack_failed_reason({ reason: result.reason }, { locale })
        : m.alarm_ack_failed({}, { locale });
  }
}

/** 要求ごと拒まれた ACK（認可など。§6）の文字。 */
export function alarmAckRefusalText(
  reason: string,
  locale: DisplayLocale = "ja",
): string {
  switch (reason) {
    case "unauthorized":
      return m.alarm_ack_refused_login({}, { locale });
    case "forbidden":
      return m.alarm_ack_refused_role({}, { locale });
    case "auth_unavailable":
    case "auth_failed":
    case "auth_phase_unavailable":
      return m.alarm_ack_refused_auth({}, { locale });
    default:
      return m.alarm_ack_refused({ reason }, { locale });
  }
}

/**
 * ブザーの状態の文字（設計§6）。`feed` は警報の host がブザー停止を受けられるか
 * （browser 版は無い）。Engine が動いていない snapshot は鳴らすものなしとして読む。
 */
export function alarmBuzzerText(
  snapshot: AlarmSnapshot | null,
  feed: boolean,
  locale: DisplayLocale = "ja",
): string {
  if (!feed) return m.alarm_buzzer_none_here({}, { locale });
  switch (snapshot?.engine ? (snapshot.buzzer ?? "quiet") : "quiet") {
    case "ringing":
      return m.alarm_buzzer_ringing({}, { locale });
    case "silenced":
      return m.alarm_buzzer_silenced({}, { locale });
    default:
      return m.alarm_buzzer_quiet({}, { locale });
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
const EVENT_KIND_TEXT_EN: Readonly<Record<string, string>> = {
  occurred: "Occurred",
  reoccurred: "Recurred",
  returned: "Returned",
  acked: "Acknowledged (ACK)",
  autoAcked: "Acknowledged automatically",
  unavailableStarted: "Evaluation lost",
  unavailableEnded: "Evaluation restored",
  engineUnavailableStarted: "Monitoring lost",
  engineUnavailableEnded: "Monitoring restored",
  ended: "Ended",
  definitionsApplied: "Definitions applied",
  engineStarted: "Engine started",
  engineStopped: "Engine stopped",
  projectSwitched: "Project switched",
  definitionChanged: "Ended by a definition change",
  definitionDeleted: "Ended by a definition deletion",
  connectionChanged: "Ended by a connection change",
  unrecordedPeriod: "Period that could not be recorded",
  unknownPeriod: "Period without records",
  previousSessionState: "State when the last session ended",
  previousEngineUnavailable: "Not monitored when the last session ended",
  stoppedState: "State when stopped",
  stoppedEngineUnavailable: "Not monitored when stopped",
};

/** 履歴の種類の文字。未知の文字列はそのまま出す。 */
export const alarmEventKindText = (
  kind: string,
  locale: DisplayLocale = "ja",
) => labelOf(locale === "en" ? EVENT_KIND_TEXT_EN : EVENT_KIND_TEXT, kind);

export const END_REASON_TEXT: Readonly<Record<string, string>> = {
  definitionChanged: "定義の変更",
  definitionDeleted: "定義の削除",
  connectionChanged: "接続先の変更",
};
const END_REASON_TEXT_EN: typeof END_REASON_TEXT = {
  definitionChanged: "definition changed",
  definitionDeleted: "definition deleted",
  connectionChanged: "connection changed",
};

/** 備考の部分。`recorded` は記録された人・端末の名前で、言語は分からない。 */
export interface AlarmNotePart {
  readonly text: string;
  readonly recorded?: boolean;
}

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
  /** 確認者・理由など（`noteParts` をつないだ文）。 */
  note: string;
  noteParts: readonly AlarmNotePart[];
  /** 行の警報の id（無ければ空）。 */
  alarmId: string;
  /** scada-server の履歴で、行の Project が今の適用と違う・不明（§5.3）。 */
  otherProject: boolean;
  /** 起きた時点の種別と区分。 */
  labels?: AlarmLabels;
}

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

/**
 * 警報サーバーの ACK の確認者と照合元。`scada` で個人 ID が無い「閲覧者」は、この
 * scada-server がログインの無い ACK に付ける名前（`http/browser/operator.rs` の
 * `NOT_LOGGED_IN_ACTOR`）。照合元で見分けられるときだけ訳す。
 */
export function ackAttributionParts(
  by: AlarmAckBy,
  locale: DisplayLocale = "ja",
): AlarmNotePart[] {
  const en = locale === "en";
  const unsigned = by.source === "scada" && !by.id && by.name === "閲覧者";
  const name: AlarmNotePart = !by.name
    ? { text: en ? "unknown" : "不明" }
    : unsigned && en
      ? { text: "not signed in" }
      : { text: by.name, recorded: true };
  const known = by.source === "session" || by.source === "scada";
  if (!known)
    return [name, { text: en ? " (source not known)" : "（確認元不明）" }];
  const session = by.source === "session";
  const source = session
    ? en
      ? "identity verified"
      : "本人確認済み"
    : en
      ? "reported by SCADA"
      : "SCADA 申告";
  const id = by.id
    ? `ID ${by.id}`
    : session
      ? en
        ? "ID not known"
        : "ID 不明"
      : en
        ? "no personal ID"
        : "個人 ID なし";
  const separator = en ? ", " : "・";
  return [
    name,
    { text: (en ? " (" : "（") + source + separator + id },
    ...(by.terminal
      ? [
          { text: separator + (en ? "reported terminal " : "申告端末 ") },
          { text: by.terminal, recorded: true },
        ]
      : []),
    { text: en ? ")" : "）" },
  ];
}

/** 履歴の 1 件の行。警報の名前とメッセージは、どの言語でも原文（警報の翻訳の設計 §5.4）。 */
export function alarmHistoryRow(
  read: AlarmEventRead,
  context: AlarmHistoryContext | null = null,
  locale: DisplayLocale = "ja",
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
  // 部分ごとに分け、記録された名前だけを区別する（ログインの無い ACK も、この端末の
  // Engine の記録では名前の文字列しか無く、同じ名前の人と見分けられないので訳さない）。
  const notes: AlarmNotePart[][] = [];
  const add = (text: string) => notes.push([{ text }]);
  const by: AlarmNotePart[] | null = read.ackBy
    ? ackAttributionParts(read.ackBy, locale)
    : typeof detail.user === "string"
      ? [{ text: detail.user, recorded: true }]
      : null;
  if (by) notes.push([{ text: m.alarm_history_user({}, { locale }) }, ...by]);
  if (reason)
    add(
      reason === "unknown"
        ? m.alarm_history_unknown_reason({}, { locale })
        : event.kind === "ended"
          ? labelOf(
              locale === "en" ? END_REASON_TEXT_EN : END_REASON_TEXT,
              reason,
            )
          : event.kind.startsWith("engineUnavailable")
            ? engineUnavailableText(null, reason, locale)
            : event.kind.startsWith("unavailable")
              ? alarmUnavailableText(reason, locale)
              : alarmStatusText(reason, locale),
    );
  if (detail.unacked === true)
    add(m.alarm_history_still_unacked({}, { locale }));
  if (otherProject) add(m.alarm_history_other_project({}, { locale }));
  const separator = { text: m.alarm_history_note_separator({}, { locale }) };
  const noteParts = notes.flatMap((parts, index) =>
    index ? [separator, ...parts] : parts,
  );
  const source =
    typeof judgement.sourceTimestampMs === "number"
      ? formatAlarmBannerTime(judgement.sourceTimestampMs)
      : "";
  return {
    seq: read.seq,
    time: formatAlarmBannerTime(event.atMs),
    kind: event.kind,
    kindText: alarmEventKindText(event.kind, locale),
    name: display?.name ?? event.conditionId ?? "",
    message: display?.message ?? "",
    limitLabel: display?.limitLabel ?? "",
    limit: formatValue(judgement.limit),
    value: formatValue(judgement.value),
    sourceTime: source,
    note: noteParts.map(({ text }) => text).join(""),
    noteParts,
    alarmId: event.conditionId ?? "",
    otherProject,
    ...(read.labels ? { labels: read.labels } : {}),
  };
}

/** 履歴の 1 回の取得の件数。返った件数がこれと同じなら続きがある。 */
export const ALARM_HISTORY_PAGE = 100;

/** 履歴を照会できない理由。`failed` は host の誤り。 */
export type AlarmHistoryIssue =
  "badPeriod" | "periodOrder" | "tooManyLabels" | { readonly failed: string };

export function alarmHistoryIssueText(
  issue: AlarmHistoryIssue,
  locale: DisplayLocale = "ja",
): string {
  if (issue === "badPeriod") return m.alarm_history_bad_period({}, { locale });
  if (issue === "periodOrder")
    return m.alarm_history_period_order({}, { locale });
  if (issue === "tooManyLabels")
    return m.alarm_history_too_many_labels(
      { max: MAX_LABEL_CONDITIONS },
      { locale },
    );
  return m.alarm_history_failed({ reason: issue.failed }, { locale });
}

/**
 * 履歴の照会の条件。期間は `datetime-local` の値（ローカル時刻）で、空なら制限しない。
 * 開始が終了より後なら issue を返す。
 */
export function alarmHistoryQuery(
  input: {
    from: string;
    to: string;
    kind: string;
    labels?: AlarmLabelChoice;
  },
  beforeSeq: number | null = null,
  historyId?: string,
  /** 起きた順の表。警報の出来事だけを引く。 */
  table: AlarmTableTab | null = null,
): { query: AlarmHistoryQuery } | { issue: AlarmHistoryIssue } {
  const parse = (value: string): number | null | undefined => {
    if (!value) return null;
    const ms = new Date(value).getTime();
    return Number.isFinite(ms) ? ms : undefined;
  };
  const fromMs = parse(input.from),
    toMs = parse(input.to);
  if (fromMs === undefined || toMs === undefined) return { issue: "badPeriod" };
  if (fromMs !== null && toMs !== null && fromMs > toMs)
    return { issue: "periodOrder" };
  const labels = alarmLabelConditions(table, input.labels ?? {});
  if (!labels) return { issue: "tooManyLabels" };
  // 種別の無い行には、警報でない出来事も入る。
  const kinds = labels.labelMissing || table ? ALARM_ROW_KINDS.join(",") : null;
  return {
    query: {
      beforeSeq,
      ...(historyId === undefined ? {} : { historyId }),
      fromMs,
      toMs,
      kind: input.kind || kinds,
      limit: ALARM_HISTORY_PAGE,
      ...labels,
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
  locale: DisplayLocale = "ja",
): string | null {
  if (!state) return null;
  return state === "reread"
    ? m.alarm_history_reread({}, { locale })
    : m.alarm_history_replaced({}, { locale });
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

export function alarmMissedText(
  shown: { readonly fromMs: number; readonly toMs: number },
  locale: DisplayLocale = "ja",
): string {
  // 時刻はこの端末の時計。履歴の時刻は警報サーバーの時計で、ずれを確かめられないので
  // 期間で絞らずに案内する（#547 オーナー）。
  return m.alarm_missed(
    {
      from: formatAlarmBannerTime(shown.fromMs),
      to: formatAlarmBannerTime(shown.toMs),
    },
    { locale },
  );
}
