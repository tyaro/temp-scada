/**
 * The always-on trend's demand (historian-live-trend §2.1・§2.2・§2.4, L3):
 * which visible placements run, and which series the one live subscription
 * carries. Pure state with an injected clock; the controller (L4/L5) feeds it
 * the placements that became visible or hidden and acts on what it reports.
 *
 * - **Placements**: at most `MAX_LIVE_PLACEMENTS` run. Later ones wait in
 *   arrival order (the caller passes placements that appear together already
 *   ordered: main screen → frame → embedded). A running placement is never
 *   evicted; when one hides, the first waiting one enters.
 * - **Series**: one subscription and one ring buffer per series, shared by the
 *   placements drawing it. At most `MAX_LIVE_SERIES` distinct series, in the
 *   order running placements demand them; the rest are "live limited" and draw
 *   history only. A subscribed series stays subscribed while demanded.
 * - **Grace**: a series nobody demands keeps its buffer for
 *   `LIVE_SERIES_GRACE_MS`, then moves to "releasing" until the controller
 *   confirms the host stopped delivering it (`released`). Both count toward
 *   the series limit.
 * - **Retire**: a new Project object or `contextId` retires everything: every
 *   placement goes (the controller aborts its requests), every series goes to
 *   releasing (its buffer belongs to the old context).
 */
import { liveRetainMs } from "@banto-industrial/trend";

export const MAX_LIVE_PLACEMENTS = 4;
export const MAX_LIVE_SERIES = 8;
export const LIVE_SERIES_GRACE_MS = 30_000;

/**
 * The key of a placement: its expanded path on the screen and the definition.
 * The refetch limits (§2.3) are kept per this key across retirements.
 */
export function livePlacementKey(path: string, definitionId: string): string {
  return JSON.stringify([path, definitionId]);
}
export function livePathOfKey(key: string): string {
  return (JSON.parse(key) as [string, string])[0];
}

/**
 * Where a placement is drawn (§2.1, L5): the operator view's main screen, its
 * header / footer frame, or an open Popup. The main screen keeps the bare
 * path (L4's keys).
 */
export type LiveRegion = "main" | "header" | "footer" | "popup";

/**
 * The expanded path of a placement: `[region:]screenId/objectId`, and
 * `/childId` for a placement inside an embedded screen (`screenView`). The
 * same screen in two regions (or the same child in two embeds) gets two keys.
 */
export function livePlacementPath(
  region: LiveRegion,
  screenId: string,
  objectId: string,
): string {
  return `${region === "main" ? "" : `${region}:`}${screenId}/${objectId}`;
}
export function liveEmbeddedPath(parent: string, childId: string): string {
  return `${parent}/${childId}`;
}

/**
 * The order of placements that appear together (§2.1: main → frame →
 * embedded, then Popups), so the first `MAX_LIVE_PLACEMENTS` go to the main
 * screen whatever order the components mount in.
 */
export function livePathRank(path: string): number {
  const embedded = path.split("/").length > 2;
  if (path.startsWith("popup:")) return embedded ? 4 : 3;
  if (embedded) return 2;
  return path.startsWith("header:") || path.startsWith("footer:") ? 1 : 0;
}

export interface LivePlacementDemand {
  readonly key: string;
  /** Series with a live mapping, in pen order (`liveSeriesIds`). */
  readonly seriesIds: readonly string[];
  readonly windowMs: number;
}

export type LiveSeriesState = "subscribed" | "grace" | "releasing";
export interface LiveSeriesEntry {
  readonly state: LiveSeriesState;
  /** Widest `liveRetainMs` of the placements drawing it (kept in grace). */
  readonly retainMs: number;
  /** When grace ends; null unless in grace. */
  readonly graceUntil: number | null;
}

export interface LiveDemandOptions {
  now?: () => number;
}

