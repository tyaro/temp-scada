/**
 * When a history read of the always-on trend is final, and what to read again
 * (historian-live-trend §3.3, L3).
 *
 * The evidence is the H1 series result's commit `watermark`, never the
 * coverage reason: the SQLite reader returns no record and `unknownCoverage`
 * with a null watermark for a tick not committed yet. A read covering
 * `[a, liveFrom)` is **confirmed** when, for the pen's `liveFrom` item with
 * sequence `s`,
 *
 *   (1) the watermark is of the live session and `committedThrough ≥ s - 1`, or
 *   (2) `s` is that session's first sequence (nothing of this session lies
 *       before it),
 *
 * **and** the read reached `liveFrom` (`toMs ≥ liveFrom`; the watermark is the
 * series' latest commit whatever range was asked, so (1) alone says nothing
 * about `[toMs, liveFrom)`).
 *
 * The confirmed end of a read is then `min(liveFrom, toMs)`; otherwise nothing
 * is confirmed (the end is the request's start). It is never guessed from the
 * values in the answer: an all-missing minmax answer is not final to its end,
 * and `pendingFlush` is not final either.
 */
import {
  pruneBoundary,
  type BoundaryValues,
  type HybridSources,
  type TrendData,
} from "@banto-industrial/trend";
import type { HistoryResult } from "../history-contract";
import { liveFromSequence, type LiveTrack } from "./live-buffer";
import type { LiveQueryScheduler, RefetchLimiter } from "./live-scheduler";

export type HistoryWatermark = HistoryResult["series"][number]["watermark"];

/** The pen's `liveFrom` item: what the watermark is compared with. */
export interface LiveAnchor {
  readonly liveFrom: number;
  readonly sessionId: string;
  readonly sequence: number;
  readonly firstSequence: number;
}

export function liveAnchor(track: LiveTrack): LiveAnchor | null {
  const sequence = liveFromSequence(track);
  if (
    track.pen.liveFrom === null ||
    sequence === null ||
    track.sessionId === null ||
    track.firstSequence === null
  )
    return null;
  return {
    liveFrom: track.pen.liveFrom,
    sessionId: track.sessionId,
    sequence,
    firstSequence: track.firstSequence,
  };
}

/** (1) or (2): everything of the live session before `liveFrom` is committed. */
export function committedBeforeLive(
  watermark: HistoryWatermark,
  anchor: LiveAnchor,
): boolean {
  if (anchor.sequence === anchor.firstSequence) return true;
  return (
    watermark !== null &&
    watermark.sessionId === anchor.sessionId &&
    watermark.committedThrough >= anchor.sequence - 1
  );
}

/** The end of what the read `[fromMs, toMs)` makes final for the pen. */
export function confirmedEnd(
  request: { readonly fromMs: number; readonly toMs: number },
  watermark: HistoryWatermark,
  anchor: LiveAnchor,
): number {
  return committedBeforeLive(watermark, anchor)
    ? Math.min(anchor.liveFrom, request.toMs)
    : request.fromMs;
}

/** A boundary read `[startMs, liveFrom)` may settle only when this holds. */
export function boundaryConfirmed(
  range: { readonly endMs: number },
  watermark: HistoryWatermark,
  anchor: LiveAnchor,
): boolean {
  return (
    range.endMs >= anchor.liveFrom && committedBeforeLive(watermark, anchor)
  );
}

/** §2.2: the bins of one history read for a placement. */
export const HISTORY_POINT_BUDGET = 8000;
export function historyBins(
  widthPx: number,
  maxPointsPerSeries: number,
  seriesCount: number,
): number {
  const share = Math.floor(HISTORY_POINT_BUDGET / Math.max(1, seriesCount));
  const bins = Math.min(Math.floor(widthPx), maxPointsPerSeries, share);
  return Number.isFinite(bins) && bins >= 1 ? bins : 1;
}

/**
 * §3.3 hole filling: when a pen's confirmed end lies before its `liveFrom`
 * inside the display window, read the whole window `[now - windowMs, now)`
 * again (never the hole alone: H1's minmax grid would not line up) and replace
 * the history. A hole left of the window is not chased. The read waits for the
 * placement's refetch budget (`notBefore`). Null when no read is due.
 */
export function planRefill(input: {
  readonly key: string;
  readonly nowMs: number;
  readonly windowMs: number;
  /** Per live pen: its confirmed end and anchor. */
  readonly pens: readonly {
    readonly confirmedEndMs: number;
    readonly anchor: LiveAnchor;
  }[];
  readonly limiter: RefetchLimiter;
}): { fromMs: number; toMs: number; notBefore: number } | null {
  const toMs = Math.floor(input.nowMs);
  const fromMs = toMs - input.windowMs;
  const hole = input.pens.some(
    (p) => p.confirmedEndMs < p.anchor.liveFrom && p.anchor.liveFrom > fromMs,
  );
  if (!hole) return null;
  return {
    fromMs,
    toMs,
    notBefore: input.limiter.nextAt(input.key, input.nowMs),
  };
}

/** Replace a placement's history; boundary results of the old one go. */
export function replaceHistory(
  boundary: BoundaryValues,
  sources: HybridSources & { history: TrendData | null },
): BoundaryValues {
  return pruneBoundary(boundary, sources);
}

/** §3.3: a boundary read waits 10 s between attempts, six attempts at most. */
export const CONFIRM_RETRY_MS = 10_000;
export const CONFIRM_ATTEMPTS = 6;

export class LiveUnconfirmedError extends Error {
  constructor() {
    super("The history did not become final");
    this.name = "LiveUnconfirmedError";
  }
}

/**
 * One logical boundary read that settles only when final. Each physical
 * attempt goes through the scheduler's boundary slot of `signature` and gives
 * the one query slot back when it settles; the next attempt returns to the
 * same slot with `notBefore` 10 s later, so other placements go meanwhile.
 * After `CONFIRM_ATTEMPTS` it fails (the boundary stays missing).
 */
export async function fetchUntilConfirmed<T>(input: {
  readonly scheduler: LiveQueryScheduler;
  readonly placement: string;
  readonly signature: string;
  readonly signal: AbortSignal;
  readonly now: () => number;
  readonly run: (signal: AbortSignal) => Promise<T>;
  readonly confirmed: (result: T) => boolean;
}): Promise<T> {
  for (let attempt = 0; attempt < CONFIRM_ATTEMPTS; attempt++) {
    const result = await input.scheduler.submit(
      input.placement,
      { kind: "boundary", signature: input.signature },
      input.run,
      {
        signal: input.signal,
        notBefore: attempt === 0 ? undefined : input.now() + CONFIRM_RETRY_MS,
      },
    );
    if (input.confirmed(result)) return result;
  }
  throw new LiveUnconfirmedError();
}
