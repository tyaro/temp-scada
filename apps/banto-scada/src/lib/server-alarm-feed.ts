import {
  alarmSessionPort,
  serverAckResultOf,
  type ServerAckItemResult,
} from "./alarm-server-session";
import type {
  AlarmBuzzerSound,
  AlarmBuzzerStatus,
  AlarmChange,
  AlarmConditionDisplay,
  AlarmConditionState,
  AlarmMissedGap,
  AlarmSnapshot,
  ServerAlarmEngineInfo,
  ServerAlarmInfo,
} from "./alarm-mirror";
import type { AlarmTexts } from "./alarm-text";
import type {
  AlarmAckBy,
  AlarmEventRead,
  AlarmFeed,
  AlarmHistoryQuery,
} from "./project-file-service";

/**
 * scada-server の警報の写しを、端末の host（`src-tauri/src/server_alarm_feed.rs`）から
 * 今の `AlarmFeed` の形で読む（#480 P6b-2b、警報サーバー接続の設計 §3.4・§5.1・§5.3）。
 *
 * - 写しの condition（上流の `ConditionView` と server が添えた `ackMode`）を今の
 *   `AlarmConditionState` と表示の情報へ写す。`display` は `conditionDisplay` が同じ値を
 *   返す active・acked・timer にする。`severity` はそのまま、`name`・`message` は表示の文言。
 * - host が順序を当て、画面の位置（generation・seq）を付けて渡すので、`AlarmMirror` の
 *   規則はそのまま使える。
 * - ACK は表示時のセッションで、写しの接続の id を付けて 1 回だけ送る
 *   （P6b-3、`alarm-server-session.ts`）。ブザー停止は端末だけの操作。音の設定は今の host のまま。
 * - 今の状態でない理由は段の接頭辞つきの名前（`terminal.*`・`server.*`・`engine.*`）で
 *   載せ、文は `server-alarm-reasons.ts` の表で出す（P6b-2c）。
 */

export type AlarmSourceName = "provisional" | "alarmServer";

/** 上流の condition（snake_case）と server が添えた `ackMode`（`MirrorCondition`）。 */
export interface ServerMirrorCondition {
  readonly id: string;
  readonly display: string;
  readonly active: boolean;
  readonly acked: boolean;
  readonly occurrence: string | null;
  readonly recurrence: number;
  readonly delay?: string | null;
  readonly awaiting_reoccurrence?: boolean;
  readonly unavailable?: string | null;
  readonly order_key?: {
    readonly generation: number;
    readonly seq: number;
  } | null;
  readonly occurred_at_ms?: number | null;
  readonly name?: string | null;
  readonly message?: string | null;
  readonly severity?: string | null;
  readonly ackMode: string;
  /** 種別と区分。無い版の警報サーバーでは欠ける。 */
  readonly labels?: Readonly<Record<string, string>> | null;
  readonly changedWhileUnavailable?: boolean;
}

/** 上流の `engine`。 */
export interface ServerEngineStatus {
  readonly state: string;
  readonly reason?: string | null;
  readonly pending_reconcile?: number | null;
  readonly store_error?: string | null;
}

/** 上流の `applied`。 */
export interface ServerAppliedDefinitions {
  readonly project_id: string;
  readonly revision: number;
  readonly hash: string;
  readonly applied_at_ms: number;
  readonly applied_by?: string | null;
  readonly alarms: number;
}

/** 上流の履歴・`change` の `events` の 1 行。 */
export interface ServerEventRow {
  readonly seq: number;
  readonly event_id: string;
  readonly wall_time_ms: number;
  readonly kind: string;
  readonly alarm_id?: string | null;
  readonly occurrence?: string | null;
  readonly recurrence?: number | null;
  readonly value?: unknown;
  readonly quality?: string | null;
  readonly actor?: string | null;
  readonly actor_source?: string | null;
  readonly actor_account_uid?: string | null;
  readonly actor_scada_id?: string | null;
  readonly actor_terminal?: string | null;
  readonly actor_api_key_id?: number | null;
  readonly actor_api_key_label?: string | null;
  readonly project_id?: string | null;
  readonly project_revision?: number | null;
  readonly labels?: Readonly<Record<string, string>> | null;
  readonly detail?: unknown;
}

