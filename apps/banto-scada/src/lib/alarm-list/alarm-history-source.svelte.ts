import { getContext, onDestroy, onMount, setContext, untrack } from "svelte";
import type { AlarmHistoryContext } from "../alarm-list";
import { alarmOriginalLang } from "../alarm-view-state.svelte";
import {
  createEventReader,
  EMPTY_EVENT_READ,
  type EventReader,
  type EventIdentity,
  type EventReaderState,
} from "../event-reader";
import type { DisplayLocale } from "../localization.svelte";
import type {
  AlarmEventRead,
  AlarmFeed,
  AlarmHistoryQuery,
} from "../project-file-service";
import { alarmReasonOf } from "./alarm-ack.svelte";
import type { AlarmFeedController } from "./alarm-feed-controller.svelte";

/** 画面の写しと照会先の接続が違う。前の行を捨て、次の写しを待つ。 */
export const ALARM_CONNECTION_CHANGED = "alarm_connection_changed";

/** 読んだ行と、読んだときの適用（行の名前は、このときの表示の情報で引く）。 */
export interface AlarmHistoryRead {
  readonly read: AlarmEventRead;
  readonly context: AlarmHistoryContext;
  /** 警報の名前の言語。別の Project の行は、原文の言語が分からない（空）。 */
  readonly lang: DisplayLocale | "";
}

export const alarmEventIdentity = ({
  read,
}: AlarmHistoryRead): EventIdentity => ({
  seq: read.seq,
  atMs: read.event.atMs,
  history: read.historyId ?? "",
  key: `${read.sessionId}/${read.event.kind}/${read.event.conditionId ?? ""}`,
});

/**
 * 画面に置く「警報の履歴」の行。1 つの画面（App・Runtime の窓）に 1 つ作り、照会の条件
 * （出す表で決まる。`AlarmHistoryQuery` の JSON）が同じ部品は同じ行を見る。条件ごとに、
 * 見えている部品がある間だけ読み、無くなれば行を捨てる。
 * 仕様: docs/design/graphics/event-list-part.md の「行を共有する範囲」
 */
export interface AlarmHistorySource {
  /** この端末で履歴を読めるか。 */
  readonly available: boolean;
  /**
   * 照会先の印。照会先（feed・Project・Hub・接続・写しの世代・利用者）が変わるか、
   * 通信が戻るたびに別のものになる。前の印の行は見せない。
   */
  readonly owner: object;
  stateOf(query: string): EventReaderState<readonly AlarmHistoryRead[]>;
  /** 部品が見えている間、その条件で読み続けさせる。返る関数で終える。 */
  watch(query: string): () => void;
}

