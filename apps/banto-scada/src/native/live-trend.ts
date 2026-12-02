import type { Project } from "../lib/project";
import type { NativeInvoke } from "./history";

/**
 * Issue #359 L4a: the screen side of the always-on trend's live feed. The host
 * (`crates/scada-host/src/live_trend.rs`) emits `scada:live-trend` events for
 * one subscription per webview; this module starts/stops it and validates the
 * event payloads. Tauri APIs are passed in, as in `history.ts`.
 */
export const LIVE_TREND_EVENT = "scada:live-trend";

export interface LiveTrendRequest {
  contextId: string;
  historianNamespace: string;
  seriesIds: string[];
}

export interface LiveTrendItem {
  seriesId: string;
  segmentId: string;
  tMs: number;
  value: number | null;
}

export type LiveBreakReason = "overflow" | "clockEpoch" | "session";

export type LiveTrendEvent =
  | {
      kind: "batch";
      subscriptionId: string;
      contextId: string;
      sessionId: string;
      sequence: number;
      firstSequence: number;
      items: LiveTrendItem[];
    }
  | {
      kind: "break";
      subscriptionId: string;
      contextId: string;
      seriesIds: string[];
      reason: LiveBreakReason;
    }
  | { kind: "contextChanged"; subscriptionId: string; contextId: string };

const REASONS: readonly string[] = ["overflow", "clockEpoch", "session"];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

const isText = (value: unknown): value is string =>
  typeof value === "string" && value.length > 0;
const isCount = (value: unknown): value is number =>
  typeof value === "number" && Number.isSafeInteger(value) && value >= 0;

function parseItem(value: unknown): LiveTrendItem | null {
  if (!isRecord(value)) return null;
  const { seriesId, segmentId, tMs, value: v } = value;
  if (!isText(seriesId) || !isText(segmentId)) return null;
  if (typeof tMs !== "number" || !Number.isSafeInteger(tMs)) return null;
  if (v !== null && (typeof v !== "number" || !Number.isFinite(v))) return null;
  return { seriesId, segmentId, tMs, value: v };
}

/** Validates one event payload; `null` for anything malformed (never throws). */
export function parseLiveTrendEvent(payload: unknown): LiveTrendEvent | null {
  if (!isRecord(payload)) return null;
  const { kind, subscriptionId, contextId } = payload;
  if (!isText(subscriptionId) || !isText(contextId)) return null;
  switch (kind) {
    case "batch": {
      const { sessionId, sequence, firstSequence, items } = payload;
      if (!isText(sessionId) || !isCount(sequence) || !isCount(firstSequence))
        return null;
      if (firstSequence > sequence || !Array.isArray(items)) return null;
      const parsed: LiveTrendItem[] = [];
      for (const item of items) {
        const one = parseItem(item);
        if (!one) return null;
        parsed.push(one);
      }
      return {
        kind,
        subscriptionId,
        contextId,
        sessionId,
        sequence,
        firstSequence,
        items: parsed,
      };
    }
    case "break": {
      const { seriesIds, reason } = payload;
      if (!Array.isArray(seriesIds) || !seriesIds.every(isText)) return null;
      if (typeof reason !== "string" || !REASONS.includes(reason)) return null;
      return {
        kind,
        subscriptionId,
        contextId,
        seriesIds: [...seriesIds],
        reason: reason as LiveBreakReason,
      };
    }
    case "contextChanged":
      return { kind, subscriptionId, contextId };
    default:
      return null;
  }
}

/** How a subscription is started: Editor sends the Project it shows, Runtime
 * none (the host uses its startup Project). */
export type LiveStartRequest = (
  project: Project | undefined,
  request: LiveTrendRequest,
) => [command: string, args: Record<string, unknown>];

export const editorLiveStart: LiveStartRequest = (project, request) => [
  "history_live_start",
  { projectJson: JSON.stringify(project), request },
];

export const runtimeLiveStart: LiveStartRequest = (_project, request) => [
  "runtime_history_live_start",
  { request },
];

export type NativeListen = <T>(
  event: string,
  handler: (event: { payload: T }) => void,
) => Promise<() => void>;

/** Why a start failed: the host's error code (`staleContext`: read the context
 * again; `noContext`, `invalidRequest`, why the recording DB is unavailable,
 * ...), or `failed` for anything that is not a code (a rejected IPC, a
 * malformed reply). */
export type LiveStartResult =
  | { readonly subscriptionId: string; error?: never }
  | { readonly error: string; subscriptionId?: never };

/** Starts (replacing any earlier one) a subscription. */
export async function startLive(
  invoke: NativeInvoke,
  request: LiveTrendRequest,
  options: { project?: Project; start?: LiveStartRequest } = {},
): Promise<LiveStartResult> {
  const [command, args] = (options.start ?? editorLiveStart)(
    options.project,
    request,
  );
  try {
    const reply = await invoke<unknown>(command, args);
    return isRecord(reply) && isText(reply.subscriptionId)
      ? { subscriptionId: reply.subscriptionId }
      : { error: "failed" };
  } catch (error) {
    return { error: isText(error) ? error : "failed" };
  }
}

/** Stops a subscription. True only when the host accepted the stop; false
 * when the IPC failed, which is no proof the delivery ended (§2.4: keep
 * counting the series until a stop is confirmed or a later start replaced
 * the subscription). */
export async function stopLive(
  invoke: NativeInvoke,
  subscriptionId: string,
): Promise<boolean> {
  try {
    await invoke("history_live_stop", { subscriptionId });
    return true;
  } catch {
    return false;
  }
}

/** Listens to `scada:live-trend`; malformed payloads are dropped. Returns the
 * unlisten function. */
export function listenLive(
  listen: NativeListen,
  onEvent: (event: LiveTrendEvent) => void,
): Promise<() => void> {
  return listen<unknown>(LIVE_TREND_EVENT, ({ payload }) => {
    const event = parseLiveTrendEvent(payload);
    if (event) onEvent(event);
  });
}