/** server の写しの状態（`MirrorStatus`）。 */
export interface ServerMirrorStatus {
  readonly scadaAck?: boolean;
  readonly instanceId: string;
  readonly mirrorGeneration: number;
  readonly connectionId: string | null;
  readonly state: string;
  readonly hasMirror: boolean;
  readonly current: boolean;
  readonly lastReceivedMs: number | null;
  readonly reason: string | null;
  readonly alarmSource: AlarmSourceName;
  /**
   * server の PC の暫定 Engine の扱い（#480 P6b-5c、§5.1）。共有の端末はこれで切替の
   * 保留を出す。server の PC の host がまだ知らせていなければ null、古い server には無い。
   */
  readonly provisionalGate?: ProvisionalGateStatus | null;
}

interface ViewSession {
  readonly id: string;
  readonly generation: number;
}

/** `server_alarm_snapshot`。 */
export interface ServerAlarmSnapshot {
  readonly embedded?: boolean;
  readonly source: AlarmSourceName | null;
  readonly status: ServerMirrorStatus | null;
  readonly connected: boolean;
  /** 開いた購読の snapshot を取り込んだ（server の `status.current` も見る）。 */
  readonly current: boolean;
  /**
   * snapshot を待っている理由。`connecting` は前の写しが無い（初回・別の写し）、
   * `reconnecting`（張り直し）と `resyncing`（この端末の取りこぼし）は前の写しを
   * 参照に残す。
   */
  readonly awaiting: "connecting" | "reconnecting" | "resyncing" | null;
  readonly error: string | null;
  readonly mirror: {
    readonly session: ViewSession;
    readonly seq: number;
    readonly hubId: string | null;
    /** この写しまでの履歴の位置（#480 L1）。古い host・server・警報サーバーには無い。 */
    readonly history?: { readonly id: string; readonly seq: number };
    readonly engine: ServerEngineStatus;
    readonly applied: ServerAppliedDefinitions | null;
    readonly conditions: readonly ServerMirrorCondition[];
  } | null;
  /** この写しの警報の、適用済みの訳（#607 L5b-2）。無ければ原文。古い host には無い。 */
  readonly texts?: AlarmTexts | null;
  readonly buzzer: AlarmBuzzerStatus;
  readonly buzzerSound: AlarmBuzzerSound | null;
  /**
   * この端末が知らせを取りこぼして取り直しに入った回数（前の写しを残したまま
   * `resyncing` になった回数、P6b-2c）。古い host には無い。
   */
  readonly missed?: number;
  /** 最近の取りこぼし（host の時計、古い順）。 */
  readonly missedGaps?: readonly ServerMissedGap[];
  /** この端末の暫定 Engine の扱いと切替の保留（#480 P6b-5a）。古い host には無い。 */
  readonly gate?: ProvisionalGateStatus;
}

/**
 * 暫定 Engine を動かしてよいか（host の `alarm_gate`、設計 §7）。`notConfigured` と
 * `running` は動かす。ほかは止めておく（`pendingUnverified` は確かめられないため、Q9）。
 */
export type ProvisionalGate =
  | "notConfigured"
  | "running"
  | "alarmServerJudging"
  | "pendingUnverified"
  | "alarmServer";

/**
 * `server_alarm_snapshot.gate`・`server_alarm_gate_recheck`・event `server_alarm_gate`。
 * `switchPending` の間は「切替保留・判定状態未確認」と出し、「判定停止」とは書かない。
 */
export interface ProvisionalGateStatus {
  readonly gate: ProvisionalGate;
  readonly switchPending: boolean;
  /** 確かめられなかった理由（server の符号・`unknown_hub`・`unchecked`）。 */
  readonly reason: string | null;
}

/**
 * host が決めた取りこぼしの間（#547 オーナー）。始めは取りこぼしの前に順に当てた最後の
 * frame の時刻、終わりは回復の snapshot の時刻。画面の処理の遅れでずれない。
 */