/** 部品の初期化中に呼ぶ（`$effect` を持つ）。 */
export function provideAlarmHistory(options: {
  feed: () => Pick<AlarmFeed, "history"> | undefined;
  alarms: Pick<
    AlarmFeedController,
    "snapshot" | "snapshotCurrent" | "received" | "synced"
  >;
  projectId: () => string;
  /** 見ている利用者と権限の印。 */
  viewer: () => string;
}): void {
  const { alarms } = options;
  /**
   * 条件ごとの、見えている部品の数。数は普通の Map で数え、写しを `watchers` へ渡す。
   * `$effect` の後始末の中では `$state` が更新前の値を返すので、そこから数え直すと、
   * 同時に条件を替えたほかの部品の分が消える。
   */
  const counts = new Map<string, number>();
  let watchers = $state.raw<ReadonlyMap<string, number>>(new Map());
  /** 通信が戻るたびに進める。切れていた間の行に、続きをつながない。 */
  let link = $state(0);
  let wasSynced: boolean | null = null;
  const synced = $derived(
    alarms.synced && alarms.snapshot?.server?.current !== false,
  );
  $effect.pre(() => {
    if (synced && wasSynced === false) link = untrack(() => link) + 1;
    wasSynced = synced;
  });

  const feed = $derived(options.feed());
  const ready = $derived(alarms.snapshotCurrent);
  const shown = $derived(options.projectId());
  const viewer = $derived(options.viewer());
  const monitored = $derived(alarms.snapshot?.monitored?.projectId ?? null);
  const hub = $derived(alarms.snapshot?.server?.hubId ?? null);
  const connection = $derived(alarms.snapshot?.server?.connectionId ?? null);
  const session = $derived(alarms.snapshot?.engine?.session.id ?? null);
  const generation = $derived(
    alarms.snapshot?.engine?.session.generation ?? null,
  );
  const owner = $derived({
    feed,
    ready,
    shown,
    viewer,
    monitored,
    hub,
    connection,
    session,
    generation,
    link,
  });

  type State = EventReaderState<readonly AlarmHistoryRead[]>;
  let answers = $state.raw<
    ReadonlyMap<string, { readonly owner: object; readonly state: State }>
  >(new Map());
  const put = (query: string, value: { owner: object; state: State } | null) =>
    untrack(() => {
      const next = new Map(answers);
      if (value) next.set(query, value);
      else next.delete(query);
      answers = next;
    });
  const readers = new Map<string, { owner: object; reader: EventReader }>();
  const readerOf = (query: string, target: typeof owner) =>
    createEventReader<readonly AlarmHistoryRead[]>({
      read: async () => {
        const reads = await target.feed!.history!(
          JSON.parse(query) as AlarmHistoryQuery,
        );
        const applied = alarms.snapshot?.applied;
        const context = {
          projectId: applied?.projectId ?? null,
          displays: applied?.displays,
        };
        return reads.map((read) => ({
          read,
          context,
          // この端末の Engine の行は、監視中の Project の記録から読んだもの。
          lang: alarmOriginalLang(
            read.projectId === undefined ? target.monitored : read.projectId,
          ),
        }));
      },
      hides: (error) =>
        [
          "unauthorized",
          "forbidden",
          "alarm_permission_denied",
          ALARM_CONNECTION_CHANGED,
        ].includes(alarmReasonOf(error)),
      onchange: (state) => put(query, { owner: target, state }),
    });
  const stop = (query: string) => {
    readers.get(query)?.reader.dispose();
    readers.delete(query);
    put(query, null);
  };
  // 条件が増減しても、ほかの条件の読み手は続ける。照会先が替わればすべて作り直す。
  $effect(() => {
    const target = owner;
    const wanted = target.ready && target.feed?.history ? watchers : new Map();
    for (const [query, { owner }] of [...readers])
      if (owner !== target || !wanted.has(query)) stop(query);
    untrack(() => {
      for (const query of wanted.keys())
        if (!readers.has(query))
          readers.set(query, {
            owner: target,
            reader: readerOf(query, target),
          });
    });
  });
  onDestroy(() => {
    for (const { reader } of readers.values()) reader.dispose();
    readers.clear();
  });
  const signal = () => {
    for (const { reader } of readers.values()) reader.signal();
  };
  // 現在の行が変わらない知らせも合図にする。
  $effect(() => {
    alarms.received;
    signal();
  });
  onMount(() => {
    const visible = () => {
      if (!document.hidden) signal();
    };
    document.addEventListener("visibilitychange", visible);
    return () => document.removeEventListener("visibilitychange", visible);
  });

  setContext<AlarmHistorySource>(key, {
    get available() {
      return !!feed?.history;
    },
    get owner() {
      return owner;
    },
    stateOf(query) {
      const answer = answers.get(query);
      return answer?.owner === owner ? answer.state : EMPTY_EVENT_READ;
    },
    watch(query) {
      const add = (count: number) => {
        const total = (counts.get(query) ?? 0) + count;
        if (total) counts.set(query, total);
        else counts.delete(query);
        watchers = new Map(counts);
      };
      add(1);
      return () => add(-1);
    },
  });
}
const key = Symbol("alarm history");

/** 無ければ、この端末では警報の履歴を読めない。 */
export function getAlarmHistory(): AlarmHistorySource | undefined {
  return getContext<AlarmHistorySource | undefined>(key);
}
