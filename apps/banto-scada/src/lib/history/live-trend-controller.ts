/**
 * The always-on trend's controller (historian-live-trend §2.1–§2.4・§3.1–§3.5,
 * #359 L4b): one per webview (App / RuntimeShell). It ties the pure parts
 * together — demand (`LiveDemand`), the one live subscription (L4a), the per
 * series ring buffers (`liveTrackAppend`), the one query scheduler, the
 * history reads with their commit-watermark confirmation and the boundary
 * reads — and publishes one `LiveTrendView` per visible placement for
 * `TrendPainting` to draw (L4c). No Svelte runtime here; the `$state.raw`
 * wrapper is `live-trend-state.svelte.ts`.
 *
 * - **Context**: `setContext(project, context)` is fed by `createNativeHistory`.
 *   A new Project object, a new `contextId` or no context retires everything
 *   (placements re-plan against the new context, queries are aborted and the
 *   host gets `history_cancel`, the buffers of the old context go).
 * - **Subscription**: one for the series of `LiveDemand.subscribedSeriesIds()`;
 *   starts and stops run one at a time, and a later start replaces the earlier
 *   one at the host. Events of another `subscriptionId` or `contextId` are
 *   dropped. `contextChanged` of the current subscription and a `staleContext`
 *   start ask for the context again (`refreshContext`).
 * - **History**: after the subscription settled, one minmax read of
 *   `[now - windowMs, now)` on the scheduler's normal slot; holes before
 *   `liveFrom` (unconfirmed by the watermark, a break, a late first sample)
 *   re-read the whole window under the refetch budget. Boundary reads go
 *   through `createBoundaryLoader` → `fetchUntilConfirmed` (boundary slot per
 *   signature); a request leaving the plan aborts its signal, which withdraws
 *   the waiting retry from the scheduler.
 * - **Output**: recomputed every second and on live events (≤ 4/s), not while
 *   the window is hidden (the live buffers keep growing).
 */
import {
  boundaryPlan,
  createBoundaryLoader,
  hybridData,
  pruneBoundary,
  type BoundaryLoader,
  type BoundaryValues,
  type LivePen,
  type TrendData,
  type TrendSeries,
} from "@banto-industrial/trend";
import {
  parseHistoryContract,
  type HistoryQuery,
  type HistoryResult,
} from "../history-contract";
import type { Project } from "../project";
import type { TrendDefinition } from "../trend-definitions";
import {
  startLive,
  stopLive,
  listenLive,
  type LiveStartRequest,
  type LiveTrendEvent,
  type NativeListen,
} from "../../native/live-trend";
import type { NativeInvoke } from "../../native/history";
import { liveTrackAppend, liveTrackBreak, type LiveTrack } from "./live-buffer";
import {
  boundaryConfirmed,
  confirmedEnd,
  fetchUntilConfirmed,
  historyBins,
  liveAnchor,
  planRefill,
  replaceHistory,
  type HistoryWatermark,
} from "./live-confirm";
import { LiveDemand, MAX_LIVE_PLACEMENTS } from "./live-demand";
import { livePlan, liveSeriesIds, type LivePlan } from "./live-plan";
import { LiveQueryScheduler, RefetchLimiter } from "./live-scheduler";
import { ownHistoryJson } from "./owned-json";
import { sameHistoryQuery, type HistorySource } from "./presentation";
import {
  boolSteps,
  historyTrendPens,
  livePenId,
  type HistoryTrendPen,
} from "./trend-adapter";
import type { HistoryContext } from "./workspace-model";

/** §3.3: the view is rebuilt every second, and on live events ≤ 4 per second. */
export const LIVE_VIEW_INTERVAL_MS = 1000;
export const LIVE_VIEW_MIN_GAP_MS = 250;
/** Same cap as the workspace's reader (`presentation.ts`). */
const MAX_RESPONSE_BYTES = 8 * 1024 * 1024;

/** Events kept while a start waits for its reply (the pump starts first). */
const MAX_EARLY_EVENTS = 256;

export const LIVE_WAITING_REASON = `同時に表示できるトレンドは ${MAX_LIVE_PLACEMENTS} つまで`;

export interface LiveTrendControllerDeps {
  invoke: NativeInvoke;
  listen: NativeListen;
  /** `nativeHistorySource(invoke)`: an abort sends `history_cancel`. */
  source: HistorySource;
  /** `editorLiveStart` or `runtimeLiveStart`. */
  start: LiveStartRequest;
  /** Ask the host for the context again (`createNativeHistory().refresh`). */
  refreshContext: () => void;
  /** The context given to `setContext` (the tuning window reads it, #311 F6b). */
  onContext?: (context: HistoryContext | undefined) => void;
  /** A placement's view changed; `undefined` when it went. */
  onChange?: (key: string, view: LiveTrendView | undefined) => void;
  /** `document.hidden`; defaults to never hidden. */
  hidden?: () => boolean;
  now?: () => number;
  setTimer?: (run: () => void, ms: number) => unknown;
  clearTimer?: (timer: unknown) => void;
}

