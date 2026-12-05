/**
 * The always-on trend's one query scheduler (historian-live-trend §2.3・§2.4,
 * L3). Every placement's history reads go through it, and the host sees at
 * most one of them at a time.
 *
 * - **Slots per placement**: one normal read (a new one replaces the waiting
 *   one) and one boundary read per request signature (replaces only the same
 *   signature). A deferred retry (§3.3) is the same slot again with
 *   `notBefore`, so it adds nothing. At most `MAX_BOUNDARY_WAITING`
 *   boundary reads wait per placement; past it the oldest is dropped.
 * - **Order**: placements take turns (round robin), one physical query per
 *   turn. Within a placement, boundary reads go before the normal read. An
 *   entry before its `notBefore` is skipped and the turn moves on; when nothing
 *   is ready a timer wakes the scheduler at the earliest `notBefore`.
 * - **Workspace first**: while the user's HistoryWorkspace search waits or
 *   runs (`workspaceBusy(true)`), no new query starts here; the running one is
 *   left to finish. So the App has at most two queries at the host.
 * - **Cancellation**: `cancel(placement)` rejects its waiting entries and
 *   aborts its running one at once (the caller's promise rejects with an
 *   AbortError), but **the running query keeps the one slot until its promise
 *   settles** — an abort is a request, and a source that ignores it must not
 *   let queries pile up at the host (§2.4).
 * - A caller's `signal` withdraws one entry the same way (the boundary
 *   loader's logical request left the plan).
 * - Failed reads are not retried here (§2.3); the caller decides.
 */

/** An AbortError as `isAbortError` of the trend part recognizes it. */
/**
 * Boundary reads one placement may have waiting: one per pen of a definition
 * (8). With the one normal read, four placements wait for 36 at most.
 */
export const MAX_BOUNDARY_WAITING = 8;

export function abortError(): Error {
  const error = new Error("The query was cancelled");
  error.name = "AbortError";
  return error;
}

export type LiveQuerySlot =
  | { readonly kind: "normal" }
  | { readonly kind: "boundary"; readonly signature: string };

export interface LiveSchedulerOptions {
  now?: () => number;
  setTimer?: (run: () => void, ms: number) => unknown;
  clearTimer?: (timer: unknown) => void;
}

interface Entry {
  readonly placement: string;
  readonly run: (signal: AbortSignal) => Promise<unknown>;
  readonly notBefore: number;
  readonly resolve: (value: unknown) => void;
  readonly reject: (error: unknown) => void;
  readonly controller: AbortController;
}
interface Queue {
  normal: Entry | null;
  boundary: Map<string, Entry>;
}

export class LiveQueryScheduler {
  readonly #now: () => number;
  readonly #setTimer: (run: () => void, ms: number) => unknown;
  readonly #clearTimer: (timer: unknown) => void;
  /**
   * Placements in the order they first queued, kept until `cancel`; the round
   * robin follows it.
   */
  readonly #queues = new Map<string, Queue>();
  #active: Entry | null = null;
  #last: string | null = null;
  #workspaceBusy = false;
  #timer: unknown = null;
  #disposed = false;

  constructor(options: LiveSchedulerOptions = {}) {
    this.#now = options.now ?? Date.now;
    this.#setTimer = options.setTimer ?? ((run, ms) => setTimeout(run, ms));
    this.#clearTimer =
      options.clearTimer ??
      ((t) => clearTimeout(t as ReturnType<typeof setTimeout>));
  }