export interface ServerMissedGap {
  /** この取りこぼしの後の `missed`。 */
  readonly count: number;
  readonly fromMs: number;
  /** 回復の snapshot まで null。 */
  readonly toMs: number | null;
}

/** `server_alarm_changed`。 */
export interface ServerAlarmChange {
  readonly session: ViewSession;
  readonly seq: number;
  readonly conditions: Readonly<Record<string, ServerMirrorCondition | null>>;
  readonly engine: ServerEngineStatus;
  readonly events: readonly ServerEventRow[];
  readonly applied?: ServerAppliedDefinitions;
  /** host の取りこぼしの回数（このときの）。snapshot より先に届いても間を広く取る。 */
  readonly missed?: number;
  readonly missedGaps?: readonly ServerMissedGap[];
}

/** `server_alarm_history`（`AlarmHistory`）。 */
export interface ServerAlarmHistory {
  readonly connectionId: string;
  readonly historyId: string;
  readonly events: readonly ServerEventRow[];
  readonly nextBefore: number | null;
}

/** `server_alarm_history` の `query`（`HistoryQuery`、§5.3）。 */
export interface ServerHistoryQuery {
  from?: number;
  to?: number;
  kind?: string;
  alarm?: string;
  project?: string;
  before?: number;
  limit?: number;
  labels?: Readonly<Record<string, readonly string[]>>;
  label_missing?: readonly string[];
}

/** `initial_value` → `initialValue`（今の理由の名前に揃える）。 */
export function camelOf(name: string): string {
  return name.replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());
}

/**
 * 写しの condition を今の condition の状態へ。`conditionDisplay` の結果が上流の
 * `display` と同じになるように active・acked・timer を決める（発生待ちは onDelay）。
 * 知らない `display` は上流の active・acked のまま。
 */
export function conditionStateOf(
  condition: ServerMirrorCondition,
): AlarmConditionState {
  const offDelay =
    condition.delay === "off_delay"
      ? { kind: "offDelay" as const, dueMs: 0 }
      : null;
  const shape = (
    active: boolean,
    acked: boolean,
    timer: AlarmConditionState["timer"],
  ) => ({ active, acked, timer });
  const display = (() => {
    switch (condition.display) {
      case "normal":
        return shape(false, true, null);
      case "pending":
        return shape(false, true, { kind: "onDelay", dueMs: 0 });
      case "active_unacked":
        return shape(true, false, offDelay);
      case "active_acked":
        return shape(true, true, offDelay);
      case "returned_unacked":
        return shape(false, false, null);
      default:
        return shape(condition.active, condition.acked, offDelay);
    }
  })();
  return {
    ...display,
    ...(condition.changedWhileUnavailable
      ? { changedWhileUnavailable: true }
      : {}),
    occurrence: condition.occurrence ?? null,
    recurrence: condition.recurrence ?? 0,
    unavailable: condition.unavailable ? camelOf(condition.unavailable) : null,
    reportedUnavailable: null,
    orderKey: condition.order_key ?? null,
    occurredAtMs: condition.occurred_at_ms ?? null,
    observation: null,
    ackMode: condition.ackMode,
    ...(condition.labels === undefined ? {} : { labels: condition.labels }),
  };
}

/** condition の表示の情報（名前が無ければ id）。上下限の札は無い。 */
export function conditionDisplayOf(
  condition: ServerMirrorCondition,
): AlarmConditionDisplay {
  return {
    name: condition.name ?? condition.id,
    message: condition.message ?? "",
    severity: condition.severity ?? "",
    limitLabel: null,
  };
}

function appliedOf(
  applied: ServerAppliedDefinitions,
  conditions: readonly ServerMirrorCondition[],
): NonNullable<AlarmSnapshot["applied"]> {
  return {
    projectId: applied.project_id,
    projectRevision: applied.revision,
    definitionsHash: applied.hash,
    appliedAtMs: applied.applied_at_ms,
    displays: Object.fromEntries(
      conditions.map((c) => [c.id, conditionDisplayOf(c)]),
    ),
  };
}

