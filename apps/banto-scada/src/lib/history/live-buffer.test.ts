import { describe, expect, it } from "vitest";
import {
  EMPTY_LIVE_TRACK,
  LIVE_SAMPLE_LIMIT,
  liveFromSequence,
  liveTrackAppend,
  liveTrackBreak,
  type LiveTrack,
} from "./live-buffer";

const HOUR = 3_600_000;
const item = (
  tMs: number,
  value: number | null,
  sequence = tMs,
  sessionId = "s1",
  firstSequence = 0,
) => ({ tMs, value, sequence, sessionId, firstSequence });

function fill(
  count: number,
  options: { retainMs: number; limit?: number },
  value: (i: number) => number | null = (i) => i,
): LiveTrack {
  let t: LiveTrack = EMPTY_LIVE_TRACK;
  for (let i = 0; i < count; i++)
    t = liveTrackAppend(t, item(i * 100, value(i), i), options);
  return t;
}

describe("live track", () => {
  it("keeps one sequence per sample and the liveFrom item's sequence", () => {
    let t = liveTrackAppend(undefined, item(1000, null, 7), { retainMs: HOUR });
    expect(t).toBe(EMPTY_LIVE_TRACK);
    t = liveTrackAppend(t, item(2000, 5, 8), { retainMs: HOUR });
    t = liveTrackAppend(t, item(3000, null, 9), { retainMs: HOUR });
    expect(t.pen.liveFrom).toBe(2000);
    expect(t.sequences).toEqual([8, 9]);
    expect(liveFromSequence(t)).toBe(8);
    expect(t.sessionId).toBe("s1");
    expect(liveTrackAppend(t, item(3000, 1, 10), { retainMs: HOUR })).toBe(t);
  });

  it("drops to 90 % of the limit at once and liveFrom is the first value left", () => {
    const limit = 100;
    const options = { retainMs: 100 * HOUR, limit };
    let t = fill(limit, options, (i) => (i === 10 ? null : i));
    expect(t.pen.samples).toHaveLength(100);
    expect(t.pen.liveFrom).toBe(0);
    t = liveTrackAppend(t, item(100 * 100, 1, 100), options);
    // 101 > 100: keep the newest 90 (sequences 11..100).
    expect(t.pen.samples).toHaveLength(90);
    expect(t.pen.liveFrom).toBe(1100);
    expect(liveFromSequence(t)).toBe(11);
    expect(t.sequences).toHaveLength(90);
    // The next 10 appends do not move liveFrom.
    for (let i = 101; i <= 110; i++)
      t = liveTrackAppend(t, item(i * 100, i, i), options);
    expect(t.pen.liveFrom).toBe(1100);
    t = liveTrackAppend(t, item(111 * 100, 1, 111), options);
    expect(t.pen.samples).toHaveLength(90);
    expect(t.pen.liveFrom).toBe(2200);
  });

  it("skips leading nulls left by the cut", () => {
    const options = { retainMs: 100 * HOUR, limit: 10 };
    // Values 0..10; the cut keeps the newest 9 (2..10), and 2 and 3 are null.
    const t = fill(11, options, (i) => (i === 2 || i === 3 ? null : i));
    expect(t.pen.liveFrom).toBe(400);
    expect(t.pen.samples[0].value).toBe(4);
    expect(liveFromSequence(t)).toBe(4);
    expect(t.sequences).toEqual([4, 5, 6, 7, 8, 9, 10]);
  });

  it("uses 80 000 by default", () => {
    expect(LIVE_SAMPLE_LIMIT).toBe(80_000);
    // Build a full buffer directly: appending 80 000 one by one copies O(n²).
    const samples = Array.from({ length: 80_000 }, (_, i) => ({
      tMs: i * 100,
      value: i,
    }));
    const full: LiveTrack = {
      pen: { liveFrom: 0, samples },
      sequences: samples.map((_, i) => i),
      sessionId: "s1",
      firstSequence: 0,
    };
    const t = liveTrackAppend(full, item(80_000 * 100, 1, 80_000), {
      retainMs: 10 * HOUR,
    });
    expect(t.pen.samples).toHaveLength(72_000);
    expect(liveFromSequence(t)).toBe(8_001);
  });

  it("keeps the part's time eviction aligned", () => {
    const options = { retainMs: 1000 };
    let t = fill(11, options); // 0..1000, span 1000 ≤ 1100
    expect(t.pen.samples).toHaveLength(11);
    t = liveTrackAppend(t, item(1200, 12, 12), options);
    // span 1200 > 1100: keep tMs ≥ 200.
    expect(t.pen.liveFrom).toBe(200);
    expect(liveFromSequence(t)).toBe(2);
    expect(t.sequences).toHaveLength(t.pen.samples.length);
  });

  it("starts over on another session and on a break", () => {
    let t = fill(3, { retainMs: HOUR });
    t = liveTrackAppend(t, item(5000, 1, 0, "s2", 0), { retainMs: HOUR });
    expect(t.pen.liveFrom).toBe(5000);
    expect(t.sessionId).toBe("s2");
    expect(t.sequences).toEqual([0]);
    expect(liveTrackBreak()).toBe(EMPTY_LIVE_TRACK);
    expect(liveFromSequence(EMPTY_LIVE_TRACK)).toBeNull();
  });
});