/** One visible placement (`key` is `livePlacementKey(path, definitionId)`). */
export interface LiveTrendShow {
  readonly key: string;
  readonly definitionId: string;
  /**
   * A definition made on the spot instead of the Project's saved one (the
   * tuning window's recorded pens, instrument-faceplate §5, #311 F6b). Its `id`
   * is `definitionId`; pass the same object while it does not change.
   */
  readonly definition?: TrendDefinition;
  /** Width of the drawing area in px (bins of the history read, §2.2). */
  readonly widthPx: number;
}

export type LiveTrendStatus =
  /** No context yet (pending, no applied plan, host offline). */
  | "noContext"
  /** The definition cannot run here (`livePlan` issue); nothing is drawn. */
  | "issue"
  /** Over `MAX_LIVE_PLACEMENTS`; the static card shows `reason`. */
  | "waiting"
  /** Running; `data` is null until history or live arrived. */
  | "running";

export type LivePenReason =
  /** The context has no live mapping: the recorder is stopped (§1.4). */
  | "recorderStopped"
  /** Over `MAX_LIVE_SERIES` (§2.2): history only. */
  | "liveLimited";

export interface LiveTrendPenView {
  /** `livePenId(seriesId, segmentId)`; the key of `data.series`. */
  readonly id: string;
  readonly seriesId: string;
  /** Null for a pen not known yet (no history, no live mapping). */
  readonly segmentId: string | null;
  readonly label: string;
  readonly unit: string | null;
  readonly color: string;
  readonly bool: boolean;
  /** This pen is the series' live segment and live is delivered for it. */
  readonly live: boolean;
  /** Why the series draws history only (set on each of its pens). */
  readonly liveReason: LivePenReason | null;
  /** The recording period is longer than the window (§2.2 legend note). */
  readonly longPeriod: boolean;
}

export interface LiveTrendView {
  readonly status: LiveTrendStatus;
  /** For `issue` / `waiting` (and `noContext`): what the card shows. */
  readonly reason?: string;
  /** `hybridData` output, bool pens already in steps (§3.4). */
  readonly data: TrendData | null;
  readonly pens: readonly LiveTrendPenView[];
  readonly windowMs: number;
  /** The definition's mode; `raw` gets the "drawn as ranges" note (§2.2). */
  readonly mode: "raw" | "minmax" | null;
  /** The last history read failed (not retried, §2.3). */
  readonly historyError?: string;
  /** The live start failed with this host code; history only. */
  readonly liveError?: string;
}

interface LiveEntry {
  segmentId: string;
  track: LiveTrack;
}

interface Placement {
  show: LiveTrendShow;
  readonly plan: Extract<LivePlan, { definition: unknown }>;
  readonly bins: number;
  readonly binMs: number;
  loader: BoundaryLoader | null;
  /** Initial read issued. */
  started: boolean;
  normalBusy: boolean;
  history: TrendData | null;
  historyRequest: { fromMs: number; toMs: number } | null;
  historyPens: HistoryTrendPen[];
  watermarks: Map<string, HistoryWatermark>;
  boundary: BoundaryValues;
  historyError?: string;
}

function seriesOfPen(penId: string): string {
  return (JSON.parse(penId) as [string, string])[0];
}
function segmentOfPen(penId: string): string {
  return (JSON.parse(penId) as [string, string])[1];
}

function sameDefinition(a: LiveTrendShow, b: LiveTrendShow): boolean {
  return a.definitionId === b.definitionId && a.definition === b.definition;
}

export class LiveTrendController {
  readonly #deps: LiveTrendControllerDeps;
  readonly #now: () => number;
  readonly #setTimer: (run: () => void, ms: number) => unknown;
  readonly #clearTimer: (timer: unknown) => void;
  readonly #hidden: () => boolean;
  readonly #demand: LiveDemand;
  readonly #scheduler: LiveQueryScheduler;
  readonly #limiter = new RefetchLimiter();

  #project: Project | undefined;
  #context: HistoryContext | undefined;
  /** Visible placements in arrival order (kept across context changes). */
  readonly #visible = new Map<string, LiveTrendShow>();
  /** Running placements (definition resolved and active in the demand). */
  readonly #placements = new Map<string, Placement>();
  readonly #views = new Map<string, LiveTrendView>();
  readonly #live = new Map<string, LiveEntry>();

