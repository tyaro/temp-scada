/**
 * One series' live ring buffer for the always-on trend (historian-live-trend
 * §2.2・§3.2・§3.3, L3). It wraps the trend part's `liveAppend` with:
 *
 * - **a hard sample limit** (`LIVE_SAMPLE_LIMIT`). The part evicts by time
 *   only, past 1.1 × `retainMs`, so time alone does not bound the count. Past
 *   the limit the oldest samples go in one step down to 90 % of it, and
 *   `liveFrom` becomes the first remaining value's time (the part's own
 *   `normalize` rule: leading `null`s go too). `liveFrom` therefore moves only
 *   once per 10 % of the limit, not on every sample.
 * - **the record's `sequence` per sample** and the batch's `sessionId` /
 *   `firstSequence`, so the history's commit watermark can be compared with
 *   the `liveFrom` item (§3.3, `live-confirm.ts`). A batch of another session
 *   breaks the line first (the host sends a `session` break too; this guards
 *   the order).
 *
 * State is immutable like the part's (unchanged input returns the same
 * object), so it fits `$state.raw`.
 */
import {
  EMPTY_LIVE_PEN,
  liveAppend,
  type LivePen,
  type LiveSample,
} from "@banto-industrial/trend";

/** Samples one series keeps at most (§2.2: 1 h window at 100 ms, twice, × 1.1). */
export const LIVE_SAMPLE_LIMIT = 80_000;
/** What a buffer over the limit is cut down to, as a share of the limit. */
export const LIVE_TRIM_RATIO = 0.9;

export interface LiveTrack {
  readonly pen: LivePen;
  /** The record sequence of each sample in `pen.samples` (same length). */
  readonly sequences: readonly number[];
  /** The recording session of the samples; null while empty. */
  readonly sessionId: string | null;
  /** The first sequence of that session (§3.3 (2)); null while empty. */
  readonly firstSequence: number | null;
}

export const EMPTY_LIVE_TRACK: LiveTrack = Object.freeze({
  pen: EMPTY_LIVE_PEN,
  sequences: Object.freeze([]) as readonly number[],
  sessionId: null,
  firstSequence: null,
});

/** One item of a committed tick batch, for one series. */
export interface LiveTrackSample extends LiveSample {
  readonly sessionId: string;
  readonly sequence: number;
  readonly firstSequence: number;
}

export interface LiveTrackOptions {
  /** `liveRetainMs(windowMs)` of the widest placement drawing the series. */
  retainMs: number;
  /** Defaults to `LIVE_SAMPLE_LIMIT`. Positive integer. */
  limit?: number;
}

/** Drop leading `null`s; `liveFrom` is the first value left (or empty). */
function normalize(
  samples: readonly LiveSample[],
  sequences: readonly number[],
  sessionId: string,
  firstSequence: number,
): LiveTrack {
  const i = samples.findIndex((s) => s.value !== null);
  if (i < 0) return EMPTY_LIVE_TRACK;
  const rest = samples.slice(i);
  return {
    pen: { liveFrom: rest[0].tMs, samples: rest },
    sequences: sequences.slice(i),
    sessionId,
    firstSequence,
  };
}

/** Append one sample, keeping the sequences aligned and the count bounded. */
export function liveTrackAppend(
  track: LiveTrack | undefined,
  sample: LiveTrackSample,
  options: LiveTrackOptions,
): LiveTrack {
  let cur = track ?? EMPTY_LIVE_TRACK;
  if (
    cur.sessionId !== null &&
    (cur.sessionId !== sample.sessionId ||
      cur.firstSequence !== sample.firstSequence)
  )
    cur = EMPTY_LIVE_TRACK;
  const pen = liveAppend(
    cur.pen,
    { tMs: sample.tMs, value: sample.value },
    { retainMs: options.retainMs },
  );
  if (pen === cur.pen) return cur;
  // The part's result is always a suffix of [...old, new].
  const all = [...cur.sequences, sample.sequence];
  let samples = pen.samples;
  // Copy again only when the part evicted something.
  let sequences =
    all.length === samples.length
      ? all
      : all.slice(all.length - samples.length);
  const limit =
    Number.isSafeInteger(options.limit) && (options.limit ?? 0) > 0
      ? (options.limit as number)
      : LIVE_SAMPLE_LIMIT;
  if (samples.length > limit) {
    const keep = Math.max(1, Math.floor(limit * LIVE_TRIM_RATIO));
    samples = samples.slice(samples.length - keep);
    sequences = sequences.slice(sequences.length - keep);
    return normalize(
      samples,
      sequences,
      sample.sessionId,
      sample.firstSequence,
    );
  }
  return {
    pen,
    sequences,
    sessionId: pen.liveFrom === null ? null : sample.sessionId,
    firstSequence: pen.liveFrom === null ? null : sample.firstSequence,
  };
}

/** The line broke (`liveBreak`): wait for the next value. */
export function liveTrackBreak(): LiveTrack {
  return EMPTY_LIVE_TRACK;
}

/** The sequence of the `liveFrom` item, or null while empty. */
export function liveFromSequence(track: LiveTrack): number | null {
  return track.pen.liveFrom === null ? null : (track.sequences[0] ?? null);
}
