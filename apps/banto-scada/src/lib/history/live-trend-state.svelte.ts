/**
 * `$state.raw` wrapper of the always-on trend's controller (#359 L4b): the
 * views keyed by placement, replaced as a whole on each change so a
 * `TrendPainting` re-renders only when its own view object changed.
 */
import {
  LiveTrendController,
  type LiveTrendControllerDeps,
  type LiveTrendShow,
  type LiveTrendView,
} from "./live-trend-controller";
import { ownHistoryJson } from "./owned-json";
import { sameHistoryQuery } from "./presentation";
import {
  parseHistoryContract,
  type HistoryQuery,
  type HistoryResult,
} from "../history-contract";
import { livePathOfKey, livePathRank } from "./live-demand";
import type { HistoryContext } from "./workspace-model";

/**
 * What a trend placement sees of the controller (#359 L4c): the views by
 * placement key (reactive), and its own mount / unmount. Passed down only to
 * the placements that run live (the operator view's screens, L5).
 */
export interface LiveTrendHost {
  readonly views: Readonly<Record<string, LiveTrendView>>;
  /**
   * The context the controller runs on (reactive). The tuning window finds its
   * recorded slots here by external name (instrument-faceplate §5, #311 F6b).
   */
  readonly context: HistoryContext | undefined;
  show(placement: LiveTrendShow): void;
  hide(key: string): void;
  /**
   * 履歴を 1 回読む（チューニングの窓の CSV 出力、F6d）。常時表示の読取とは別に、
   * 返事を契約で検証して返す。問い合わせと合わない返事・読めない履歴は投げる。
   */
  read(query: HistoryQuery, signal: AbortSignal): Promise<HistoryResult>;
}

const MAX_READ_BYTES = 8 * 1024 * 1024;

/** The controller and its host, made by the shell (Runtime / desktop Editor). */
export type LiveTrendState = ReturnType<typeof createLiveTrendState>;

export function createLiveTrendState(
  deps: Omit<LiveTrendControllerDeps, "onChange">,
) {
  let views = $state.raw<Readonly<Record<string, LiveTrendView>>>({});
  let context = $state.raw<HistoryContext | undefined>();
  const controller = new LiveTrendController({
    ...deps,
    onContext(next) {
      context = next;
    },
    onChange(key, view) {
      const next = { ...views };
      if (view) next[key] = view;
      else delete next[key];
      views = next;
    },
  });
  // Placements that mount together (a screen switch, a Popup) are shown in one
  // batch ordered main → frame → embedded → Popup (§2.1), not in the order
  // their components happen to mount (the header region mounts first).
  let pending: LiveTrendShow[] = [];
  const flush = () => {
    const batch = pending
      .map((p, i) => ({ p, i, rank: livePathRank(livePathOfKey(p.key)) }))
      .sort((a, b) => a.rank - b.rank || a.i - b.i)
      .map(({ p }) => p);
    pending = [];
    controller.show(batch);
  };
  const host: LiveTrendHost = {
    get views() {
      return views;
    },
    get context() {
      return context;
    },
    show(placement) {
      if (pending.length === 0) queueMicrotask(flush);
      pending = [...pending.filter((p) => p.key !== placement.key), placement];
    },
    hide(key) {
      pending = pending.filter((p) => p.key !== key);
      controller.hide(key);
    },
    async read(query, signal) {
      const reply = await deps.source.query(query, { signal });
      const parsed = parseHistoryContract(
        ownHistoryJson(reply, MAX_READ_BYTES),
      );
      if (parsed.kind !== "result" || !sameHistoryQuery(query, parsed.query))
        throw Error("History response does not match the query");
      if (parsed.status === "unavailable") throw Error("History unavailable");
      return parsed;
    },
  };
  return {
    controller,
    host,
    /** Ask the host for the context again (the shell's `refreshContext`). */
    refreshContext: () => deps.refreshContext(),
    get views() {
      return views;
    },
  };
}