export class LiveDemand {
  readonly #now: () => number;
  /** Visible placements in arrival order. */
  readonly #placements = new Map<string, LivePlacementDemand>();
  readonly #active = new Set<string>();
  readonly #series = new Map<string, LiveSeriesEntry>();

  constructor(options: LiveDemandOptions = {}) {
    this.#now = options.now ?? Date.now;
  }

  /** Placements that became visible, in order. A known key updates in place. */
  show(demands: readonly LivePlacementDemand[]): void {
    for (const d of demands) this.#placements.set(d.key, d);
    this.#update();
  }

  /** A placement hid. Its requests retire; a waiting one may enter. */
  hide(key: string): void {
    this.#placements.delete(key);
    this.#active.delete(key);
    this.#update();
  }

  /** A new Project object or contextId: drop every placement and buffer. */
  retire(): void {
    this.#placements.clear();
    this.#active.clear();
    for (const [id, entry] of this.#series)
      this.#series.set(id, { ...entry, state: "releasing", graceUntil: null });
  }

  /** Move series whose grace ended to releasing. True if any moved. */
  tick(): boolean {
    const now = this.#now();
    let moved = false;
    for (const [id, entry] of this.#series)
      if (
        entry.state === "grace" &&
        entry.graceUntil !== null &&
        now >= entry.graceUntil
      ) {
        this.#series.set(id, {
          ...entry,
          state: "releasing",
          graceUntil: null,
        });
        moved = true;
      }
    return moved;
  }

  /** The host confirmed it no longer delivers these series. */
  released(seriesIds: readonly string[]): void {
    for (const id of seriesIds)
      if (this.#series.get(id)?.state === "releasing") this.#series.delete(id);
    this.#update();
  }

  placementState(key: string): "active" | "waiting" | undefined {
    if (this.#active.has(key)) return "active";
    return this.#placements.has(key) ? "waiting" : undefined;
  }

  activeKeys(): string[] {
    return [...this.#placements.keys()].filter((k) => this.#active.has(k));
  }

  waitingKeys(): string[] {
    return [...this.#placements.keys()].filter((k) => !this.#active.has(k));
  }

  series(): ReadonlyMap<string, LiveSeriesEntry> {
    return this.#series;
  }

  /** Series the subscription should carry now (subscribed and in grace). */
  subscribedSeriesIds(): string[] {
    return [...this.#series]
      .filter(([, e]) => e.state !== "releasing")
      .map(([id]) => id);
  }

  /** The placement's series over the series limit: history only. */
  liveLimited(key: string): string[] {
    if (!this.#active.has(key)) return [];
    const d = this.#placements.get(key);
    return (d?.seriesIds ?? []).filter(
      (id) => this.#series.get(id)?.state !== "subscribed",
    );
  }

  #update(): void {
    for (const key of this.#placements.keys()) {
      if (this.#active.size >= MAX_LIVE_PLACEMENTS) break;
      this.#active.add(key);
    }
    const demanded = new Map<string, number>();
    for (const key of this.activeKeys())
      for (const id of this.#placements.get(key)!.seriesIds) {
        const retain = liveRetainMs(this.#placements.get(key)!.windowMs);
        demanded.set(id, Math.max(demanded.get(id) ?? 0, retain));
      }
    const now = this.#now();
    for (const [id, entry] of this.#series) {
      const retain = demanded.get(id);
      if (entry.state === "releasing") continue;
      if (retain === undefined) {
        if (entry.state === "subscribed")
          this.#series.set(id, {
            ...entry,
            state: "grace",
            graceUntil: now + LIVE_SERIES_GRACE_MS,
          });
      } else {
        this.#series.set(id, {
          state: "subscribed",
          retainMs: retain,
          graceUntil: null,
        });
      }
    }
    for (const [id, retain] of demanded) {
      if (this.#series.has(id)) continue;
      if (this.#series.size >= MAX_LIVE_SERIES) continue;
      this.#series.set(id, {
        state: "subscribed",
        retainMs: retain,
        graceUntil: null,
      });
    }
  }
}
