import { describe, expect, it } from "vitest";
import sample from "../../../../../examples/minimal.project.json";
import { parseProject } from "../project";
import type { TrendDefinition } from "../trend-definitions";
import {
  LIVE_SERIES_GRACE_MS,
  LiveDemand,
  liveEmbeddedPath,
  livePathOfKey,
  livePathRank,
  livePlacementKey,
  livePlacementPath,
} from "./live-demand";
import { livePlan, liveSeriesIds } from "./live-plan";
import type { HistoryContext } from "./workspace-model";

const HOUR = 3_600_000;
const demand = (key: string, seriesIds: string[], windowMs = 600_000) => ({
  key,
  seriesIds,
  windowMs,
});
function clock() {
  let t = 0;
  return { now: () => t, advance: (ms: number) => (t += ms) };
}

describe("placements", () => {
  it("runs four, queues the fifth and lets it in when one hides", () => {
    const d = new LiveDemand();
    d.show(["a", "b", "c", "d", "e", "f"].map((k) => demand(k, [])));
    expect(d.activeKeys()).toEqual(["a", "b", "c", "d"]);
    expect(d.waitingKeys()).toEqual(["e", "f"]);
    expect(d.placementState("e")).toBe("waiting");
    d.hide("b");
    expect(d.activeKeys()).toEqual(["a", "c", "d", "e"]);
    expect(d.waitingKeys()).toEqual(["f"]);
    expect(d.placementState("b")).toBeUndefined();
  });

  it("never evicts a running placement for a later one", () => {
    const d = new LiveDemand();
    d.show(["a", "b", "c", "d"].map((k) => demand(k, [])));
    d.show([demand("z", [])]);
    expect(d.activeKeys()).toEqual(["a", "b", "c", "d"]);
    d.show([demand("a", ["x"])]);
    expect(d.activeKeys()).toEqual(["a", "b", "c", "d"]);
  });

  it("keys by path and definition, not by context", () => {
    expect(livePlacementKey("main/1", "trend:1")).not.toBe(
      livePlacementKey("main/1", "trend:2"),
    );
    expect(livePlacementKey("a", "b/c")).not.toBe(livePlacementKey("a/b", "c"));
  });
});

describe("placement paths (L5)", () => {
  it("keeps the main screen's bare path and prefixes the other regions", () => {
    expect(livePlacementPath("main", "s", "o")).toBe("s/o");
    expect(livePlacementPath("header", "s", "o")).toBe("header:s/o");
    expect(livePlacementPath("popup", "s", "o")).toBe("popup:s/o");
    expect(liveEmbeddedPath("footer:s/v", "c")).toBe("footer:s/v/c");
    // The same screen as main and header, and the same child in two embeds.
    const paths = [
      livePlacementPath("main", "s", "o"),
      livePlacementPath("header", "s", "o"),
      liveEmbeddedPath(livePlacementPath("main", "s", "v1"), "c"),
      liveEmbeddedPath(livePlacementPath("main", "s", "v2"), "c"),
    ];
    expect(new Set(paths).size).toBe(4);
  });

  it("ranks main → frame → embedded → Popup → embedded in a Popup", () => {
    const ranked = [
      liveEmbeddedPath(livePlacementPath("popup", "p", "v"), "c"),
      livePlacementPath("popup", "p", "o"),
      liveEmbeddedPath(livePlacementPath("header", "h", "v"), "c"),
      livePlacementPath("footer", "f", "o"),
      livePlacementPath("header", "h", "o"),
      livePlacementPath("main", "s", "o"),
    ].map(livePathRank);
    expect(ranked).toEqual([4, 3, 2, 1, 1, 0]);
  });

  it("reads the path back from a placement key", () => {
    expect(livePathOfKey(livePlacementKey("popup:s/o", "t"))).toBe("popup:s/o");
  });
});