/**
 * 写しを今の snapshot へ。動いていない理由は段の接頭辞つきの名前（文は
 * `server-alarm-reasons.ts`）。
 * - 写しが無い: Engine は無し。status は server に届かない（`terminal.serverUnreachable`）か
 *   写しの状態（`server.notConfigured` など）。
 * - 写しがある: `not_applied` は `notApplied`、ほかは `running`。Engine 単位の評価不能
 *   （`unavailable` の理由）と、写しが今の状態でない間（切断・`stale`・鍵の無効など、
 *   最後に受けた写しを残す）は Engine の `unavailable` に載せる（「監視できていません」）。
 * - 開いただけの購読は今の状態ではない: 張り直し・取り直しで snapshot を待つ間は、
 *   前の写しを残して待つ理由（`terminal.reconnecting` / `terminal.resyncing`）を
 *   `unavailable` に載せる。
 * - `server` に Engine の状態（`reconciling`・`store_error`）と最終受信の時刻を添える。
 *   取りこぼしの間（`missed`）は feed が足す。
 */
export function snapshotOf(
  raw: ServerAlarmSnapshot,
  missed: ServerAlarmInfo["missed"] = null,
): AlarmSnapshot {
  const server: ServerAlarmInfo = {
    current: !!(
      raw.mirror &&
      raw.connected &&
      raw.current &&
      raw.status?.current &&
      raw.status.connectionId
    ),
    ...(raw.status?.scadaAck ? { scadaAck: true } : {}),
    ...(raw.status?.scadaAck && raw.embedded ? { embedded: true } : {}),
    hubId: raw.mirror?.hubId ?? null,
    connectionId: raw.mirror ? (raw.status?.connectionId ?? null) : null,
    ...(raw.mirror?.history && raw.status?.connectionId
      ? {
          history: {
            id: historyIdOf({
              connectionId: raw.status.connectionId,
              historyId: raw.mirror.history.id,
            }),
            seq: raw.mirror.history.seq,
          },
        }
      : {}),
    engine: raw.mirror ? serverEngineOf(raw.mirror.engine) : null,
    lastReceivedMs: raw.status?.lastReceivedMs ?? null,
    missed,
  };
  const base = {
    pendingConditionChanges: false,
    pendingDisplayChanges: false,
    pendingUnknown: false,
    historyWriteFailure: null,
    rereadFailure: null,
    buzzer: raw.buzzer,
    ...(raw.buzzerSound ? { buzzerSound: raw.buzzerSound } : {}),
    server,
  };
  const mirror = raw.mirror;
  if (!mirror)
    return {
      ...base,
      monitored: null,
      applied: null,
      engine: null,
      status: !raw.connected
        ? "terminal.serverUnreachable"
        : raw.awaiting && raw.status?.hasMirror !== false
          ? `terminal.${camelOf(raw.awaiting)}`
          : raw.status
            ? `server.${camelOf(raw.status.state)}`
            : "terminal.connecting",
    };
  const notCurrent = !raw.connected
    ? "terminal.serverUnreachable"
    : !raw.current
      ? `terminal.${camelOf(raw.awaiting ?? "resyncing")}`
      : raw.status && !raw.status.current
        ? `server.${camelOf(raw.status.state)}`
        : null;
  return {
    ...base,
    monitored: mirror.applied ? { projectId: mirror.applied.project_id } : null,
    applied: mirror.applied
      ? {
          ...appliedOf(mirror.applied, mirror.conditions),
          ...(raw.texts ? { texts: raw.texts } : {}),
        }
      : null,
    engine: {
      session: mirror.session,
      seq: mirror.seq,
      unavailable: notCurrent ?? engineUnavailableOf(mirror.engine),
      conditions: Object.fromEntries(
        mirror.conditions.map((c) => [c.id, conditionStateOf(c)]),
      ),
    },
    status: mirror.engine.state === "not_applied" ? "notApplied" : "running",
  };
}

function engineUnavailableOf(engine: ServerEngineStatus): string | null {
  return engine.state === "unavailable"
    ? `engine.${camelOf(engine.reason ?? "unknown")}`
    : null;
}

function serverEngineOf(engine: ServerEngineStatus): ServerAlarmEngineInfo {
  return {
    state: engine.state,
    pendingReconcile: engine.pending_reconcile ?? null,
    storeError: engine.store_error ?? null,
  };
}

