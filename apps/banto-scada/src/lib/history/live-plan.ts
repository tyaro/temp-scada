/**
 * What one trend placement may ask for (historian-live-trend §1.3・§1.4, L3):
 * the saved definition resolved exactly as HistoryWorkspace resolves it, then
 * each pen's live mapping from the applied context. A definition of another
 * namespace, or with a pen whose series the context lacks, asks for nothing —
 * neither history nor live — and the placement keeps the static card with the
 * reason (no partial drawing, like the workspace's rejection).
 */
import type { Project } from "../project";
import type { TrendDefinition } from "../trend-definitions";
import {
  historyPresetDefinition,
  type HistoryContext,
  type HistoryLiveMapping,
} from "./workspace-model";

export interface LivePlanPen {
  readonly seriesId: string;
  /** The segment recorded now, or why the pen is history only. */
  readonly live: HistoryLiveMapping | null;
  readonly liveUnavailable: "recorderStopped" | null;
}
export type LivePlan =
  | {
      readonly definition: TrendDefinition;
      readonly contextId: string;
      readonly pens: readonly LivePlanPen[];
      issue?: never;
    }
  | { readonly issue: string; definition?: never };

export function livePlan(
  project: Pick<Project, "trends">,
  context: HistoryContext,
  definitionId: string,
): LivePlan {
  const resolved = historyPresetDefinition(project, context, definitionId);
  if (!resolved.definition) return { issue: resolved.issue };
  const bySeries = new Map(context.series.map((row) => [row.seriesId, row]));
  const pens = resolved.definition.pens.map((pen): LivePlanPen => {
    // historyPresetDefinition checked every pen's series is in the context.
    const row = bySeries.get(pen.seriesId)!;
    return row.live
      ? { seriesId: pen.seriesId, live: row.live, liveUnavailable: null }
      : {
          seriesId: pen.seriesId,
          live: null,
          liveUnavailable: row.liveUnavailable,
        };
  });
  return {
    definition: resolved.definition,
    contextId: context.contextId,
    pens,
  };
}

/** Series of the plan that have a live mapping, in pen order, without repeats. */
export function liveSeriesIds(plan: LivePlan): string[] {
  if (!plan.definition) return [];
  return [
    ...new Set(plan.pens.filter((pen) => pen.live).map((pen) => pen.seriesId)),
  ];
}
