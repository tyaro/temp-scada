import { afterEach, describe, expect, it, vi } from "vitest";
import { LiveTrendController } from "./live-trend-controller";
import { createLiveTrendState } from "./live-trend-state.svelte";
import {
  liveEmbeddedPath,
  livePlacementKey,
  livePlacementPath,
} from "./live-demand";
import { editorLiveStart } from "../../native/live-trend";

function state() {
  return createLiveTrendState({
    invoke: (async () => undefined) as never,
    listen: (async () => () => {}) as never,
    source: { query: async () => ({}) } as never,
    start: editorLiveStart,
    refreshContext: () => {},
  });
}
const show = (path: string) => ({
  key: livePlacementKey(path, "trend:1"),
  definitionId: "trend:1",
  widthPx: 300,
});

afterEach(() => vi.restoreAllMocks());

describe("live trend host (L5)", () => {
  it("shows placements that mount together in one batch, main first", async () => {
    const spy = vi.spyOn(LiveTrendController.prototype, "show");
    const { host } = state();
    const header = show(livePlacementPath("header", "h", "o"));
    const embedded = show(
      liveEmbeddedPath(livePlacementPath("main", "s", "v"), "c"),
    );
    const main = show(livePlacementPath("main", "s", "o"));
    const popup = show(livePlacementPath("popup", "p", "o"));
    host.show(popup);
    host.show(header);
    host.show(embedded);
    host.show(main);
    expect(spy).not.toHaveBeenCalled();
    await Promise.resolve();
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy.mock.calls[0][0]).toEqual([main, header, embedded, popup]);
  });

  it("drops a placement hidden before its batch is shown", async () => {
    const spy = vi.spyOn(LiveTrendController.prototype, "show");
    const { host } = state();
    const a = show(livePlacementPath("main", "s", "a"));
    const b = show(livePlacementPath("main", "s", "b"));
    host.show(a);
    host.show(b);
    host.hide(a.key);
    await Promise.resolve();
    expect(spy.mock.calls.flatMap((c) => c[0])).toEqual([b]);
  });

  it("keeps only the latest show of a key within a batch", async () => {
    const spy = vi.spyOn(LiveTrendController.prototype, "show");
    const { host } = state();
    const a = show(livePlacementPath("main", "s", "a"));
    host.show(a);
    host.show({ ...a, widthPx: 500 });
    await Promise.resolve();
    expect(spy.mock.calls.flatMap((c) => c[0])).toEqual([
      { ...a, widthPx: 500 },
    ]);
  });
});