  /** Queue one physical query. Resolves or rejects with the query's outcome. */
  submit<T>(
    placement: string,
    slot: LiveQuerySlot,
    run: (signal: AbortSignal) => Promise<T>,
    options: { notBefore?: number; signal?: AbortSignal } = {},
  ): Promise<T> {
    if (this.#disposed || options.signal?.aborted)
      return Promise.reject(abortError());
    return new Promise<T>((resolve, reject) => {
      const signal = options.signal;
      const onAbort = () => this.#withdraw(entry);
      // Every way an entry retires settles its promise once (replaced,
      // cancelled, withdrawn, disposed or finished): drop the listener there,
      // so a signal reused across reads does not keep old entries alive.
      const detach = () => signal?.removeEventListener("abort", onAbort);
      const entry: Entry = {
        placement,
        run,
        notBefore: options.notBefore ?? -Infinity,
        resolve: (value) => {
          detach();
          resolve(value as T);
        },
        reject: (error) => {
          detach();
          reject(error);
        },
        controller: new AbortController(),
      };
      let queue = this.#queues.get(placement);
      if (!queue) {
        queue = { normal: null, boundary: new Map() };
        this.#queues.set(placement, queue);
      }
      if (slot.kind === "normal") {
        queue.normal?.reject(abortError());
        queue.normal = entry;
      } else {
        queue.boundary.get(slot.signature)?.reject(abortError());
        // Re-insert so a replaced signature keeps its arrival order fresh.
        queue.boundary.delete(slot.signature);
        queue.boundary.set(slot.signature, entry);
        // At most one boundary per pen waits (§2.3): the oldest goes first,
        // as a newer plan has moved past it.
        for (const [sig, old] of queue.boundary) {
          if (queue.boundary.size <= MAX_BOUNDARY_WAITING) break;
          queue.boundary.delete(sig);
          old.reject(abortError());
        }
      }
      signal?.addEventListener("abort", onAbort, { once: true });
      this.#pump();
    });
  }

  /** Retire a placement: drop its waiting entries and abort its running one. */
  cancel(placement: string): void {
    const queue = this.#queues.get(placement);
    if (queue) {
      queue.normal?.reject(abortError());
      for (const e of queue.boundary.values()) e.reject(abortError());
      this.#queues.delete(placement);
    }
    const active = this.#active;
    if (active?.placement === placement && !active.controller.signal.aborted) {
      active.controller.abort();
      active.reject(abortError());
    }
    this.#pump();
  }

  /** The caller's signal aborted: like `cancel`, for one entry. */
  #withdraw(entry: Entry): void {
    const queue = this.#queues.get(entry.placement);
    if (queue?.normal === entry) queue.normal = null;
    else if (queue)
      for (const [sig, e] of queue.boundary)
        if (e === entry) queue.boundary.delete(sig);
    if (this.#active === entry && !entry.controller.signal.aborted)
      entry.controller.abort();
    entry.reject(abortError());
    this.#pump();
  }

  /** A HistoryWorkspace query waits or runs: start nothing new meanwhile. */
  workspaceBusy(busy: boolean): void {
    this.#workspaceBusy = busy;
    this.#pump();
  }

  /** Queries the host holds for this scheduler now (0 or 1, aborted included). */
  get inFlight(): number {
    return this.#active ? 1 : 0;
  }

  /** Placements that have a queue (empty ones included, until `cancel`). */
  get placements(): number {
    return this.#queues.size;
  }

  /** Entries waiting, for all placements. */
  get waiting(): number {
    let n = 0;
    for (const q of this.#queues.values())
      n += (q.normal ? 1 : 0) + q.boundary.size;
    return n;
  }

  dispose(): void {
    this.#disposed = true;
    for (const placement of [...this.#queues.keys()]) this.cancel(placement);
    if (this.#active) this.cancel(this.#active.placement);
    if (this.#timer !== null) this.#clearTimer(this.#timer);
    this.#timer = null;
  }

  #pump(): void {
    if (this.#timer !== null) {
      this.#clearTimer(this.#timer);
      this.#timer = null;
    }
    if (this.#disposed || this.#active || this.#workspaceBusy) return;
    const now = this.#now();
    const order = [...this.#queues.keys()];
    const from = this.#last === null ? -1 : order.indexOf(this.#last);
    let earliest = Infinity;
    for (let i = 1; i <= order.length; i++) {
      const placement = order[(from + i + order.length) % order.length];
      const queue = this.#queues.get(placement)!;
      const pick = this.#ready(queue, now);
      if (pick) {
        this.#start(placement, queue, pick);
        return;
      }
      for (const e of [...queue.boundary.values(), queue.normal])
        if (e) earliest = Math.min(earliest, e.notBefore);
    }
    if (earliest < Infinity)
      this.#timer = this.#setTimer(
        () => {
          this.#timer = null;
          this.#pump();
        },
        Math.max(0, earliest - now),
      );
  }

  #ready(queue: Queue, now: number): Entry | null {
    for (const e of queue.boundary.values()) if (e.notBefore <= now) return e;
    return queue.normal && queue.normal.notBefore <= now ? queue.normal : null;
  }

  #start(placement: string, queue: Queue, entry: Entry): void {
    if (queue.normal === entry) queue.normal = null;
    else
      for (const [sig, e] of queue.boundary)
        if (e === entry) queue.boundary.delete(sig);
    // An empty queue stays (until `cancel`) so the turn order stays fixed.
    this.#last = placement;
    this.#active = entry;
    let p: Promise<unknown>;
    try {
      p = entry.run(entry.controller.signal);
    } catch (error) {
      p = Promise.reject(error);
    }
    const settle = () => {
      if (this.#active === entry) this.#active = null;
      this.#pump();
    };
    p.then(
      (value) => {
        // A cancelled entry already rejected; its late result is dropped.
        if (!entry.controller.signal.aborted) entry.resolve(value);
        settle();
      },
      (error) => {
        if (!entry.controller.signal.aborted) entry.reject(error);
        settle();
      },
    );
  }
}

/** §2.3: per placement, one refetch per 10 s and six per minute at most. */
export const REFETCH_MIN_INTERVAL_MS = 10_000;
export const REFETCH_WINDOW_MS = 60_000;
export const REFETCH_PER_WINDOW = 6;

/**
 * The refetch budget of the normal history reads (hole filling and waiting
 * for a commit, §3.3), keyed by `livePlacementKey` so a re-registration after
 * a Project change does not reset it.
 */
export class RefetchLimiter {
  readonly #times = new Map<string, number[]>();

  /** The earliest time the next refetch of `key` may start. */
  nextAt(key: string, now: number): number {
    const recent = this.#recent(key, now);
    if (recent.length === 0) return now;
    let at = recent[recent.length - 1] + REFETCH_MIN_INTERVAL_MS;
    if (recent.length >= REFETCH_PER_WINDOW)
      at = Math.max(
        at,
        recent[recent.length - REFETCH_PER_WINDOW] + REFETCH_WINDOW_MS,
      );
    return Math.max(now, at);
  }

  /** A refetch of `key` started at `now`. */
  record(key: string, now: number): void {
    this.#times.set(key, [...this.#recent(key, now), now]);
  }

  #recent(key: string, now: number): number[] {
    return (this.#times.get(key) ?? []).filter(
      (t) => t > now - REFETCH_WINDOW_MS,
    );
  }
}
