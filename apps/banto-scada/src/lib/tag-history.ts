/**
 * 操作履歴の窓に並べる札の履歴の行（#315 T4c、
 * docs/design/runtime/equipment-tagout.md §6 の最後の行）。
 *
 * server の口 `tagout_history` は新しい順の `limit` 件だけを返し、期間・機器・
 * Project で絞れない。窓は照会のたびに上限（`TAG_HISTORY_LIMIT`）まで読み、
 * ここで適用中の Project・期間・機器で絞って、操作の行と時刻の新しい順に並べる。
 */
import type { Project } from "./project";
import { operationTimeText } from "./operation-faceplate";
import {
  asTagoutError,
  tagoutErrorText,
  tagUserText,
  type TagoutErrorCode,
  type TagTerminal,
  type TagUserSource,
} from "./tagout";
import {
  HISTORY_OUTCOMES,
  operationHistoryQuery,
  type OperationHistoryFilter,
  type OperationHistoryLine,
  type OperationHistoryQuery,
} from "./operation-history";

/** 1 回に読む札の履歴の件数（server の `MAX_TAG_HISTORY_ROWS`）。 */
export const TAG_HISTORY_LIMIT = 1000;

/** server の `TagEventKind`。`reconciled` は照合済みの記録（機器を持たない）。 */
export type TagEventKind = "placed" | "removed" | "refused" | "reconciled";

/** `tagout_history` の 1 行（Rust の `TagEvent`）。 */
export interface TagEvent {
  seq: number;
  kind: TagEventKind;
  tagId?: string;
  user: string;
  /** 利用者の区分。無ければ未ログインと読む（旧い版の相手）。 */
  userSource?: TagUserSource;
  userId?: string;
  phase: string;
  terminal: TagTerminal;
  atMs: number;
  projectId?: string;
  equipmentId?: string;
  equipmentCode?: string;
  /** 札の理由・外す理由・照合の注記。 */
  reason?: string;
  /** 掛け外しを拒んだ理由のコード。 */
  refusal?: TagoutErrorCode;
}

export interface TagHistoryHost {
  /** 新しい順に `limit` 件まで（誤りは `TagoutError` で投げる）。 */
  history(limit: number): Promise<TagEvent[]>;
}

/** 札の行の絞り込み。期間は両端を含む（操作の行の照会と同じ）。 */
export interface TagHistoryFilter {
  projectId: string;
  fromMs?: number;
  toMs?: number;
  equipmentId?: string;
}

/**
 * 札の行を絞る。適用中の Project の行だけを出し、機器で絞るときは機器の行
 * だけを出す。照合済みの記録は Project を持たないので、機器で絞らないとき
 * だけ出す。
 */
export function filterTagEvents(
  events: readonly TagEvent[],
  filter: TagHistoryFilter,
): TagEvent[] {
  return events.filter((event) => {
    if (filter.fromMs !== undefined && event.atMs < filter.fromMs) return false;
    if (filter.toMs !== undefined && event.atMs > filter.toMs) return false;
    if (event.kind === "reconciled") return filter.equipmentId === undefined;
    if (event.projectId !== filter.projectId) return false;
    return (
      filter.equipmentId === undefined ||
      event.equipmentId === filter.equipmentId
    );
  });
}

/** 窓の絞り込みの欄（操作の区分に「札」を足したもの）。 */
export interface HistoryFilter extends OperationHistoryFilter {
  /** 区分「札」を選んでいるか。 */
  tags: boolean;
}

/**
 * 絞り込みの欄から、操作の行の照会の条件と札の行の絞り込みを作る。操作の
 * 区分を 1 つも選ばなければ操作の行は読まない（`operation` が null）。札を
 * 選ばなければ札の行は読まない（`tags` が null）。どちらも無い・期間の誤りは
 * issue を返す。
 */
export function historyRequest(
  filter: HistoryFilter,
  projectId: string,
  beforeSeq: number | null = null,
):
  | { operation: OperationHistoryQuery | null; tags: TagHistoryFilter | null }
  | { issue: string } {
  if (!filter.outcomes.length && !filter.tags)
    return { issue: "区分を 1 つ以上選んでください。" };
  // 操作の区分が無いときも、期間の検査は同じ規則で行う。
  const built = operationHistoryQuery(
    filter.outcomes.length
      ? filter
      : { ...filter, outcomes: HISTORY_OUTCOMES.map(([outcome]) => outcome) },
    beforeSeq,
  );
  if ("issue" in built) return built;
  const { fromMs, toMs, equipmentId } = built.query;
  const tags: TagHistoryFilter = { projectId };
  if (fromMs !== undefined) tags.fromMs = fromMs;
  if (toMs !== undefined) tags.toMs = toMs;
  if (equipmentId !== undefined) tags.equipmentId = equipmentId;
  return {
    operation: filter.outcomes.length ? built.query : null,
    tags: filter.tags ? tags : null,
  };
}

/** 上限まで読んだか（それより古い行は読んでいない）。 */
export function tagHistoryTruncated(
  events: readonly TagEvent[],
  limit = TAG_HISTORY_LIMIT,
): boolean {
  return events.length >= limit;
}

export const TAG_HISTORY_TRUNCATED_TEXT = `これより古い札の履歴は出していません（scada-server から読むのは新しい ${TAG_HISTORY_LIMIT} 件までです）。`;