/**
 * この端末の取りこぼし（P6b-2c、オーナーの依頼）。host の `missed` の回数が増え、その
 * 取りこぼしが回復した（host の間に終わりがある）ものを、回数を `id` にして持つ。間は
 * host が決めた時刻を使う（画面が change を遅れて処理しても、間の始めが後ろへずれない。
 * #547 オーナー）。snapshot は回復済みの間をすべて返し、どれを案内済みかは窓の側が
 * `id` で覚える（画面に採られなかった snapshot があっても間を失わない。#547 Codex）。
 * 最初に見た回数は基準にする（開く前の取りこぼしは知らせない）。
 */
export class MissedNotifications {
  private seen: number | null = null;
  private readonly recovered = new Map<number, AlarmMissedGap>();

  /** snapshot を受けた。返すのは回復済みの間（古い順、無ければ null）。 */
  snapshot(
    missed: number | undefined,
    gaps: readonly ServerMissedGap[] | undefined,
  ): ServerAlarmInfo["missed"] {
    this.see(missed, gaps);
    if (this.recovered.size === 0) return null;
    return [...this.recovered.values()].sort((a, b) => a.id - b.id);
  }

  /** change を受けた（snapshot の応答より先に届くことがある）。 */
  change(
    missed: number | undefined,
    gaps: readonly ServerMissedGap[] | undefined,
  ): void {
    this.see(missed, gaps);
  }

  private see(
    missed: number | undefined,
    gaps: readonly ServerMissedGap[] | undefined,
  ): void {
    if (missed === undefined) return;
    if (this.seen === null) {
      this.seen = missed;
      return;
    }
    const seen = this.seen;
    for (const gap of gaps ?? []) {
      if (gap.count <= seen || gap.toMs === null) continue;
      this.recovered.set(gap.count, {
        id: gap.count,
        fromMs: gap.fromMs,
        toMs: gap.toMs,
      });
    }
    // 古いものから捨てる（host も最近の 16 件だけを持つ）。
    while (this.recovered.size > MISSED_GAPS_KEPT) {
      this.recovered.delete(Math.min(...this.recovered.keys()));
    }
  }
}

const MISSED_GAPS_KEPT = 32;

/**
 * 適用された change を今の change へ。`events` の `detail.changedWhileUnavailable`
 * （§2: 評価不能の間に変わった印）は、その condition の `changedWhileUnavailable` に付ける。
 */
export function changeOf(raw: ServerAlarmChange): AlarmChange {
  const marked = new Set(
    raw.events
      .filter(
        (event) =>
          event.alarm_id &&
          (event.detail as { changedWhileUnavailable?: unknown } | null)
            ?.changedWhileUnavailable === true,
      )
      .map((event) => event.alarm_id as string),
  );
  const conditions: Record<string, AlarmConditionState | null> = {};
  for (const [id, condition] of Object.entries(raw.conditions)) {
    conditions[id] = condition
      ? {
          ...conditionStateOf(condition),
          ...(marked.has(id) ? { changedWhileUnavailable: true } : {}),
        }
      : null;
  }
  return {
    session: raw.session,
    seq: raw.seq,
    conditions,
    engineUnavailable: engineUnavailableOf(raw.engine),
    serverEngine: serverEngineOf(raw.engine),
    events: raw.events.map(eventReadOf),
    // 定義が変わった change: 画面は snapshot から取り直す（表示の情報を揃える）。
    ...(raw.applied
      ? {
          applied: appliedOf(
            raw.applied,
            Object.values(raw.conditions).filter(
              (c): c is ServerMirrorCondition => c !== null,
            ),
          ),
        }
      : {}),
  };
}

/**
 * 履歴の窓の条件を server の口へ（§5.3）。警報の id で絞るときは、今の適用の
 * Project も付ける（引き継ぎをまたぐと同じ id が別の警報になる）。
 */