  #subscriptionId: string | null = null;
  /** Context and series the current subscription carries (null: none/unknown). */
  #startedKey: string | null = null;
  /** A start that failed; not retried until the set or context changes. */
  #failedKey: string | null = null;
  #liveError: string | null = null;
  #syncing = false;
  /** A start is waiting for its reply; other subscriptions' events wait too. */
  #starting = false;
  #early: LiveTrendEvent[] = [];
  /** A subscription whose stop the host did not accept (may still deliver). */
  #unconfirmed: string | null = null;
  readonly #listening: Promise<void>;
  #unlisten: (() => void) | null = null;
  #ticker: unknown = null;
  #flushTimer: unknown = null;
  #lastFlush = -Infinity;
  #requestCount = 0;
  #disposed = false;

  constructor(deps: LiveTrendControllerDeps) {
    this.#deps = deps;
    this.#now = deps.now ?? Date.now;
    this.#setTimer = deps.setTimer ?? ((run, ms) => setTimeout(run, ms));
    this.#clearTimer =
      deps.clearTimer ??
      ((timer) => clearTimeout(timer as ReturnType<typeof setTimeout>));
    this.#hidden = deps.hidden ?? (() => false);
    this.#demand = new LiveDemand({ now: this.#now });
    this.#scheduler = new LiveQueryScheduler({
      now: this.#now,
      setTimer: this.#setTimer,
      clearTimer: this.#clearTimer,
    });
    this.#listening = listenLive(deps.listen, (event) =>
      this.#onEvent(event),
    ).then(
      (unlisten) => {
        if (this.#disposed) unlisten();
        else this.#unlisten = unlisten;
      },
      () => {
        /* no events: history only */
      },
    );
    this.#tick();
  }

  // ---------------------------------------------------------------- inputs

  /** The current Project and its context (`undefined` while pending/none). */
  setContext(
    project: Project | undefined,
    context: HistoryContext | undefined,
  ): void {
    if (this.#disposed) return;
    const changed =
      project !== this.#project ||
      context?.contextId !== this.#context?.contextId ||
      context?.historianNamespace !== this.#context?.historianNamespace ||
      (context === undefined) !== (this.#context === undefined);
    // A failed start is remembered across the `undefined` the refresh
    // publishes in between: it is keyed by context + series, so only a
    // really different context or series set (or a new Project) retries.
    if (project !== this.#project) this.#failedKey = null;
    this.#project = project;
    this.#context = context;
    this.#deps.onContext?.(context);
    if (changed) {
      this.#retireAll();
      this.#showAll([...this.#visible.values()]);
    }
    void this.#sync();
  }

  /** Placements that became visible, in order (main → frame → embedded). */
  show(placements: readonly LiveTrendShow[]): void {
    if (this.#disposed) return;
    const changed = placements.filter((p) => {
      const old = this.#visible.get(p.key);
      return !old || !sameDefinition(old, p) || old.widthPx !== p.widthPx;
    });
    // A placement newly shown (or showing another definition) is the explicit
    // retry of a failed start; a width change alone is not.
    if (
      changed.some((p) => {
        const old = this.#visible.get(p.key);
        return !old || !sameDefinition(old, p);
      })
    )
      this.#failedKey = null;
    const fresh: LiveTrendShow[] = [];
    for (const p of changed) {
      const old = this.#visible.get(p.key);
      this.#visible.set(p.key, p);
      // A width change keeps the demand admission (an active trend must not
      // fall behind a waiting one); only its history sizing is redone.
      if (old && sameDefinition(old, p) && this.#resize(p)) continue;
      if (old) this.#drop(p.key);
      fresh.push(p);
    }
    this.#showAll(fresh);
    void this.#sync();
  }

  /** A placement hid: its requests retire, a waiting one may enter. */
  hide(key: string): void {
    if (this.#disposed || !this.#visible.has(key)) return;
    this.#visible.delete(key);
    this.#drop(key);
    this.#publish(key, undefined);
    this.#enterWaiting();
    void this.#sync();
  }

  /**
   * One read outside the always-on placements (the tuning window's CSV export,
   * instrument-faceplate §5 F6d1). It waits in the same scheduler as the
   * placements under its own `placement` key (one normal slot: a new read
   * replaces a waiting one), so the HistoryWorkspace search still goes first
   * and the host holds at most one of these queries. `signal` withdraws it.
   */
  read(
    placement: string,
    query: HistoryQuery,
    signal: AbortSignal,
  ): Promise<HistoryResult> {
    return this.#scheduler.submit(
      placement,
      { kind: "normal" },
      (inner) => this.#run(query, inner),
      { signal },
    );
  }

  /**
   * The owner of `read`'s `placement` is gone (the tuning window closed): drop
   * its queue, waiting and running reads included. An emptied queue otherwise
   * stays in the scheduler's turn order until `cancel`.
   */
  retireRead(placement: string): void {
    this.#scheduler.cancel(placement);
  }

  /** Read-only diagnostics: placements with a queue in the scheduler. */
  get queuedPlacements(): number {
    return this.#scheduler.placements;
  }

  /** The HistoryWorkspace's own search waits or runs (§2.3). */
  workspaceBusy(busy: boolean): void {
    this.#scheduler.workspaceBusy(busy);
  }

  view(key: string): LiveTrendView | undefined {
    return this.#views.get(key);
  }

  /** The current subscription (for diagnostics and tests). */
  get subscriptionId(): string | null {
    return this.#subscriptionId;
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    if (this.#ticker !== null) this.#clearTimer(this.#ticker);
    if (this.#flushTimer !== null) this.#clearTimer(this.#flushTimer);
    for (const p of this.#placements.values()) p.loader?.dispose();
    this.#placements.clear();
    this.#scheduler.dispose();
    this.#unlisten?.();
    this.#unlisten = null;
    for (const id of [this.#subscriptionId, this.#unconfirmed])
      if (id !== null) void this.#stop(id);
    this.#subscriptionId = null;
    this.#unconfirmed = null;
    this.#live.clear();
  }

  // ------------------------------------------------------------ placements

  #showAll(list: readonly LiveTrendShow[]): void {
    const context = this.#context;
    const project = this.#project;
    const demands = [];
    for (const show of list) {
      if (!context || !project) {
        this.#publish(show.key, {
          status: "noContext",
          reason: "記録の接続先がありません",
          data: null,
          pens: [],
          windowMs: 0,
          mode: null,
        });
        continue;
      }
      const plan = livePlan(
        show.definition ? { trends: [show.definition] } : project,
        context,
        show.definitionId,
      );
      if (!plan.definition) {
        this.#publish(show.key, {
          status: "issue",
          reason: plan.issue,
          data: null,
          pens: [],
          windowMs: 0,
          mode: null,
        });
        continue;
      }
      const { definition } = plan;
      const bins = historyBins(
        show.widthPx,
        definition.maxPointsPerSeries,
        definition.pens.length,
      );
      this.#placements.set(show.key, {
        show,
        plan,
        bins,
        binMs: Math.max(1, Math.ceil(definition.windowMs / bins)),
        loader: null,
        started: false,
        normalBusy: false,
        history: null,
        historyRequest: null,
        historyPens: [],
        watermarks: new Map(),
        boundary: {},
      });
      demands.push({
        key: show.key,
        seriesIds: liveSeriesIds(plan),
        windowMs: definition.windowMs,
      });
    }
    if (demands.length) this.#demand.show(demands);
    this.#enterWaiting();
  }

  /** Re-size a registered placement in place; false when it is not one. */
  #resize(show: LiveTrendShow): boolean {
    const old = this.#placements.get(show.key);
    if (!old) return false;
    const { definition } = old.plan;
    const bins = historyBins(
      show.widthPx,
      definition.maxPointsPerSeries,
      definition.pens.length,
    );
    // The same effective bins: keep the history, reads and loader as they are.
    if (bins === old.bins) {
      old.show = show;
      return true;
    }
    old.loader?.dispose();
    this.#scheduler.cancel(show.key);
    this.#placements.set(show.key, {
      ...old,
      show,
      bins,
      binMs: Math.max(1, Math.ceil(definition.windowMs / bins)),
      loader: null,
      started: false,
      normalBusy: false,
      history: null,
      historyRequest: null,
      historyPens: [],
      watermarks: new Map(),
      boundary: {},
      historyError: undefined,
    });
    this.#enterWaiting();
    return true;
  }

  /** Publish waiting placements and give newly active ones their loader. */
  #enterWaiting(): void {
    for (const [key, p] of this.#placements) {
      const state = this.#demand.placementState(key);
      if (state === "active" && !p.loader)
        p.loader = createBoundaryLoader({
          fetch: (req) => this.#fetchBoundary(key, req),
          onResult: (values) => {
            if (this.#placements.get(key) !== p) return;
            p.boundary = { ...p.boundary, ...values };
            this.#recompute(key, p);
          },
          onError: () => {
            /* the boundary stays missing; the line breaks there (§3.3) */
          },
        });
      this.#recompute(key, p);
    }
  }

  /** Retire one placement: abort its reads, release its demand. */
  #drop(key: string): void {
    const p = this.#placements.get(key);
    if (p) {
      p.loader?.dispose();
      this.#placements.delete(key);
      this.#scheduler.cancel(key);
      this.#demand.hide(key);
    }
  }

  #retireAll(): void {
    for (const [key, p] of this.#placements) {
      p.loader?.dispose();
      this.#scheduler.cancel(key);
    }
    this.#placements.clear();
    this.#demand.retire();
    // The buffers belong to the old context.
    this.#live.clear();
  }

  // ---------------------------------------------------------- subscription

  #subscriptionKey(context: HistoryContext, seriesIds: string[]): string {
    return JSON.stringify([
      context.historianNamespace,
      context.contextId,
      [...seriesIds].sort(),
    ]);
  }

  #releasing(): string[] {
    return [...this.#demand.series()]
      .filter(([, e]) => e.state === "releasing")
      .map(([id]) => id);
  }

  /** `history_live_stop` accepted by the host (L4a review: a boolean). */
  async #stop(subscriptionId: string): Promise<boolean> {
    const accepted: unknown = await stopLive(this.#deps.invoke, subscriptionId);
    return accepted === true;
  }

  /**
   * Bring the host's subscription to the demand; one start/stop at a time.
   * Releasing series are released only when the host is known not to deliver
   * them (§2.4): a later start replaced the pump, or a stop was accepted.
   */
  async #sync(): Promise<void> {
    if (this.#syncing || this.#disposed) return;
    const context = this.#context;
    const project = this.#project;
    const desired = this.#demand.subscribedSeriesIds();
    const releasing = this.#releasing();
    const key = context ? this.#subscriptionKey(context, desired) : null;
    const settled =
      (key !== null && key === this.#startedKey) ||
      (key !== null && key === this.#failedKey) ||
      (desired.length === 0 && this.#subscriptionId === null);
    if (settled) {
      // Nothing at the host carries the releasing series.
      if (releasing.length && this.#unconfirmed === null) {
        this.#demand.released(releasing);
        return this.#sync();
      }
      this.#startReads();
      return;
    }
    this.#syncing = true;
    try {
      // Events of a new subscription may arrive before its start reply.
      await this.#listening;
      if (this.#disposed) return;
      const old = this.#subscriptionId;
      if (!context || desired.length === 0) {
        this.#subscriptionId = null;
        this.#startedKey = null;
        if (old !== null && !(await this.#stop(old))) this.#unconfirmed = old;
      } else {
        this.#starting = true;
        this.#early = [];
        const reply = await startLive(
          this.#deps.invoke,
          {
            contextId: context.contextId,
            historianNamespace: context.historianNamespace,
            seriesIds: desired,
          },
          { project, start: this.#deps.start },
        );
        this.#starting = false;
        const early = this.#early;
        this.#early = [];
        if (this.#disposed) {
          if (reply.subscriptionId) void this.#stop(reply.subscriptionId);
          return;
        }
        if (reply.subscriptionId !== undefined) {
          // The new start replaced every earlier pump at the host.
          this.#subscriptionId = reply.subscriptionId;
          this.#unconfirmed = null;
          this.#startedKey = key;
          this.#failedKey = null;
          this.#liveError = null;
          for (const event of early)
            if (event.subscriptionId === reply.subscriptionId)
              this.#onEvent(event);
        } else {
          this.#subscriptionId = null;
          this.#startedKey = null;
          this.#failedKey = key;
          this.#liveError = reply.error;
          if (old !== null && !(await this.#stop(old))) this.#unconfirmed = old;
          if (reply.error === "staleContext") this.#deps.refreshContext();
        }
      }
      if (this.#unconfirmed === null) this.#demand.released(releasing);
    } finally {
      this.#syncing = false;
      this.#starting = false;
    }
    if (!this.#disposed) {
      this.#recomputeAll();
      await this.#sync();
    }
  }

  /** A stop the host did not accept: ask again (from the 1 s tick). */
  async #retryStop(): Promise<void> {
    const id = this.#unconfirmed;
    if (id === null || this.#syncing || this.#disposed) return;
    this.#syncing = true;
    try {
      if (await this.#stop(id)) this.#unconfirmed = null;
    } finally {
      this.#syncing = false;
    }
    if (this.#unconfirmed === null) await this.#sync();
  }

  // ------------------------------------------------------------------ live

  #onEvent(event: LiveTrendEvent): void {
    if (this.#disposed) return;
    if (event.subscriptionId !== this.#subscriptionId) {
      // Possibly the subscription being started: kept until its reply.
      if (this.#starting && this.#early.length < MAX_EARLY_EVENTS)
        this.#early.push(event);
      return;
    }
    if (event.contextId !== this.#context?.contextId) return;
    switch (event.kind) {
      case "batch": {
        const series = this.#demand.series();
        for (const item of event.items) {
          const entry = series.get(item.seriesId);
          if (!entry || entry.state === "releasing") continue;
          let live = this.#live.get(item.seriesId);
          // A new segment breaks the old segment's line (§3.4).
          if (!live || live.segmentId !== item.segmentId) {
            live = { segmentId: item.segmentId, track: liveTrackBreak() };
            this.#live.set(item.seriesId, live);
          }
          live.track = liveTrackAppend(
            live.track,
            {
              tMs: item.tMs,
              value: item.value,
              sessionId: event.sessionId,
              sequence: event.sequence,
              firstSequence: event.firstSequence,
            },
            { retainMs: entry.retainMs },
          );
        }
        break;
      }
      case "break": {
        const all = event.reason === "session";
        for (const [id, live] of this.#live)
          if (all || event.seriesIds.includes(id))
            live.track = liveTrackBreak();
        break;
      }
      case "contextChanged": {
        // The host sends nothing more on this subscription.
        for (const live of this.#live.values()) live.track = liveTrackBreak();
        this.#subscriptionId = null;
        this.#startedKey = null;
        this.#deps.refreshContext();
        break;
      }
    }
    this.#scheduleFlush();
  }

  #scheduleFlush(): void {
    if (this.#flushTimer !== null || this.#disposed) return;
    const delay = Math.max(
      0,
      this.#lastFlush + LIVE_VIEW_MIN_GAP_MS - this.#now(),
    );
    this.#flushTimer = this.#setTimer(() => {
      this.#flushTimer = null;
      this.#recomputeAll();
    }, delay);
  }

  #tick(): void {
    if (this.#disposed) return;
    void this.#retryStop();
    if (this.#demand.tick()) {
      for (const id of this.#releasing()) this.#live.delete(id);
      void this.#sync();
    }
    this.#recomputeAll();
    this.#ticker = this.#setTimer(() => this.#tick(), LIVE_VIEW_INTERVAL_MS);
  }

  // --------------------------------------------------------------- history

  /** Initial reads, once the subscription settled (subscribe first, §3.3). */
  #startReads(): void {
    for (const [key, p] of this.#placements) {
      if (p.started || this.#demand.placementState(key) !== "active") continue;
      p.started = true;
      this.#readHistory(key, p, false);
    }
  }

  #query(seriesIds: string[], fromMs: number, toMs: number, points: number) {
    return parseHistoryContract({
      version: 1,
      kind: "query",
      requestId: `live-trend-${++this.#requestCount}`,
      seriesIds,
      fromMs,
      toMs,
      mode: "minmax",
      maxPointsPerSeries: points,
    }) as HistoryQuery;
  }

  async #run(query: HistoryQuery, signal: AbortSignal): Promise<HistoryResult> {
    const reply = await this.#deps.source.query(query, { signal });
    const parsed = parseHistoryContract(
      ownHistoryJson(reply, MAX_RESPONSE_BYTES),
    );
    if (parsed.kind !== "result" || !sameHistoryQuery(query, parsed.query))
      throw Error("History response does not match the query");
    if (parsed.status === "unavailable") throw Error("History unavailable");
    return parsed;
  }

  /** The window read on the normal slot (initial, or a refill §3.3). */
  #readHistory(key: string, p: Placement, refill: boolean, notBefore?: number) {
    p.normalBusy = true;
    const { definition } = p.plan;
    const seriesIds = definition.pens.map((pen) => pen.seriesId);
    let request = { fromMs: 0, toMs: 0 };
    this.#scheduler
      .submit(
        key,
        { kind: "normal" },
        (signal) => {
          const now = this.#now();
          if (refill) this.#limiter.record(key, now);
          // The window as of when the read really starts.
          const toMs = Math.floor(now);
          request = { fromMs: toMs - definition.windowMs, toMs };
          return this.#run(
            this.#query(seriesIds, request.fromMs, toMs, p.bins),
            signal,
          );
        },
        { notBefore },
      )
      .then(
        (result) => {
          if (this.#placements.get(key) !== p) return;
          p.normalBusy = false;
          p.historyError = undefined;
          p.historyPens = historyTrendPens(result, {
            keyBySegment: true,
            boolSteps: false,
          });
          const series: Record<string, TrendSeries> = {};
          for (const pen of p.historyPens) series[pen.id] = pen.series;
          p.history = {
            range: { startMs: request.fromMs, endMs: request.toMs },
            series,
          };
          p.historyRequest = request;
          p.watermarks = new Map(
            result.series.map((row) => [row.seriesId, row.watermark]),
          );
          const sources = this.#sources(key, p);
          p.boundary = replaceHistory(p.boundary, sources);
          this.#recompute(key, p);
        },
        (error: unknown) => {
          if (this.#placements.get(key) !== p) return;
          p.normalBusy = false;
          // Not retried (§2.3); a new show or context reads again.
          p.historyError =
            error instanceof Error && error.name === "AbortError"
              ? undefined
              : "履歴を読めませんでした";
          this.#recompute(key, p);
        },
      );
  }

  #fetchBoundary(
    key: string,
    req: {
      range: { startMs: number; endMs: number };
      penIds: readonly string[];
      signal: AbortSignal;
    },
  ): Promise<Record<string, TrendSeries>> {
    const seriesIds = [...new Set(req.penIds.map(seriesOfPen))];
    const signature = JSON.stringify([
      req.range.startMs,
      req.range.endMs,
      [...req.penIds].sort(),
    ]);
    return fetchUntilConfirmed({
      scheduler: this.#scheduler,
      placement: key,
      signature,
      signal: req.signal,
      now: this.#now,
      run: (signal) =>
        this.#run(
          this.#query(seriesIds, req.range.startMs, req.range.endMs, 1),
          signal,
        ),
      confirmed: (result) =>
        req.penIds.every((penId) => {
          const seriesId = seriesOfPen(penId);
          const live = this.#live.get(seriesId);
          const anchor =
            live && live.segmentId === segmentOfPen(penId)
              ? liveAnchor(live.track)
              : null;
          const row = result.series.find((s) => s.seriesId === seriesId);
          return (
            anchor !== null &&
            row !== undefined &&
            boundaryConfirmed(req.range, row.watermark, anchor)
          );
        }),
    }).then((result) => {
      const wanted = new Set(req.penIds);
      const out: Record<string, TrendSeries> = {};
      for (const pen of historyTrendPens(result, {
        keyBySegment: true,
        boolSteps: false,
      }))
        if (wanted.has(pen.id)) out[pen.id] = pen.series;
      return out;
    });
  }

  // ---------------------------------------------------------------- output

  /** Series whose live buffer this placement draws. */
  #liveSeries(key: string, p: Placement): Set<string> {
    const limited = new Set(this.#demand.liveLimited(key));
    const series = this.#demand.series();
    const out = new Set<string>();
    for (const pen of p.plan.pens) {
      const entry = series.get(pen.seriesId);
      if (
        pen.live &&
        !limited.has(pen.seriesId) &&
        entry !== undefined &&
        entry.state !== "releasing"
      )
        out.add(pen.seriesId);
    }
    return out;
  }

  #penViews(key: string, p: Placement): LiveTrendPenView[] {
    const { definition } = p.plan;
    const labels = new Map(
      this.#context?.series.map((row) => [row.seriesId, row.label]) ?? [],
    );
    const limited = new Set(this.#demand.liveLimited(key));
    const liveSeries = this.#liveSeries(key, p);
    const out: LiveTrendPenView[] = [];
    definition.pens.forEach((pen, index) => {
      const planPen = p.plan.pens[index];
      const label = pen.label ?? labels.get(pen.seriesId) ?? pen.seriesId;
      const liveReason: LivePenReason | null =
        planPen.liveUnavailable ??
        (limited.has(pen.seriesId) ? "liveLimited" : null);
      const longPeriod =
        planPen.live !== null && planPen.live.periodMs > definition.windowMs;
      const liveSegment = liveSeries.has(pen.seriesId)
        ? (this.#live.get(pen.seriesId)?.segmentId ??
          planPen.live?.segmentId ??
          null)
        : null;
      const base = {
        seriesId: pen.seriesId,
        label,
        color: pen.color,
        liveReason,
        longPeriod,
      };
      let any = false;
      for (const h of p.historyPens) {
        if (h.seriesId !== pen.seriesId) continue;
        const segmentId = segmentOfPen(h.id);
        out.push({
          ...base,
          id: h.id,
          segmentId,
          unit: h.unit,
          bool: h.bool,
          live: segmentId === liveSegment,
        });
        any = true;
      }
      if (
        liveSegment !== null &&
        !out.some((v) => v.id === livePenId(pen.seriesId, liveSegment))
      ) {
        // The segment recorded now is not in the history yet (§3.4).
        out.push({
          ...base,
          id: livePenId(pen.seriesId, liveSegment),
          segmentId: liveSegment,
          unit: planPen.live?.unit ?? null,
          bool: planPen.live?.valueType === "bool",
          live: true,
        });
        any = true;
      }
      if (!any)
        out.push({
          ...base,
          id: livePenId(pen.seriesId, ""),
          segmentId: null,
          unit: planPen.live?.unit ?? null,
          bool: planPen.live?.valueType === "bool",
          live: false,
        });
    });
    return out;
  }

  #sources(key: string, p: Placement) {
    const pens = this.#penViews(key, p);
    const live: Record<string, LivePen> = {};
    const sampleIntervalMs: Record<string, number> = {};
    for (const pen of pens) {
      if (!pen.live) continue;
      const entry = this.#live.get(pen.seriesId);
      if (entry && entry.segmentId === pen.segmentId)
        live[pen.id] = entry.track.pen;
      const mapping = p.plan.pens.find(
        (row) => row.seriesId === pen.seriesId,
      )?.live;
      if (mapping) sampleIntervalMs[pen.id] = mapping.periodMs;
    }
    return {
      pens,
      history: p.history,
      live,
      penIds: pens.filter((pen) => pen.segmentId !== null).map((pen) => pen.id),
      sampleIntervalMs,
    };
  }

  #recomputeAll(): void {
    this.#lastFlush = this.#now();
    for (const [key, p] of this.#placements) this.#recompute(key, p);
  }

  #recompute(key: string, p: Placement): void {
    if (this.#disposed || this.#hidden()) return;
    const { definition } = p.plan;
    if (this.#demand.placementState(key) !== "active") {
      this.#publish(key, {
        status: "waiting",
        reason: LIVE_WAITING_REASON,
        data: null,
        pens: [],
        windowMs: definition.windowMs,
        mode: definition.mode,
      });
      return;
    }
    const sources = this.#sources(key, p);
    p.boundary = pruneBoundary(p.boundary, sources);
    p.loader?.request(boundaryPlan(sources, p.boundary));
    this.#planRefill(key, p);
    const data = hybridData({
      history: sources.history,
      live: sources.live,
      penIds: sources.penIds,
      binMs: p.binMs,
      boundary: p.boundary,
      sampleIntervalMs: sources.sampleIntervalMs,
      nowMs: this.#now(),
    });
    const boolPens = new Set(
      sources.pens.filter((pen) => pen.bool).map((pen) => pen.id),
    );
    this.#publish(key, {
      status: "running",
      data: data && boolPens.size ? stepBools(data, boolPens) : data,
      pens: sources.pens,
      windowMs: definition.windowMs,
      mode: definition.mode,
      ...(p.historyError ? { historyError: p.historyError } : {}),
      ...(this.#liveError ? { liveError: this.#liveError } : {}),
    });
  }

  /** §3.3 hole filling: re-read the whole window when a hole is before liveFrom. */
  #planRefill(key: string, p: Placement): void {
    // A failed read is not retried (§2.3): no refill until shown again or the
    // context changes (both make a new placement).
    if (p.normalBusy || !p.historyRequest || p.historyError) return;
    const request = p.historyRequest;
    const pens = [];
    for (const seriesId of this.#liveSeries(key, p)) {
      const live = this.#live.get(seriesId);
      const anchor = live ? liveAnchor(live.track) : null;
      if (!anchor) continue;
      pens.push({
        anchor,
        confirmedEndMs: confirmedEnd(
          request,
          p.watermarks.get(seriesId) ?? null,
          anchor,
        ),
      });
    }
    const refill = planRefill({
      key,
      nowMs: this.#now(),
      windowMs: p.plan.definition.windowMs,
      pens,
      limiter: this.#limiter,
    });
    if (refill) this.#readHistory(key, p, true, refill.notBefore);
  }

  #publish(key: string, view: LiveTrendView | undefined): void {
    if (view === undefined) {
      if (!this.#views.delete(key)) return;
    } else this.#views.set(key, view);
    this.#deps.onChange?.(key, view);
  }
}

/** §3.4: steps for bool pens, on the `hybridData` output only. */
function stepBools(data: TrendData, pens: ReadonlySet<string>): TrendData {
  const series: Record<string, TrendSeries | undefined> = { ...data.series };
  for (const id of pens) {
    const s = series[id];
    if (!s) continue;
    const bins = [];
    for (let i = 0; i < s.bins.length; i++) {
      const bin = s.bins[i];
      if (bin.min === null && bin.max === null) {
        bins.push(bin);
        continue;
      }
      const next = s.bins[i + 1]?.tMs ?? data.range.endMs;
      const end = Math.min(bin.tMs + s.binMs, next);
      bins.push(...boolSteps(bin.tMs, end, { min: bin.min, max: bin.max }));
    }
    series[id] = { ...s, bins };
  }
  return { ...data, series };
}