/**
 * 表示する行が無いときの文（#495 オーナー）。読めなかった履歴があるときは
 * 「該当なし」と断定しない（null。読めない理由は窓の上に出ている）。札の履歴が
 * 上限に達していたら、読み込んだ範囲に無いことだけを言う。
 */
export function historyEmptyText(state: {
  operationFailed: boolean;
  tagFailed: boolean;
  tagTruncated: boolean;
}): string | null {
  if (state.operationFailed || state.tagFailed) return null;
  if (state.tagTruncated)
    return `読み込んだ範囲（札の履歴は新しい ${TAG_HISTORY_LIMIT} 件）に該当する履歴はありません。`;
  return "該当する履歴はありません。";
}

/** 札の履歴を読めないときの文（操作の行は出したまま、窓に添える）。 */
export function tagHistoryIssueText(error: unknown): string {
  return `札の履歴を読めません（${tagoutErrorText(asTagoutError(error))}）`;
}

/** 拒んだ理由のコードの文。知らないコードはコードのまま出す。 */
export function tagRefusalText(code: TagoutErrorCode): string {
  switch (code) {
    case "already_tagged":
    case "tag_changed":
    case "record_failed":
    case "auth_unavailable":
    case "alarm_permission_denied":
    case "alarm_session_expired":
    case "unknown_equipment":
    case "project_changed":
    case "tag_unknown":
      return tagoutErrorText({ code, message: "" });
    case "invalid_request":
      return "要求の形が正しくありません";
    default:
      return `理由のコード ${code}`;
  }
}

/** 札の行の表示文。列は操作の行と同じ（区分の列に「札」を出す）。 */
export interface TagHistoryLine extends OperationHistoryLine {
  terminal: string;
}

/**
 * 札の行の表示文。機器の名称は適用中の Project から引き、当たらなければ
 * 機器番号（記録の、無ければ id）だけを出す。拒んだ行は、`tagId` を持つ
 * （外そうとした）か否かで掛ける・外すを分ける。
 */
export function tagHistoryLine(
  event: TagEvent,
  project: Project | undefined,
): TagHistoryLine {
  const equipment = event.equipmentId
    ? project?.equipment?.find((item) => item.id === event.equipmentId)
    : undefined;
  const code =
    event.equipmentCode ?? equipment?.code ?? event.equipmentId ?? "";
  const removing = event.tagId !== undefined;
  const [operation, outcome] = (() => {
    switch (event.kind) {
      case "placed":
        return ["札を掛ける", "札: 掛けました"];
      case "removed":
        return ["札を外す", "札: 外しました"];
      case "refused":
        return [
          removing ? "札を外す" : "札を掛ける",
          `札: ${removing ? "外すのを" : "掛けるのを"}拒みました`,
        ];
      case "reconciled":
        return ["札の照合", "札: 照合済みを記録しました"];
    }
  })();
  const note = (event.reason ?? "").replace(/\s*\r?\n\s*/g, " ");
  const reason =
    event.kind === "refused" && event.refusal
      ? [tagRefusalText(event.refusal), note].filter(Boolean).join("・")
      : note;
  return {
    seq: event.seq,
    time: operationTimeText(event.atMs),
    user: tagUserText(event.user, event.userSource),
    terminal: event.terminal.name,
    equipment: equipment?.name ? `${code} ${equipment.name}` : code,
    operation,
    value: "",
    outcome,
    reason,
    repeat: "",
    duration: "",
    auditId: "",
  };
}

/** 窓の 1 行（操作の行か札の行）。 */
export type HistoryEntry =
  | {
      kind: "operation";
      key: string;
      atMs: number;
      line: OperationHistoryLine;
    }
  | { kind: "tag"; key: string; atMs: number; line: TagHistoryLine };

/**
 * 操作の行と札の行を時刻の新しい順に並べる（同じ時刻は操作の行を先、
 * それぞれ新しい seq を先）。
 *
 * 操作の行は 500 行ずつ読む（`operationMore` が続きのあるとき true）。続きが
 * あるうちは、読んだ操作の行の最も古い時刻より古い札の行を出さない（続きを
 * 読むと、その間に操作の行が入るため）。札の行は照会のたびに 1 回読んだもの
 * をそのまま持つので、続きを読んでも重ならず、操作の行を読み終えるか、操作の
 * 区分を 1 つも選ばない（`operationAt` が null）ときは残りをすべて出す。
 */
export function mergeHistory(
  operations: readonly { atMs: number; line: OperationHistoryLine }[] | null,
  operationMore: boolean,
  tags: readonly { atMs: number; line: TagHistoryLine }[],
): HistoryEntry[] {
  const ops = operations ?? [];
  const oldest = ops.length
    ? Math.min(...ops.map((item) => item.atMs))
    : undefined;
  const cut = operations !== null && operationMore;
  const shownTags = cut
    ? oldest === undefined
      ? []
      : tags.filter((item) => item.atMs >= oldest)
    : tags;
  const entries: HistoryEntry[] = [
    ...ops.map(
      (item) =>
        ({
          kind: "operation",
          key: `op-${item.line.seq}`,
          atMs: item.atMs,
          line: item.line,
        }) as const,
    ),
    ...shownTags.map(
      (item) =>
        ({
          kind: "tag",
          key: `tag-${item.line.seq}`,
          atMs: item.atMs,
          line: item.line,
        }) as const,
    ),
  ];
  return entries.sort(
    (a, b) =>
      b.atMs - a.atMs ||
      (a.kind === b.kind
        ? b.line.seq - a.line.seq
        : a.kind === "operation"
          ? -1
          : 1),
  );
}
