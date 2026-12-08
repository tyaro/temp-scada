/**
 * 選んで一括の画面の状態（screen-write-entry §6、#312 W4d）。表の行の選択と、
 * 確認の小窓の行ごとの表示（確認・送信中・結果）をここで決める。画面の部品
 * （TableBatchTargets・TableBatchDialog）は薄くする。行ごとの結果の正は host の
 * 答えの `rows` で、進み具合のイベントは答えが返るまでの途中の表示だけに使う。
 */
import {
  outcomeText,
  reasonText,
  writeReasonText,
  SENDING_TEXT,
  UNRECORDED_TEXT,
  type WriteResult,
} from "./operation";
import {
  tableRowEquipment,
  type BatchPlanRow,
  type BatchProgress,
  type BatchResult,
  type OperationWriteBatchRequest,
} from "./operation-batch";
import type { TableShape } from "./project";
import { tableCellBoxes, tableSelectableRows } from "./table";

/** 表の配置（画面直下の表）。 */
export interface TablePlacement {
  screenId: string;
  objectId: string;
}

/** 選択の鍵（画面と表の配置）。 */
export function tableSelectionKey(placement: TablePlacement): string {
  return `${placement.screenId}\u0000${placement.objectId}`;
}

/** 行の選択を切り替える（表の順に並べ、選べない行は持たない）。 */
export function toggleTableRow(
  shape: TableShape,
  selected: readonly number[],
  row: number,
): number[] {
  const selectable = tableSelectableRows(shape);
  if (selectable[row] !== true) return normalizeSelection(shape, selected);
  const next = selected.includes(row)
    ? selected.filter((item) => item !== row)
    : [...selected, row];
  return normalizeSelection(shape, next);
}

/** 選べる行すべて（全選択）。 */
export function allTableRows(shape: TableShape): number[] {
  return tableSelectableRows(shape).flatMap((ok, row) => (ok ? [row] : []));
}

/** 選べない行・重複を落とし、表の順に並べる。 */
export function normalizeSelection(
  shape: TableShape,
  selected: Iterable<number>,
): number[] {
  const selectable = tableSelectableRows(shape);
  return [...new Set(selected)]
    .filter((row) => selectable[row] === true)
    .sort((a, b) => a - b);
}

/** 確認の小窓の 1 行の状態。 */
export type BatchRowState =
  /** 確認の段（まだ送っていない）。書けない行は `blocked`。 */
  | { kind: "planned" }
  /** host がこの行を始めた（結果待ち）。 */
  | { kind: "sending" }
  /** 行の結果（進み具合か答え）。 */
  | { kind: "done"; result: WriteResult; final: boolean }
  /** 書けない行（要求に入れていない）。 */
  | { kind: "blocked" }
  /** 送っていない（host が行の前に全体を断った・IPC を呼ぶ前に止めた）。 */
  | { kind: "unsent" }
  /** IPC を呼んだが、この行の確かな答えが無い（送ったかもしれない）。 */
  | { kind: "unknown" };

export interface BatchRowView {
  row: number;
  code: string;
  name: string;
  /** 書くボタンの見出し（書けない行は null）。 */
  buttonLabel: string | null;
  /** 送る値（書けない行は null）。見出しは値を表すとは限らないので確認に出す。 */
  value: boolean | number | null;
  state: BatchRowState;
}

/** 確認の一覧から、確認の段の行の表示を作る。 */
export function plannedRows(rows: readonly BatchPlanRow[]): BatchRowView[] {
  return rows.map((row) => ({
    row: row.row,
    code: row.code,
    name: row.name,
    buttonLabel: row.buttonLabel,
    value: row.value,
    state: row.blocked ? { kind: "blocked" } : { kind: "planned" },
  }));
}

/**
 * 進み具合を表示に反映する。要求に無い行・行数の合わないもの（同じ webview の
 * 別の一括のもの）は捨て、答えで確定した行は変えない。
 */
export function applyBatchProgress(
  rows: readonly BatchRowView[],
  request: OperationWriteBatchRequest,
  progress: BatchProgress,
): BatchRowView[] {
  const expected = request.rows[progress.index];
  if (
    progress.total !== request.rows.length ||
    !expected ||
    expected.row !== progress.row
  )
    return [...rows];
  return rows.map((view) => {
    if (view.row !== progress.row) return view;
    if (view.state.kind === "done" && view.state.final) return view;
    if (view.state.kind === "blocked") return view;
    return {
      ...view,
      state: progress.result
        ? { kind: "done", result: progress.result, final: false }
        : { kind: "sending" },
    };
  });
}

/**
 * 答えで行ごとの結果を確定する（答えの `rows` が正）。要求に入れた行で答えに
 * 無い行は、全体を断った答え（`reason` あり: 行の前に断ったので送っていない）
 * なら「未送信」、それ以外は「不明」にする（送信中のまま残さない、#476
 * オーナー）。要求に入れていない行（書けない行）は変えない。
 */