export function serverHistoryQuery(
  query: AlarmHistoryQuery,
  appliedProject: string | null,
): ServerHistoryQuery {
  const out: ServerHistoryQuery = { limit: query.limit };
  if (query.fromMs !== null) out.from = query.fromMs;
  if (query.toMs !== null) out.to = query.toMs;
  if (query.kind !== null) out.kind = query.kind;
  if (query.beforeSeq !== null) out.before = query.beforeSeq;
  if (query.labels) out.labels = query.labels;
  if (query.labelMissing) out.label_missing = query.labelMissing;
  if (query.alarm) {
    out.alarm = query.alarm;
    if (appliedProject !== null) out.project = appliedProject;
  }
  return out;
}

/** 同名でも照合元と ID を混ぜない。detail 内の申告は使わない。 */
function ackByOf(row: ServerEventRow): AlarmAckBy {
  const source = row.actor_source ?? null;
  return {
    name: row.actor || null,
    source,
    id:
      (source === "session" ? row.actor_account_uid : row.actor_scada_id) ||
      null,
    terminal: row.actor_terminal || null,
  };
}

/**
 * 履歴の 1 行を今の行へ。表示の情報は行に無い（窓が今の適用の名前で引く）。
 * `projectId` は行の Project（null は不明、§5.3「別の Project／不明」）。
 */
export function eventReadOf(row: ServerEventRow): AlarmEventRead {
  const detail =
    row.detail && typeof row.detail === "object"
      ? (row.detail as Record<string, unknown>)
      : {};
  const extra: Record<string, unknown> = {};
  for (const [key, value] of [
    ["occurrence", row.occurrence],
    ["recurrence", row.recurrence],
    ["value", row.value],
    ["quality", row.quality],
    ["user", row.actor],
    ["projectId", row.project_id],
    ["projectRevision", row.project_revision],
  ] as const)
    if (value !== undefined && value !== null) extra[key] = value;
  return {
    seq: row.seq,
    sessionId: "",
    event: {
      atMs: row.wall_time_ms,
      conditionId: row.alarm_id ?? null,
      kind: row.kind,
      detail: { ...detail, ...extra },
    },
    ...(row.kind === "acked" ? { ackBy: ackByOf(row) } : {}),
    display: null,
    projectId: row.project_id ?? null,
    ...(row.labels ? { labels: row.labels } : {}),
  };
}

const historyIdOf = (
  page: Pick<ServerAlarmHistory, "connectionId" | "historyId">,
) => `${page.connectionId}/${page.historyId}`;

/** 履歴の 1 頁の行。どの接続のどの履歴の行かを添える。 */
export function historyReadsOf(page: ServerAlarmHistory): AlarmEventRead[] {
  const historyId = historyIdOf(page);
  return page.events.map((row) => ({ ...eventReadOf(row), historyId }));
}

/** 端末の feed を選ぶ: `alarmServer` なら server の写し、ほかは今の feed。 */
export function chooseAlarmFeed(
  source: AlarmSourceName | null,
  provisional: AlarmFeed | undefined,
  server: AlarmFeed | undefined,
): AlarmFeed | undefined {
  return source === "alarmServer" && server ? server : provisional;
}

export type ServerFeedInvoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;
export type ServerFeedListen = <T>(
  event: string,
  handler: (event: { payload: T }) => void,
) => Promise<() => void>;

/** 警報の元の見張り（host の `server_alarm_source` と、その変化の event）。 */
export interface AlarmSourceWatch {
  current(): Promise<AlarmSourceName | null>;
  subscribe(change: (source: AlarmSourceName) => void): Promise<() => void>;
}

export function alarmSourceWatch(
  invoke: ServerFeedInvoke,
  listen: ServerFeedListen,
): AlarmSourceWatch {
  return {
    current: async () =>
      (await invoke("server_alarm_source")) as AlarmSourceName | null,
    subscribe: (change) =>
      listen<AlarmSourceName>("server_alarm_source", (event) =>
        change(event.payload),
      ),
  };
}

/**
 * 警報の元を見張り、変わるたびに `set` へ渡す。戻り値で止める（購読の途中でも）。
 * 購読を張ってから今の値を読むので、その間の切替も取りこぼさない。
 */
