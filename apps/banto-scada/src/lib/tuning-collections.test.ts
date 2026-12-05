import { describe, expect, it, vi } from "vitest";
import { tuningCollections } from "./tuning-collections.svelte";

// 収集中一覧（instrument-faceplate §5、#311 F6c）。
describe("tuningCollections", () => {
  const entry = (key: string, count: number) => ({
    key,
    equipmentId: `eq-${key}`,
    title: key,
    startedMs: 0,
    count,
    stop: vi.fn(),
    front: vi.fn(),
  });

  it("同じ鍵は置き換えて順を保ち、外すと消える", () => {
    tuningCollections.put(entry("a", 1));
    tuningCollections.put(entry("b", 1));
    tuningCollections.put(entry("a", 5));
    expect(
      tuningCollections.entries.map((item) => [item.key, item.count]),
    ).toEqual([
      ["a", 5],
      ["b", 1],
    ]);
    tuningCollections.remove("a");
    tuningCollections.remove("missing");
    expect(tuningCollections.entries.map((item) => item.key)).toEqual(["b"]);
    tuningCollections.remove("b");
    expect(tuningCollections.entries).toEqual([]);
  });
});
