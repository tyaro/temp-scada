/**
 * `$state.raw` wrapper of the always-on trend's controller (#359 L4b): the
 * views keyed by placement, replaced as a whole on each change so a
 * `TrendPainting` re-renders only when its own view object changed.
 */
import {
  LiveTrendController,
  type LiveTrendControllerDeps,
  type LiveTrendView,
} from "./live-trend-controller";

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
  return {
    controller,
    get views() {
      return views;
    },
  };
}
