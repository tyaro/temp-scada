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

/** `record` は行がどの記録のものか（操作は記録の id、札は照会先の server）。 */
export type OperationListEntry = HistoryEntry & { readonly record: string };

export interface OperationListRead {
  /** 新しい順。 */
  readonly entries: readonly OperationListEntry[];
  /** 操作の記録の最も新しい通番。無ければ null。 */
  readonly newestOperation: number | null;
  /** 札の履歴を読めなかった誤り。読めたら null。 */
  readonly tagIssue: { readonly error: unknown } | null;
  /** 出している期間の中に、上限のため読んでいない古い札の行があり得る。 */
  readonly tagsTruncated: boolean;
}

/** 札の履歴は読めなくても操作の行を出す。操作の記録を読めなければ投げる。 */
export async function readOperationList(options: {
  history: OperationHistoryHost;
  /** 札の履歴。無ければ操作の行だけを出す（ブラウザの運転端末）。 */
  tags?: {
    readonly host: TagHistoryHost;
    /** 札の照会先の server の印。分からなければ null。 */
    readonly server: () => Promise<string | null>;
  };
  project: Project;
}): Promise<OperationListRead> {
  const { project, tags } = options;
  const { projectId } = project.manifest;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const tagRead = Promise.race([
    (async () => {
      if (!tags) return { events: [], server: null };
      const server = await tags.server();
      const events = await tags.host.history(TAG_HISTORY_LIMIT);
      // 照会先が前後とも分かって同じときだけ採る。替わった・分からない（null）なら、
      // どの server の履歴か言えない。
      if (server === null || (await tags.server()) !== server)
        throw { code: "tag_unknown" };
      return { events, server };
    })(),
    new Promise<never>((_, reject) => {
      timer = setTimeout(
        () => reject(new Error("no response")),
        TAG_READ_TIMEOUT_MS,
      );
    }),
  ]).then(
    (read) => ({ ...read, tagIssue: null }),
    (error: unknown) => ({ events: [], server: null, tagIssue: { error } }),
  );
  try {
    const history = await options.history.history({
      limit: OPERATION_LIST_PAGE,
    });
    // host が別の Project を適用している。その行をこの画面の操作として出さない。
    if (history.projectId !== projectId) throw "project_changed";
    const { events, server, tagIssue } = await tagRead;
    const records = new Map(history.rows.map((row) => [row.seq, row.id]));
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
    )
      .slice(0, OPERATION_LIST_PAGE)
      .map((entry) => ({
        ...entry,
        record:
          (entry.kind === "tag" ? server : records.get(entry.line.seq)) ?? "",
      }));
    const oldestTag = Math.min(...events.map((event) => event.atMs));
    return {
      entries,
      newestOperation: history.rows[0]?.seq ?? null,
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

/**
 * 見始めたときの行（`held`）を、新しく読めたもので直す。中身（送信中 → 結果、まとめた回数）を
 * 新しくし、札の履歴を読めなくなったら札の行を外す（読めるようになっても戻さない）。
 * 記録が作り直された・照会先が替わったと分かれば null（同じ通番の別の行で上書きしない）。
 */
export function renewOperations(
  held: readonly OperationListEntry[],
  read: OperationListRead,
): readonly OperationListEntry[] | null {
  const now = new Map(read.entries.map((entry) => [entry.key, entry]));
  const tagRecord = read.entries.find(({ kind }) => kind === "tag")?.record;
  let changed = false;
  const renewed: OperationListEntry[] = [];
  for (const entry of held) {
    if (entry.kind === "tag") {
      if (read.tagIssue) {
        changed = true;
        continue;
      }
      if (tagRecord !== undefined && tagRecord !== entry.record) return null;
    } else if (
      read.newestOperation === null ||
      read.newestOperation < entry.line.seq
    )
      return null;
    const next = now.get(entry.key) ?? entry;
    if (next.record !== entry.record) return null;
    if (next !== entry) changed = true;
    renewed.push(next);
  }
  return changed ? renewed : held;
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