describe("series", () => {
  it("shares one subscription per series across placements", () => {
    const d = new LiveDemand();
    d.show([demand("a", ["s1", "s2"]), demand("b", ["s2", "s3"], HOUR)]);
    expect(d.subscribedSeriesIds()).toEqual(["s1", "s2", "s3"]);
    // The widest window decides the retention.
    expect(d.series().get("s2")?.retainMs).toBe(2 * HOUR);
    expect(d.series().get("s1")?.retainMs).toBe(30 * 60_000);
  });

  it("caps distinct series at 8 in demand order; the rest are history only", () => {
    const d = new LiveDemand();
    const ids = (from: number, n: number) =>
      Array.from({ length: n }, (_, i) => `s${from + i}`);
    d.show([demand("a", ids(0, 6)), demand("b", ids(4, 6))]);
    expect(d.subscribedSeriesIds()).toEqual(ids(0, 8));
    expect(d.liveLimited("a")).toEqual([]);
    expect(d.liveLimited("b")).toEqual(["s8", "s9"]);
  });

  it("keeps an undemanded series 30 s in grace, counted, then releasing", () => {
    const c = clock();
    const d = new LiveDemand({ now: c.now });
    const ids = Array.from({ length: 8 }, (_, i) => `s${i}`);
    d.show([demand("a", ids)]);
    d.hide("a");
    expect(d.series().get("s0")?.state).toBe("grace");
    expect(d.subscribedSeriesIds()).toEqual(ids);
    // Grace series fill the limit: a new series has no room.
    d.show([demand("b", ["n1"])]);
    expect(d.liveLimited("b")).toEqual(["n1"]);
    // Coming back within grace keeps the buffer.
    d.show([demand("c", ["s0"])]);
    expect(d.series().get("s0")?.state).toBe("subscribed");
    c.advance(LIVE_SERIES_GRACE_MS - 1);
    expect(d.tick()).toBe(false);
    c.advance(1);
    expect(d.tick()).toBe(true);
    expect(d.series().get("s1")?.state).toBe("releasing");
    expect(d.series().get("s0")?.state).toBe("subscribed");
    // Releasing still counts until the host confirms.
    expect(d.liveLimited("b")).toEqual(["n1"]);
    expect(d.subscribedSeriesIds()).toEqual(["s0"]);
    d.released(ids.slice(1));
    expect(d.liveLimited("b")).toEqual([]);
    expect(d.subscribedSeriesIds()).toEqual(["s0", "n1"]);
  });

  it("retires every placement and buffer on a new context", () => {
    const d = new LiveDemand();
    d.show([demand("a", ["s1"]), demand("b", ["s2"])]);
    d.retire();
    expect(d.activeKeys()).toEqual([]);
    expect(d.subscribedSeriesIds()).toEqual([]);
    expect(d.series().get("s1")?.state).toBe("releasing");
    // The new context's placement waits for the old delivery to end.
    d.show([demand("a", ["s1"])]);
    expect(d.liveLimited("a")).toEqual(["s1"]);
    d.released(["s1", "s2"]);
    expect(d.liveLimited("a")).toEqual([]);
    expect(d.subscribedSeriesIds()).toEqual(["s1"]);
  });
});

describe("live plan", () => {
  const project = parseProject(JSON.stringify(sample));
  const definition = (namespace: string, seriesIds: string[]) =>
    ({
      id: "trend:1",
      name: "温度",
      historianNamespace: namespace,
      pens: seriesIds.map((seriesId, i) => ({
        id: `pen:${i}`,
        seriesId,
        color: "#336699",
      })),
      windowMs: 600_000,
      mode: "minmax",
      maxPointsPerSeries: 600,
    }) satisfies TrendDefinition;
  const context: HistoryContext = {
    version: 3,
    kind: "historyContext",
    contextId: "applied:3",
    historianNamespace: "archive:main",
    projectId: project.manifest.projectId,
    projectRevision: project.manifest.projectRevision,
    series: [
      {
        seriesId: "history:1",
        label: "温度",
        live: {
          segmentId: "segment:1",
          valueType: "number",
          unit: "℃",
          periodMs: 1000,
        },
      },
      {
        seriesId: "history:2",
        label: "運転",
        liveUnavailable: "recorderStopped",
      },
    ],
  };

  it("maps pens to the context's live mapping", () => {
    const plan = livePlan(
      { trends: [definition("archive:main", ["history:1", "history:2"])] },
      context,
      "trend:1",
    );
    if (!plan.definition) throw Error(plan.issue);
    expect(plan.contextId).toBe("applied:3");
    expect(
      plan.pens.map((p) => [
        p.seriesId,
        p.live?.segmentId ?? null,
        p.liveUnavailable,
      ]),
    ).toEqual([
      ["history:1", "segment:1", null],
      ["history:2", null, "recorderStopped"],
    ]);
    expect(liveSeriesIds(plan)).toEqual(["history:1"]);
  });

  it("asks for nothing for the same IDs in another namespace", () => {
    const plan = livePlan(
      { trends: [definition("archive:other", ["history:1"])] },
      context,
      "trend:1",
    );
    expect(plan.issue).toBe("保存トレンドと接続先のnamespaceが一致しません");
    expect(plan.definition).toBeUndefined();
    expect(liveSeriesIds(plan)).toEqual([]);
  });

  it("asks for nothing when one pen's series is missing", () => {
    const plan = livePlan(
      { trends: [definition("archive:main", ["history:1", "history:9"])] },
      context,
      "trend:1",
    );
    expect(plan.issue).toBe("保存トレンドの全系列が接続先の一覧にありません");
    expect(liveSeriesIds(plan)).toEqual([]);
  });
});