export function followAlarmSource(
  watch: AlarmSourceWatch,
  set: (source: AlarmSourceName | null) => void,
): () => void {
  let disposed = false;
  let off: (() => void) | undefined;
  let changed = false;
  void watch
    .subscribe((source) => {
      changed = true;
      if (!disposed) set(source);
    })
    .then(
      async (unlisten) => {
        if (disposed) return unlisten();
        off = unlisten;
        const now = await watch.current().catch(() => null);
        if (!disposed && !changed) set(now);
      },
      () => {},
    );
  return () => {
    disposed = true;
    off?.();
  };
}

/** 履歴の続きの頁が、最初の頁と別の履歴だった（作り直し）。取り直しが要る。 */
export const ALARM_HISTORY_CHANGED = "alarm_history_changed";

export class ServerAlarmHistoryChanged extends Error {
  readonly code = ALARM_HISTORY_CHANGED;
  constructor() {
    super(ALARM_HISTORY_CHANGED);
    this.name = "ServerAlarmHistoryChanged";
  }
}

/**
 * server の写しの feed。音の設定（`alarmSettings` など）は `settings` の feed
 * （今の host）のものを使う。
 */
export function serverAlarmFeed(
  invoke: ServerFeedInvoke,
  listen: ServerFeedListen,
  settings?: AlarmFeed,
): AlarmFeed {
  /** 最後に読んだ写しの適用の Project（履歴を警報の id で絞るとき）。 */
  let appliedProject: string | null = null;
  const missed = new MissedNotifications();
  return {
    async snapshot() {
      const raw = (await invoke(
        "server_alarm_snapshot",
      )) as ServerAlarmSnapshot;
      appliedProject = raw.mirror?.applied?.project_id ?? null;
      return snapshotOf(raw, missed.snapshot(raw.missed, raw.missedGaps));
    },
    async subscribe(change, lagged) {
      const offChange = await listen<ServerAlarmChange>(
        "server_alarm_changed",
        (event) => {
          missed.change(event.payload.missed, event.payload.missedGaps);
          change(changeOf(event.payload));
        },
      );
      try {
        const offLagged = await listen("server_alarm_lagged", () => lagged());
        return () => {
          offChange();
          offLagged();
        };
      } catch (error) {
        offChange();
        throw error;
      }
    },
    async history(query) {
      const page = (await invoke("server_alarm_history", {
        query: serverHistoryQuery(query, appliedProject),
      })) as ServerAlarmHistory;
      // 続きは、照会した側が持つ行と同じ履歴のときだけ（窓と画面の部品が同じ feed を
      // 使うので、feed では覚えない）。作り直された履歴はつながない（§5.3）。
      if (query.beforeSeq !== null && query.historyId !== historyIdOf(page))
        throw new ServerAlarmHistoryChanged();
      return historyReadsOf(page);
    },
    async ack(items, target) {
      // 表示中の回だけを、その行を出した snapshot の接続と画面が見ていたログインで
      // 1 回だけ送る（§3.3、#548 オーナー）。送り直さない。
      const connectionId = target?.connectionId ?? null;
      if (connectionId === null)
        throw { code: "alarm_connection_changed", message: "no mirror" };
      const generation = target?.sessionGeneration ?? null;
      if (generation === null && !target?.desktopActor)
        throw { code: "alarm_session_changed", message: "no session shown" };
      const answer = (await invoke("server_alarm_ack", {
        ...(target?.desktopActor
          ? { desktopActor: target.desktopActor }
          : { generation }),
        request: {
          connectionId,
          items: items.map(({ conditionId, occurrence, recurrence }) => ({
            id: conditionId,
            occurrence,
            recurrence,
          })),
        },
      })) as { results: ServerAckItemResult[] };
      return answer.results.map(serverAckResultOf);
    },
    alarmSession: alarmSessionPort(invoke, listen),
    silenceBuzzer: async () =>
      (await invoke("server_alarm_buzzer_silence")) as AlarmBuzzerStatus,
    alarmSettings: settings?.alarmSettings,
    setAlarmSettings: settings?.setAlarmSettings,
    importAlarmSound: settings?.importAlarmSound,
    resetAlarmSound: settings?.resetAlarmSound,
    testAlarmSound: settings?.testAlarmSound,
  };
}
