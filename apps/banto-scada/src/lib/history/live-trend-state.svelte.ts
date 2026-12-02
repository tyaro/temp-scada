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

/**
 * What a trend placement sees of the controller (#359 L4c): the views by
 * placement key (reactive), and its own mount / unmount. Passed down only to
 * the placements that run live (Runtime's main screen).
 */
export interface LiveTrendHost {
  readonly views: Readonly<Record<string, LiveTrendView>>;
  show(placement: LiveTrendShow): void;
  hide(key: string): void;
}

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
  const host: LiveTrendHost = {
    get views() {
      return views;
    },
    show: (placement) => controller.show([placement]),
    hide: (key) => controller.hide(key),
  };
  return {
    controller,
    host,
    get views() {
      return views;
    },
  };
}
