import { HistorySourceError } from "./history/presentation";
import { describe, expect, it } from "vitest";
import type { TuningTrendPen } from "./tuning-trend";
import {
  tuningCsv,
  tuningCsvChunks,
  tuningCsvReadSplitting,
  tuningCsvFileName,
  tuningCsvTime,
  type TuningCsvPoint,
} from "./tuning-trend-csv";

const pen = (name: string, label: string, unit?: string): TuningTrendPen => ({
  name,
  label,
  ...(unit ? { unit } : {}),
  min: 0,
  max: 100,
  colorSlot: 1,
  externalName: null,
});
const at = (h: number, m: number, s: number, ms = 0) =>
  new Date(2026, 11, 6, h, m, s, ms).getTime();
const point = (
  tMs: number,
  value: number | boolean | null,
  quality: string | null = null,
): TuningCsvPoint => ({ tMs, value, quality });
const lines = (csv: string) =>
  csv.replace("\uFEFF", "").trimEnd().split("\r\n");

describe("tuningCsv", () => {
  const range = { startMs: at(10, 0, 0), endMs: at(10, 1, 0) };
  it("unions times, leaves empty cells, keeps quality and the unit", () => {
    const csv = tuningCsv(
      [pen("pv", "PV", "℃"), pen("run", "運転")],
      range,
      new Map([
        ["pv", [point(at(10, 0, 2), 1.5), point(at(10, 0, 1), 1)]],
        [
          "run",
          [
            point(at(10, 0, 1), true, "good"),
            point(at(10, 0, 3), false, "bad"),
          ],
        ],
      ]),
    );
    expect(csv.startsWith("\uFEFF")).toBe(true);
    expect(lines(csv)).toEqual([
      "時刻,PV [℃],PV 品質,運転,運転 品質",
      "2026-12-06 10:00:01.000,1,,1,good",
      "2026-12-06 10:00:02.000,1.5,,,",
      "2026-12-06 10:00:03.000,,,0,bad",
    ]);
  });
  it("drops points outside the range and quotes cells", () => {
    const csv = tuningCsv(
      [pen("a", 'A,"x"')],
      range,
      new Map([
        [
          "a",
          [
            point(at(9, 59, 59), 1),
            point(at(10, 0, 0, 5), 2),
            point(at(10, 1, 1), 3),
          ],
        ],
      ]),
    );
    expect(lines(csv)).toEqual([
      '時刻,"A,""x""","A,""x"" 品質"',
      "2026-12-06 10:00:00.005,2,",
    ]);
  });
  it("writes a null value as an empty cell and merges segments in time order", () => {
    const csv = tuningCsv(
      [pen("a", "A")],
      range,
      new Map([
        [
          "a",
          [
            point(at(10, 0, 5), 5, "good"),
            point(at(10, 0, 1), null, "bad"),
            point(at(10, 0, 3), 3, "good"),
          ],
        ],
      ]),
    );
    expect(lines(csv).slice(1)).toEqual([
      "2026-12-06 10:00:01.000,,bad",
      "2026-12-06 10:00:03.000,3,good",
      "2026-12-06 10:00:05.000,5,good",
    ]);
  });
});

describe("tuningCsvChunks", () => {
  it("splits so each chunk stays within 2000 points and one hour", () => {
    // 1 秒周期は 2000 点 = 2,000 秒で分かれる。
    const chunks = tuningCsvChunks({ startMs: 0, endMs: 5_000_000 }, 1000);
    expect(chunks.map((c) => c.toMs - c.fromMs)).toEqual([
      2_000_000, 2_000_000, 1_000_000,
    ]);
    // 遅い周期でも幅は 1 時間まで。
    const slow = tuningCsvChunks({ startMs: 0, endMs: 5_000_000 }, 60_000);
    expect(slow.map((c) => c.toMs - c.fromMs)).toEqual([3_600_000, 1_400_000]);
    const fast = tuningCsvChunks({ startMs: 0, endMs: 100_000 }, 100);
    expect(fast.map((c) => c.toMs - c.fromMs)).toEqual([100_000]);
    const dense = tuningCsvChunks({ startMs: 0, endMs: 1_000_000 }, 10);
    expect(dense).toHaveLength(50);
    expect(dense[0].toMs - dense[0].fromMs).toBe(20_000);
  });
  it("falls back to 1000 ms and returns nothing for an empty range", () => {
    expect(
      tuningCsvChunks({ startMs: 0, endMs: 1000 }, undefined),
    ).toHaveLength(1);
    expect(tuningCsvChunks({ startMs: 5, endMs: 5 }, 1000)).toEqual([]);
  });
});

describe("names", () => {
  it("formats times and the file name locally", () => {
    expect(tuningCsvTime(at(1, 2, 3, 4))).toBe("2026-12-06 01:02:03.004");
    expect(tuningCsvFileName("eq/1", at(1, 2, 3))).toBe(
      "tuning-eq_1-20261206-010203.csv",
    );
  });
});

describe("上限を超えた区間の読み直し（#464 レビュー）", () => {
  it("tooManyPoints なら半分に分けて読み直し、時刻の順につなぐ", async () => {
    const calls: [number, number][] = [];
    const points = await tuningCsvReadSplitting(
      { fromMs: 0, toMs: 4000 },
      async ({ fromMs, toMs }) => {
        calls.push([fromMs, toMs]);
        if (toMs - fromMs > 1000) throw new HistorySourceError("tooManyPoints");
        return [{ tMs: fromMs, value: fromMs, quality: "good" }];
      },
    );
    expect(points.map((p) => p.tMs)).toEqual([0, 1000, 2000, 3000]);
    expect(calls[0]).toEqual([0, 4000]);
  });
  it("ほかの失敗はそのまま投げる", async () => {
    await expect(
      tuningCsvReadSplitting({ fromMs: 0, toMs: 4000 }, async () => {
        throw new HistorySourceError("failed");
      }),
    ).rejects.toThrow();
  });
});
