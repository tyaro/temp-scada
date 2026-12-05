import type { HistorySample } from "./history-contract";
import { serializeHubCsv } from "./hub-tag-csv";
import type { TuningTrendPen } from "./tuning-trend";
import { HistorySourceError } from "./history/presentation";

/** CSV に出す 1 点（時刻・値・品質）。品質の無い点（窓で集めた値）は null。 */
export type TuningCsvPoint = {
  tMs: number;
  value: number | boolean | null;
  quality: string | null;
};

/** 履歴の問い合わせの上限（幅 1 時間、系列あたり 2000 点、系列数 × 点数 8000）。 */
const MAX_CHUNK_MS = 60 * 60 * 1000;
export const TUNING_CSV_MAX_POINTS = 2000;
/** 周期が分からないときの周期（ms）。 */
export const TUNING_CSV_FALLBACK_PERIOD_MS = 1000;

/**
 * 範囲を、1 回の問い合わせで返る点数（幅 / 周期）が上限以内で、幅も契約の上限
 * （1 時間）以内になるように分ける。系列は 1 本ずつ問い合わせる前提。
 */
export function tuningCsvChunks(
  range: { startMs: number; endMs: number },
  periodMs: number | undefined,
): { fromMs: number; toMs: number }[] {
  const from = Math.floor(range.startMs);
  const to = Math.ceil(range.endMs);
  if (!Number.isFinite(from) || !Number.isFinite(to) || to <= from) return [];
  const period =
    periodMs !== undefined && Number.isFinite(periodMs) && periodMs > 0
      ? periodMs
      : TUNING_CSV_FALLBACK_PERIOD_MS;
  const width = Math.max(
    1,
    Math.min(MAX_CHUNK_MS, Math.floor(TUNING_CSV_MAX_POINTS * period)),
  );
  const chunks: { fromMs: number; toMs: number }[] = [];
  for (let at = from; at < to; at += width)
    chunks.push({ fromMs: at, toMs: Math.min(to, at + width) });
  return chunks;
}

/** 履歴の生の点を CSV の点にする（品質が無ければ null）。 */
export function tuningCsvPointOfSample(sample: HistorySample): TuningCsvPoint {
  return {
    tMs: sample.sampleTimeMs,
    value: sample.value,
    quality: sample.quality,
  };
}

const pad = (n: number, width = 2) => String(n).padStart(width, "0");

/** ローカル時刻の `YYYY-MM-DD HH:mm:ss.SSS`。 */
export function tuningCsvTime(ms: number): string {
  const d = new Date(ms);
  return (
    `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ` +
    `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`
  );
}

/** `tuning-<機器 ID>-<YYYYMMDD-HHmmss>.csv`（ファイル名に使えない文字は `_`）。 */
export function tuningCsvFileName(equipmentId: string, nowMs: number): string {
  const d = new Date(nowMs);
  const stamp =
    `${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-` +
    `${pad(d.getHours())}${pad(d.getMinutes())}${pad(d.getSeconds())}`;
  // eslint-disable-next-line no-control-regex
  const safe = equipmentId.replace(/[\/:*?"<>|\u0000-\u001f]/g, "_");
  return `tuning-${safe}-${stamp}.csv`;
}

const cell = (value: number | boolean | null) =>
  value === null
    ? ""
    : typeof value === "boolean"
      ? value
        ? "1"
        : "0"
      : String(value);

/**
 * 表示しているペンの値を CSV にする。列は `時刻`、ペンごとの `ラベル [単位]` と
 * `ラベル 品質`。行は点のある時刻の和集合を昇順に 1 時刻 1 行で、その時刻に点の
 * ないペンは空欄。`points` はペン名ごとの点（記録のペンは区間をまとめた全部）。
 * 範囲外の点は出さない（`endMs` は含む）。同じ時刻の点は後のものを使う。
 */
export function tuningCsv(
  pens: readonly TuningTrendPen[],
  range: { startMs: number; endMs: number },
  points: ReadonlyMap<string, readonly TuningCsvPoint[]>,
): string {
  const perPen = pens.map((pen) => {
    const byTime = new Map<number, TuningCsvPoint>();
    for (const point of points.get(pen.name) ?? [])
      if (point.tMs >= range.startMs && point.tMs <= range.endMs)
        byTime.set(point.tMs, point);
    return byTime;
  });
  const times = [
    ...new Set(perPen.flatMap((byTime) => [...byTime.keys()])),
  ].sort((a, b) => a - b);
  const header = [
    "時刻",
    ...pens.flatMap((pen) => [
      pen.unit ? `${pen.label} [${pen.unit}]` : pen.label,
      `${pen.label} 品質`,
    ]),
  ];
  const rows = times.map((t) => [
    tuningCsvTime(t),
    ...perPen.flatMap((byTime) => {
      const point = byTime.get(t);
      return point ? [cell(point.value), point.quality ?? ""] : ["", ""];
    }),
  ]);
  return serializeHubCsv([header, ...rows]);
}

/** 点が 1 つでもあるか（ボタンを使えるかの判定用）。 */
export function tuningCsvHasPoints(
  pens: readonly TuningTrendPen[],
  range: { startMs: number; endMs: number },
  points: ReadonlyMap<string, readonly TuningCsvPoint[]>,
): boolean {
  return pens.some((pen) =>
    (points.get(pen.name) ?? []).some(
      (p) => p.tMs >= range.startMs && p.tMs <= range.endMs,
    ),
  );
}

/**
 * 1 区間を読む。履歴が上限を超える（`tooManyPoints`。止まった系列や昔の区間は
 * 今の周期より細かく記録されていることがある）ときは、区間を半分に分けて読み直す。
 * 1 ms まで分けても超えるなら諦める。点は時刻の昇順で返す。
 */
export async function tuningCsvReadSplitting(
  chunk: { fromMs: number; toMs: number },
  read: (chunk: {
    fromMs: number;
    toMs: number;
  }) => Promise<readonly TuningCsvPoint[]>,
): Promise<TuningCsvPoint[]> {
  try {
    return [...(await read(chunk))];
  } catch (error) {
    const width = chunk.toMs - chunk.fromMs;
    if (
      !(error instanceof HistorySourceError) ||
      error.code !== "tooManyPoints" ||
      width < 2
    )
      throw error;
    const middle = chunk.fromMs + Math.floor(width / 2);
    const head = await tuningCsvReadSplitting(
      { fromMs: chunk.fromMs, toMs: middle },
      read,
    );
    const tail = await tuningCsvReadSplitting(
      { fromMs: middle, toMs: chunk.toMs },
      read,
    );
    return [...head, ...tail];
  }
}
