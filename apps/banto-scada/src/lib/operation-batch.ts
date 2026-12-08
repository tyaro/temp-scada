/**
 * 選んで一括（screen-write-entry §6、#312 W4c）の要求の組み立てと host の呼び出し。
 * 画面直下の表の選んだ行と一括のボタン（`actions`）から、確認に出す一覧（行ごとの
 * 機器・slot・書く値）と host の `operation_write_batch` の要求を作る。書けるかの
 * 正は host が毎回決める（行ごとの検査・記録・止める条件）。
 */
import { slotReadType } from "./equipment";
import type { HubBinding, WriteResult } from "./operation";
import type { Project, TableAction, TableShape } from "./project";
import { tableSelectableRows } from "./table";

/** 1 回の一括の行の上限（host `MAX_BATCH_ROWS`）。 */
export const MAX_BATCH_ROWS = 50;
/** 進み具合のイベント（src-tauri `operation_batch::BATCH_PROGRESS_EVENT`）。 */
export const BATCH_PROGRESS_EVENT = "scada:operation-batch-progress";

/** host の `BatchRowRequest`: 確認に出した行の機器・slot・書く値。 */
export interface BatchRowRequest {
  row: number;
  equipmentId: string;
  slotName: string;
  expectedValue: boolean | number;
}
/** host の `OperationWriteBatchRequest`（camelCase、未知の項目は拒まれる）。 */
export interface OperationWriteBatchRequest {
  projectId: string;
  projectDigest: string;
  screenId: string;
  /** 画面直下の表の配置。 */
  objectId: string;
  /** 表の `actions` の番号。 */
  actionIndex: number;
  /** 書く順（表の行の順）。1〜50 行、同じ行を 2 度持たない。 */
  rows: BatchRowRequest[];
  /** 確認を開いたときの読取りの Hub（§7.1 の 7）。全行に同じ組を使う。模擬では無い。 */
  hub?: HubBinding;
}
/** host の `BatchRowResult`（行の番号と `WriteResult`）。 */
export type BatchRowResult = WriteResult & { row: number };
/** host の `BatchResult`。`reason` は行の前に全体を拒んだとき。 */
export interface BatchResult {
  reason: string | null;
  /** 結果か変化で一括を止めた行。 */
  stoppedAt: number | null;
  rows: BatchRowResult[];
}
/** host の `BatchProgress`。行を始めるとき `result` は null、終えたとき行の結果。 */
export interface BatchProgress {
  index: number;
  total: number;
  row: number;
  result: WriteResult | null;
}

/** 確認の一覧の 1 行。書けない行は `blocked` に理由のコード（`reasonText` の語）。 */
export interface BatchPlanRow {
  row: number;
  equipmentId: string;
  /** 機器番号と名称（機器が無いときは空）。 */
  code: string;
  name: string;
  /** 書くボタンの見出しと値。書けない行は null。 */
  buttonLabel: string | null;
  value: boolean | number | null;
  blocked:
    | "unknown_equipment"
    | "unknown_slot"
    | "no_write_def"
    | "invalid_button"
    /** 札の機器（札を確かめられない行を含む。画面の写しで外す、#315 T4b）。 */
    | "tagged_out"
    | null;
}
export type BatchPlan =
  | {
      ok: true;
      action: TableAction;
      /** 選んだ行（表の順）。書けない行も含む。 */
      rows: BatchPlanRow[];
      /** 書ける行の要求。書ける行が無ければ null（「実行」を押せない）。 */
      request: OperationWriteBatchRequest | null;
    }
  | {
      ok: false;
      /** 表・action が無い（`invalid_request`）か、選んだ行が 0 か 50 を超える。 */
      reason: "invalid_request" | "no_rows" | "too_many_rows";
    };

/** 表の行の機器（その行の最初の `equipmentSlot` のセル。host `table_row_equipment`）。 */
export function tableRowEquipment(
  shape: TableShape,
  row: number,
): string | undefined {
  return shape.cells[row]?.find((cell) => cell.equipmentSlot)?.equipmentSlot
    ?.equipmentId;
}

