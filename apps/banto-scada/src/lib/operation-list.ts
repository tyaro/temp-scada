/**
 * 画面に置く「操作履歴」の一覧の行。操作の記録（この端末）と札の履歴（scada-server）を、
 * 操作履歴の窓と同じ決まりで混ぜる。仕様: docs/design/graphics/event-list-part.md
 */
import { newEvents, type EventIdentity, type NewEvents } from "./event-reader";
import {
  operationHistoryLine,
  type OperationHistoryHost,
} from "./operation-history";
import type { Project } from "./project";
import {
  filterTagEvents,
  mergeHistory,
  TAG_HISTORY_LIMIT,
  tagHistoryLine,
  tagHistoryTruncated,
  type HistoryEntry,
  type TagHistoryHost,
} from "./tag-history";

/** 部品が持つ件数。 */
export const OPERATION_LIST_PAGE = 100;
/** 札の履歴を待つ時間。返らなければ、操作の行だけを出す。 */
export const TAG_READ_TIMEOUT_MS = 10_000;

export interface OperationListRead {
  /** 新しい順。 */
  readonly entries: readonly HistoryEntry[];
  /** 札の履歴を読めなかった誤り。読めたら null。 */
  readonly tagIssue: { readonly error: unknown } | null;
  /** 出している期間の中に、上限のため読んでいない古い札の行があり得る。 */
  readonly tagsTruncated: boolean;
}

/** 札の履歴は読めなくても操作の行を出す。操作の記録を読めなければ投げる。 */
export async function readOperationList(options: {
  history: OperationHistoryHost;
  tags: TagHistoryHost;
  project: Project;
}): Promise<OperationListRead> {
  const { project } = options;
  const { projectId } = project.manifest;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const tagRead = Promise.race([
    options.tags.history(TAG_HISTORY_LIMIT),
    new Promise<never>((_, reject) => {
      timer = setTimeout(
        () => reject(new Error("no response")),
        TAG_READ_TIMEOUT_MS,
      );
    }),
  ]).then(
    (events) => ({ events, tagIssue: null }),
    (error: unknown) => ({ events: [], tagIssue: { error } }),
  );
  try {
    const history = await options.history.history({
      limit: OPERATION_LIST_PAGE,
    });
    // host が別の Project を適用している。その行をこの画面の操作として出さない。
    if (history.projectId !== projectId) throw "project_changed";
    const { events, tagIssue } = await tagRead;
    const entries = mergeHistory(
      history.rows.map((row) => ({
        atMs: row.requestedAtMs,
        line: operationHistoryLine(row, project),
      })),
      history.nextBeforeSeq !== null,
      filterTagEvents(events, { projectId }).map((event) => ({
        atMs: event.atMs,
        line: tagHistoryLine(event, project),
      })),
    ).slice(0, OPERATION_LIST_PAGE);
    const oldestTag = Math.min(...events.map((event) => event.atMs));
    return {
      entries,
      tagIssue,
      tagsTruncated:
        tagHistoryTruncated(events) &&
        (entries.length < OPERATION_LIST_PAGE ||
          entries[entries.length - 1].atMs < oldestTag),
    };
  } finally {
    clearTimeout(timer);
  }
}

export const operationIdentity = (entry: HistoryEntry): EventIdentity => ({
  seq: entry.line.seq,
  atMs: entry.atMs,
  history: "",
  key: entry.kind,
});

/**
 * 新しい出来事の数。操作と札は別の通番と時計（端末と server）を持つので、並べて比べない。
 * 前の先頭より下に、見ていない行が入ったときも、件数を言わない。
 */
export function newOperationEvents(
  shown: readonly EventIdentity[],
  latest: readonly EventIdentity[],
  page: number,
): NewEvents {
  const fresh = newEvents(shown, latest, page);
  const head = shown[0];
  if (!head) return fresh;
  if (fresh.kind === "atLeast")
    return latest.every((row) => row.key === head.key)
      ? fresh
      : { kind: "unknown" };
  if (fresh.kind !== "count") return fresh;
  const id = (row: EventIdentity) => `${row.key}-${row.seq}`;
  const seen = new Set(shown.map(id));
  const oldest = shown[shown.length - 1].atMs;
  return latest
    .slice(fresh.count)
    .some((row) => row.atMs > oldest && !seen.has(id(row)))
    ? { kind: "unknown" }
    : fresh;
}
