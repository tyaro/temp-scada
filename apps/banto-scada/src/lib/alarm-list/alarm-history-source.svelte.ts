import { getContext, onMount, setContext, untrack } from "svelte";
import { ALARM_HISTORY_PAGE, type AlarmHistoryContext } from "../alarm-list";
import { alarmOriginalLang } from "../alarm-view-state.svelte";
import {
  createEventReader,
  EMPTY_EVENT_READ,
  type EventIdentity,
  type EventReaderState,
} from "../event-reader";
import type { DisplayLocale } from "../localization.svelte";
import type { AlarmEventRead, AlarmFeed } from "../project-file-service";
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
 * 画面に置く「警報の履歴」の行。1 つの画面（App・Runtime の窓）に 1 つ作り、置いた部品の
 * すべてが同じ行を見る。見えている部品がある間だけ読み、無くなれば行を捨てる。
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
  readonly state: EventReaderState<readonly AlarmHistoryRead[]>;
  /** 部品が見えている間、読み続けさせる。返る関数で終える。 */
  watch(): () => void;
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
  let watchers = $state(0);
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

  let answer = $state.raw<{
    owner: object;
    state: EventReaderState<readonly AlarmHistoryRead[]>;
  } | null>(null);
  let signal: (() => void) | null = null;
  const watching = $derived(watchers > 0);
  $effect(() => {
    const target = owner;
    if (!watching || !target.ready || !target.feed?.history) return;
    const reader = createEventReader<readonly AlarmHistoryRead[]>({
      read: async () => {
        const reads = await target.feed!.history!({
          beforeSeq: null,
          fromMs: null,
          toMs: null,
          kind: null,
          limit: ALARM_HISTORY_PAGE,
        });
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
      onchange: (state) => (answer = { owner: target, state }),
    });
    signal = reader.signal;
    return () => {
      reader.dispose();
      signal = null;
      answer = null;
    };
  });
  // 現在の行が変わらない知らせも合図にする。
  $effect(() => {
    alarms.received;
    signal?.();
  });
  onMount(() => {
    const visible = () => {
      if (!document.hidden) signal?.();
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
    get state() {
      return answer?.owner === owner ? answer.state : EMPTY_EVENT_READ;
    },
    watch() {
      untrack(() => (watchers += 1));
      return () => untrack(() => (watchers -= 1));
    },
  });
}
const key = Symbol("alarm history");

/** 無ければ、この端末では警報の履歴を読めない。 */
export function getAlarmHistory(): AlarmHistorySource | undefined {
  return getContext<AlarmHistorySource | undefined>(key);
}