export function applyBatchResult(
  rows: readonly BatchRowView[],
  request: OperationWriteBatchRequest,
  result: BatchResult,
): BatchRowView[] {
  const sent = new Set(request.rows.map((row) => row.row));
  const byRow = new Map(result.rows.map((row) => [row.row, row]));
  return rows.map((view) => {
    if (!sent.has(view.row)) return view;
    const answer = byRow.get(view.row);
    if (!answer)
      return {
        ...view,
        state: { kind: result.reason !== null ? "unsent" : "unknown" },
      };
    const { row: _row, ...write } = answer;
    return { ...view, state: { kind: "done", result: write, final: true } };
  });
}

/**
 * IPC を呼ぶ前に止めた（購読の準備の失敗）: 要求に入れた行はどれも送って
 * いない。書けない行は変えない。
 */
export function markBatchUnsent(
  rows: readonly BatchRowView[],
  request: OperationWriteBatchRequest,
): BatchRowView[] {
  const sent = new Set(request.rows.map((row) => row.row));
  return rows.map((view) =>
    sent.has(view.row) ? { ...view, state: { kind: "unsent" } } : view,
  );
}

/** 書く値の文。単発の確認と同じ「見出し（値）」（#476 レビュー）。 */
export function batchValueText(view: BatchRowView): string {
  if (view.buttonLabel === null || view.value === null) return "—";
  return `${view.buttonLabel}（${String(view.value)}）`;
}

/** 行の状態の文。 */
export function batchRowText(
  view: BatchRowView,
  blocked?: string,
  /** 書けない理由の全文（札の文、#315 T4b）。あればコードの文より優先。 */
  detail?: string,
): string {
  switch (view.state.kind) {
    case "planned":
      return "送る";
    case "blocked":
      if (detail) return `書けない: ${detail}`;
      return blocked ? `書けない: ${reasonText(blocked)}` : "書けない";
    case "sending":
      return SENDING_TEXT;
    case "unsent":
      return "送っていません";
    case "unknown":
      return "結果を受け取れませんでした。現在値を確かめてください";
    case "done": {
      const { result } = view.state;
      if (result.unrecorded) return UNRECORDED_TEXT;
      const head = outcomeText(result.outcome);
      // 札の中身・札を確かめられない元の理由も出す（#315 T2b）。
      const reason = result.outcome !== "ok" ? writeReasonText(result) : null;
      return reason ? `${head}: ${reason}` : head;
    }
  }
}

/** 行の結果の区分（色・印の切り替え用）。 */
export function batchRowTone(
  view: BatchRowView,
): "neutral" | "ok" | "warn" | "danger" {
  if (view.state.kind === "blocked" || view.state.kind === "unsent")
    return "warn";
  if (view.state.kind === "unknown") return "danger";
  if (view.state.kind !== "done") return "neutral";
  const { outcome, unrecorded } = view.state.result;
  if (unrecorded || outcome === "uncertain" || outcome === "failed")
    return "danger";
  return outcome === "ok" ? "ok" : "warn";
}

/** 進み具合の見出し（何行目を送っているか）。 */
export function batchProgressText(
  rows: readonly BatchRowView[],
  request: OperationWriteBatchRequest,
): string {
  const total = request.rows.length;
  const sent = new Set(request.rows.map((row) => row.row));
  const finished = rows.filter(
    (view) => sent.has(view.row) && view.state.kind === "done",
  ).length;
  const sending = rows.findIndex(
    (view) => sent.has(view.row) && view.state.kind === "sending",
  );
  if (sending >= 0) {
    const position =
      request.rows.findIndex((row) => row.row === rows[sending]!.row) + 1;
    return `${position} / ${total} 行目を送っています`;
  }
  return `${finished} / ${total} 行を終えました`;
}

/** 一括の答えの全体の文（全体を拒んだ・止めた・取り消した）。無ければ null。 */
export function batchSummaryText(
  rows: readonly BatchRowView[],
  result: BatchResult,
): string | null {
  if (result.reason === "batch_cancelled")
    return "取り消しました。どの行も送っていません";
  if (result.reason) return `送っていません: ${reasonText(result.reason)}`;
  if (result.stoppedAt !== null) {
    // stoppedAt は表の行の番号。見出しの行を含むので機器番号で示す。
    const at = rows.find((view) => view.row === result.stoppedAt);
    return `${at?.code || "途中の行"} で止めました。残りは送っていません`;
  }
  if (result.rows.some((row) => row.reason === "batch_cancelled"))
    return "取り消しました。送った行は取り消していません";
  return null;
}

/** 選択の列のチェックのセル（当たりはセル全体、箱は中央）。 */
export interface TableSelectBox {
  row: number;
  equipmentId: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** 選べる行の選択の列のセル（`select` が無ければ空）。 */
export function tableSelectBoxes(
  shape: TableShape,
  width: number,
  height: number,
): TableSelectBox[] {
  const column = shape.select?.column;
  if (column === undefined) return [];
  const selectable = tableSelectableRows(shape);
  return tableCellBoxes(shape, width, height).flatMap((box) =>
    box.column === column && selectable[box.row]
      ? [
          {
            row: box.row,
            equipmentId: tableRowEquipment(shape, box.row) ?? "",
            x: box.x,
            y: box.y,
            width: box.width,
            height: box.height,
          },
        ]
      : [],
  );
}
