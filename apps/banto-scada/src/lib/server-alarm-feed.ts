import type {
  AlarmBuzzerSound,
  AlarmBuzzerStatus,
  AlarmChange,
  AlarmConditionDisplay,
  AlarmConditionState,
  AlarmSnapshot,
} from "./alarm-mirror";
import type {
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
 * - ACK は無い（P6b-3）。ブザー停止は端末だけの操作。音の設定は今の host のまま。
 * - 新しい種類の履歴は kind のまま出す（名前の表は P6b-2c）。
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
  readonly project_id?: string | null;
  readonly project_revision?: number | null;
  readonly detail?: unknown;
}

/** server の写しの状態（`MirrorStatus`）。 */
export interface ServerMirrorStatus {
  readonly instanceId: string;
  readonly mirrorGeneration: number;
  readonly connectionId: string | null;
  readonly state: string;
  readonly hasMirror: boolean;
  readonly current: boolean;
  readonly lastReceivedMs: number | null;
  readonly reason: string | null;
  readonly alarmSource: AlarmSourceName;
}

interface ViewSession {
  readonly id: string;
  readonly generation: number;
}

/** `server_alarm_snapshot`。 */
export interface ServerAlarmSnapshot {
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
    readonly engine: ServerEngineStatus;
    readonly applied: ServerAppliedDefinitions | null;
    readonly conditions: readonly ServerMirrorCondition[];
  } | null;
  readonly buzzer: AlarmBuzzerStatus;
  readonly buzzerSound: AlarmBuzzerSound | null;
}

/** `server_alarm_changed`。 */
export interface ServerAlarmChange {
  readonly session: ViewSession;
  readonly seq: number;
  readonly conditions: Readonly<Record<string, ServerMirrorCondition | null>>;
  readonly engine: ServerEngineStatus;
  readonly events: readonly ServerEventRow[];
  readonly applied?: ServerAppliedDefinitions;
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
    occurrence: condition.occurrence ?? null,
    recurrence: condition.recurrence ?? 0,
    unavailable: condition.unavailable ? camelOf(condition.unavailable) : null,
    reportedUnavailable: null,
    orderKey: condition.order_key ?? null,
    occurredAtMs: condition.occurred_at_ms ?? null,
    observation: null,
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
    appliedAtMs: applied.applied_at_ms,
    displays: Object.fromEntries(
      conditions.map((c) => [c.id, conditionDisplayOf(c)]),
    ),
  };
}

/**
 * 写しを今の snapshot へ。動いていない理由の名前は上流・server の値のまま
 * （文言の表は P6b-2c）。
 * - 写しが無い: Engine は無し。status は server に届かない（`serverUnreachable`）か
 *   写しの状態（`notConfigured` など）。
 * - 写しがある: `not_applied` は `notApplied`、ほかは `running`。Engine 単位の評価不能
 *   （`unavailable` の理由）と、写しが今の状態でない間（切断・`stale`・鍵の無効など、
 *   最後に受けた写しを残す）は Engine の `unavailable` に載せる（「監視できていません」）。
 * - 開いただけの購読は今の状態ではない: 張り直し・取り直しで snapshot を待つ間は、
 *   前の写しを残して待つ理由（`reconnecting` / `resyncing`）を `unavailable` に載せる。
 */
export function snapshotOf(raw: ServerAlarmSnapshot): AlarmSnapshot {
  const base = {
    pendingConditionChanges: false,
    pendingDisplayChanges: false,
    pendingUnknown: false,
    historyWriteFailure: null,
    rereadFailure: null,
    buzzer: raw.buzzer,
    ...(raw.buzzerSound ? { buzzerSound: raw.buzzerSound } : {}),
  };
  const mirror = raw.mirror;
  if (!mirror)
    return {
      ...base,
      monitored: null,
      applied: null,
      engine: null,
      status: !raw.connected
        ? "serverUnreachable"
        : raw.awaiting && raw.status?.hasMirror !== false
          ? camelOf(raw.awaiting)
          : camelOf(raw.status?.state ?? "connecting"),
    };
  const notCurrent = !raw.connected
    ? "serverUnreachable"
    : !raw.current
      ? camelOf(raw.awaiting ?? "resyncing")
      : raw.status && !raw.status.current
        ? camelOf(raw.status.state)
        : null;
  return {
    ...base,
    monitored: mirror.applied ? { projectId: mirror.applied.project_id } : null,
    applied: mirror.applied
      ? appliedOf(mirror.applied, mirror.conditions)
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
    ? camelOf(engine.reason ?? "unknown")
    : null;
}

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
  if (query.alarm) {
    out.alarm = query.alarm;
    if (appliedProject !== null) out.project = appliedProject;
  }
  return out;
}

/** 履歴の 1 行を今の行へ。表示の情報は行に無い（P6b-2c）。 */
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
    display: null,
  };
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
  /** 履歴の最初の頁の identity（connectionId / historyId）。続きはこれと同じときだけ。 */
  let historyIdentity: string | null = null;
  return {
    async snapshot() {
      const raw = (await invoke(
        "server_alarm_snapshot",
      )) as ServerAlarmSnapshot;
      appliedProject = raw.mirror?.applied?.project_id ?? null;
      return snapshotOf(raw);
    },
    async subscribe(change, lagged) {
      const offChange = await listen<ServerAlarmChange>(
        "server_alarm_changed",
        (event) => change(changeOf(event.payload)),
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
      const identity = `${page.connectionId}/${page.historyId}`;
      if (query.beforeSeq === null) {
        historyIdentity = identity;
      } else if (historyIdentity !== identity) {
        // 履歴が作り直された（§5.3）。別の履歴の続きとしてつながない。
        historyIdentity = null;
        throw new ServerAlarmHistoryChanged();
      }
      return page.events.map(eventReadOf);
    },
    silenceBuzzer: async () =>
      (await invoke("server_alarm_buzzer_silence")) as AlarmBuzzerStatus,
    alarmSettings: settings?.alarmSettings,
    setAlarmSettings: settings?.setAlarmSettings,
    importAlarmSound: settings?.importAlarmSound,
    resetAlarmSound: settings?.resetAlarmSound,
    testAlarmSound: settings?.testAlarmSound,
  };
}