/** 表の配置（`select` を持つ画面直下の表）。無ければ undefined。 */
export function batchTable(
  project: Project,
  screenId: string,
  objectId: string,
): TableShape | undefined {
  const shape = project.screens
    .find((screen) => screen.id === screenId)
    ?.objects.find((object) => object.id === objectId)?.shape;
  return shape?.type === "table" && shape.select ? shape : undefined;
}

/** 行の機器に action が書く値（種別の slot・`write.buttons` の解決）。 */
export function batchRowValue(
  project: Project,
  equipmentId: string,
  action: Pick<TableAction, "slotName" | "buttonIndex">,
):
  | { ok: true; label: string; value: boolean | number }
  | { ok: false; reason: NonNullable<BatchPlanRow["blocked"]> } {
  const equipment = project.equipment?.find((item) => item.id === equipmentId);
  if (!equipment) return { ok: false, reason: "unknown_equipment" };
  const slot = project.equipmentTypes
    ?.find((type) => type.id === equipment.typeId)
    ?.slots.find((item) => item.name === action.slotName);
  if (!slot) return { ok: false, reason: "unknown_slot" };
  if (!slot.write) return { ok: false, reason: "no_write_def" };
  const button = slot.write.buttons?.[action.buttonIndex];
  const want = slotReadType(slot.type) === "bool" ? "boolean" : "number";
  if (!button || typeof button.value !== want)
    return { ok: false, reason: "invalid_button" };
  return { ok: true, label: button.label, value: button.value };
}

/**
 * 選んだ行と一括のボタンから、確認の一覧と要求を作る（§6）。選べない行（見出し・
 * 区切り・表の外）は落とし、行は表の順に並べる。種別に slot・ボタンが無い行は
 * 一覧に「書けない」として残し、要求には入れない（確認に出す値が無いので）。
 */
export function buildBatchPlan(
  project: Project,
  target: {
    projectId: string;
    projectDigest: string;
    screenId: string;
    objectId: string;
    actionIndex: number;
    selected: Iterable<number>;
  },
): BatchPlan {
  const shape = batchTable(project, target.screenId, target.objectId);
  const action = shape?.actions?.[target.actionIndex];
  if (!shape || !action) return { ok: false, reason: "invalid_request" };
  const selectable = tableSelectableRows(shape);
  const picked = [...new Set(target.selected)]
    .filter((row) => selectable[row] === true)
    .sort((a, b) => a - b);
  if (picked.length === 0) return { ok: false, reason: "no_rows" };
  if (picked.length > MAX_BATCH_ROWS)
    return { ok: false, reason: "too_many_rows" };
  const rows = picked.map((row): BatchPlanRow => {
    const equipmentId = tableRowEquipment(shape, row) ?? "";
    const equipment = project.equipment?.find(
      (item) => item.id === equipmentId,
    );
    const resolved = batchRowValue(project, equipmentId, action);
    return {
      row,
      equipmentId,
      code: equipment?.code ?? "",
      name: equipment?.name ?? "",
      buttonLabel: resolved.ok ? resolved.label : null,
      value: resolved.ok ? resolved.value : null,
      blocked: resolved.ok ? null : resolved.reason,
    };
  });
  const writable = rows.filter((row) => row.value !== null);
  return {
    ok: true,
    action,
    rows,
    request:
      writable.length === 0
        ? null
        : {
            projectId: target.projectId,
            projectDigest: target.projectDigest,
            screenId: target.screenId,
            objectId: target.objectId,
            actionIndex: target.actionIndex,
            rows: writable.map((row) => ({
              row: row.row,
              equipmentId: row.equipmentId,
              slotName: action.slotName,
              expectedValue: row.value as boolean | number,
            })),
          },
  };
}

