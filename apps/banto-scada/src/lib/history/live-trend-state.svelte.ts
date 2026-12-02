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
import { livePathOfKey, livePathRank } from "./live-demand";

/**
 * What a trend placement sees of the controller (#359 L4c): the views by
 * placement key (reactive), and its own mount / unmount. Passed down only to
 * the placements that run live (the operator view's screens, L5).
 */
export interface LiveTrendHost {
  readonly views: Readonly<Record<string, LiveTrendView>>;
  show(placement: LiveTrendShow): void;
  hide(key: string): void;
}

/** The controller and its host, made by the shell (Runtime / desktop Editor). */
export type LiveTrendState = ReturnType<typeof createLiveTrendState>;

export function createLiveTrendState(
  deps: Omit<LiveTrendControllerDeps, "onChange">,
) {
  let views = $state.raw<Readonly<Record<string, LiveTrendView>>>({});
  const controller = new LiveTrendController({
    ...deps,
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
    show(placement) {
      if (pending.length === 0) queueMicrotask(flush);
      pending = [...pending.filter((p) => p.key !== placement.key), placement];
    },
    hide(key) {
      pending = pending.filter((p) => p.key !== key);
      controller.hide(key);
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
