import { matchesLabelConditions } from "../alarm-tables";
import type { AlarmChange, AlarmSnapshot } from "../alarm-mirror";
import type {
  AlarmEventRead,
  AlarmHistoryQuery,
} from "../project-file-service";

/**
 * 配信で届いた、警報サーバーの履歴の続き（#480 L1）。通番 `from` より後、`seq` までの
 * 出来事を欠けずに持つ。飛びを見つけたら、飛びの後から始め直す（間は履歴の口で読む）。
 * 仕様: docs/design/runtime/alarm-labels.md §6.3
 */
export interface AlarmHistoryTail {
  /** 接続と履歴の id（行の `historyId` と同じ）。 */
  readonly id: string;
  /** 写しの世代。別の世代の change は、同じ履歴の続きか分からないので足さない。 */
  readonly generation: number;
  readonly from: number;
  readonly seq: number;
  /** 古い順。絞り込む前のすべて。 */
  readonly events: readonly AlarmEventRead[];
}

/** 持っておく出来事の数。これより古いものが要る窓は、履歴の口で読み直す。 */
export const ALARM_HISTORY_TAIL_KEPT = 500;

/** 写しを受けた後の続き。位置の無い写し（古い版）では null。 */
export function tailOfSnapshot(
  tail: AlarmHistoryTail | null,
  snapshot: AlarmSnapshot,
): AlarmHistoryTail | null {
  const position = snapshot.server?.history;
  const generation = snapshot.engine?.session.generation;
  if (!position || generation === undefined) return null;
  if (tail?.id === position.id) {
    // 同じ世代の写しは、先に届いた change より古いことがある。
    if (tail.generation === generation && position.seq <= tail.seq) return tail;
    if (position.seq === tail.seq) return { ...tail, generation };
  }
  return {
    id: position.id,
    generation,
    from: position.seq,
    seq: position.seq,
    events: [],
  };
}

/** change を受けた後の続き。通番だけで見るので、写しが先に進んでいてもよい。 */
export function tailOfChange(
  tail: AlarmHistoryTail | null,
  change: AlarmChange,
): AlarmHistoryTail | null {
  if (!tail || change.session.generation !== tail.generation) return tail;
  let { from, seq } = tail;
  let added: AlarmEventRead[] = [];
  let kept = tail.events;
  for (const event of change.events ?? []) {
    if (event.seq <= seq) continue;
    if (event.seq !== seq + 1) {
      from = event.seq - 1;
      kept = [];
      added = [];
    }
    added.push({ ...event, historyId: tail.id });
    seq = event.seq;
  }
  if (!added.length) return tail;
  let events = [...kept, ...added];
  if (events.length > ALARM_HISTORY_TAIL_KEPT) {
    events = events.slice(-ALARM_HISTORY_TAIL_KEPT);
    from = events[0].seq - 1;
  }
  return { ...tail, from, seq, events };
}

/** 通番 `seq` より後の出来事（古い順）。間が欠けていれば null。 */
export function eventsAfter(
  tail: AlarmHistoryTail,
  seq: number,
): readonly AlarmEventRead[] | null {
  if (seq < tail.from || seq > tail.seq) return null;
  return tail.events.filter((event) => event.seq > seq);
}

export type AlarmHistoryFilter = Pick<
  AlarmHistoryQuery,
  "fromMs" | "toMs" | "kind" | "labels" | "labelMissing"
>;

/** 届いた出来事を足してよい照会か。終わりの時刻を決めた照会には足さない。 */
export const followsHistory = (filter: AlarmHistoryFilter) =>
  filter.toMs === null;

/** 届いた出来事が照会に合うか（履歴の口の絞り込みと同じ規則）。 */
export function matchesHistory(
  { event, labels }: AlarmEventRead,
  filter: AlarmHistoryFilter,
): boolean {
  return (
    followsHistory(filter) &&
    (filter.kind === null || filter.kind.split(",").includes(event.kind)) &&
    matchesLabelConditions(labels, filter) &&
    (filter.fromMs === null || event.atMs >= filter.fromMs)
  );
}