/** 一括の host（Runtime は Tauri のコマンド、Editor は模擬）。 */
export interface BatchHost {
  /** Editor の模擬（Hub へは送らない）。 */
  simulated: boolean;
  /** 一括を実行する。`onProgress` は行の始まりと結果ごと。答えの `rows` が正。 */
  run(
    request: OperationWriteBatchRequest,
    onProgress: (progress: BatchProgress) => void,
  ): Promise<BatchResult>;
  /**
   * 次の行を送らない。true は受け付けたとき（この画面の一括）。無い・
   * 受け付けなかったら false（一括はそのまま続く）。
   */
  cancel(): Promise<boolean>;
}

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;
type Listen = <T>(
  event: string,
  handler: (event: { payload: T }) => void,
) => Promise<() => void>;

/** 進み具合のイベントの中身。形の合わないものは null（捨てる）。 */
export function parseBatchProgress(payload: unknown): BatchProgress | null {
  if (typeof payload !== "object" || payload === null) return null;
  const { index, total, row, result } = payload as Record<string, unknown>;
  if (
    !Number.isInteger(index) ||
    !Number.isInteger(total) ||
    !Number.isInteger(row) ||
    (result !== null && typeof result !== "object")
  )
    return null;
  return {
    index: index as number,
    total: total as number,
    row: row as number,
    result: result as WriteResult | null,
  };
}

/**
 * 一括の IPC を呼ぶ前に止めた（進み具合の購読を始められなかった）。どの行も
 * 送っていない（#476 オーナー）。IPC を呼んだ後の失敗はこれでなく、結果不明。
 */
export class BatchNotSentError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "BatchNotSentError";
  }
}

/** 行の前に全体を断った答え（IPC を呼ばずに、この webview で断る）。 */
function refusedWhole(reason: string): BatchResult {
  return { reason, stoppedAt: null, rows: [] };
}

/**
 * この webview の一括（購読の準備から答えまで）。イベントに実行の ID が無い
 * ので、同じ webview で 2 つ目は IPC に送らずここで `busy` と断る（#475・#476
 * オーナー: 準備中の 2 つ目が先に host に受理され、1 つ目に 2 つ目の進み具合が
 * 届くのを防ぐ）。`called` は IPC を呼んだか（取消の宛先を決める）。
 */
let active: { cancelled: boolean; called: boolean } | null = null;

/**
 * Tauri の invoke・listen から作る。listen は呼んだ webview の
 * `getCurrentWebview().listen`（host は呼んだ webview にだけ送る）。購読は
 * 実行の前に始め、答えが返ったら外す（最後の進み具合が答えより遅れて届いても、
 * 答えの `rows` が正）。
 */
export function createBatchHost(invoke: Invoke, listen: Listen): BatchHost {
  return {
    simulated: false,
    run: async (request, onProgress) => {
      if (active) return refusedWhole("busy");
      const mine = { cancelled: false, called: false };
      active = mine;
      let unlisten: (() => void) | undefined;
      try {
        try {
          unlisten = await listen<unknown>(
            BATCH_PROGRESS_EVENT,
            ({ payload }) => {
              const progress = parseBatchProgress(payload);
              if (progress) onProgress(progress);
            },
          );
        } catch (error) {
          throw new BatchNotSentError(
            error instanceof Error ? error.message : String(error),
          );
        }
        // 準備中に取り消した: IPC を呼ばずに終える（どの行も送っていない）。
        if (mine.cancelled) return refusedWhole("batch_cancelled");
        mine.called = true;
        return (await invoke("operation_write_batch", {
          request,
        })) as BatchResult;
      } finally {
        unlisten?.();
        if (active === mine) active = null;
      }
    },
    // 取消は答えを見て返す（#476 オーナー）。準備中は IPC の前に止め、実行中は
    // host がこの webview の一括を取り消したときだけ true。
    cancel: async () => {
      const mine = active;
      if (!mine || mine.cancelled) return false;
      if (!mine.called) {
        mine.cancelled = true;
        return true;
      }
      return (await invoke("operation_write_batch_cancel")) === true;
    },
  };
}
