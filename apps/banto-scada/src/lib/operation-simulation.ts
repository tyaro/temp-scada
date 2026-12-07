/**
 * Editor の表示プレビュー・運転表示の模擬の書込み（段階3の運転操作 §8、
 * O3c-2）。Hub へは送らず、slot のタグの模擬値を書いた値に変え、その結果を
 * 小窓に出す。IPC を呼ばない。値の解決は host の `resolve`
 * （crates/scada-host/src/operation_write/resolve.rs）の順に写す。Hub の
 * カタログが無いので、タグの有無・書込みの可否・整数の型は確かめない。
 *
 * 模擬値は Editor の編集 session に持ち、Project には入れない。実 Hub を
 * 購読しているときは書かず（操作の行を押せなくする）、重ねもしない。
 */
import {
  slotReadType,
  type EquipmentInstance,
  type EquipmentType,
  type SlotReadType,
} from "./equipment";
import {
  inputDecimals,
  parseOperationInput,
  type OperationLatest,
  type OperationView,
  type OperationWriteRequest,
  type WriteResult,
} from "./operation";
import {
  batchRowValue,
  batchTable,
  MAX_BATCH_ROWS,
  tableRowEquipment,
  type BatchHost,
  type BatchProgress,
  type BatchResult,
  type BatchRowResult,
  type OperationWriteBatchRequest,
} from "./operation-batch";
import type { OperationHost } from "./operation-faceplate";
import type { Project } from "./project";
import type { SlotProvenance } from "./read-slot-session";
import { slotPresentation, type SlotValue } from "./slot-presentation";
import type { EquipmentContext } from "./symbol-slots";
import type { NumericReading, TagReadings } from "./tag-presentation";

/**
 * 実 Hub の購読中に操作の行を押せなくする理由のコード。TS だけのコードで、
 * host は返さない（文は `operation.ts` の `reasonText`）。
 */
export const SIMULATED_ON_HUB = "simulated_on_hub";
/** 模擬の札が掛かった機器への模擬の書込み（equipment-tagout §8）。 */
export const TAGGED_OUT = "tagged_out";
/** 模擬の host の Project の版。Editor の Project には digest が無い。 */
export const SIMULATED_DIGEST = "editor-simulation";
/** 模擬の host の `phase`（初期設定中の文を出さない）。 */
export const SIMULATED_PHASE = "simulation";

/** 編集 session の模擬の書込みの状態（不変。書くたびに新しく作る）。 */
export interface Simulation {
  /** 模擬値を書いた Project。別の Project では使わない。 */
  projectId: string | null;
  /** タグ（外部名）ごとの模擬値と書いた時刻。 */
  values: ReadonlyMap<string, { value: SlotValue; atMs: number }>;
  /** 機器・slot ごとの最後の模擬の書込み（`latestKey`）。 */
  latest: ReadonlyMap<string, OperationLatest>;
  sequence: number;
}

export function emptySimulation(): Simulation {
  return { projectId: null, values: new Map(), latest: new Map(), sequence: 0 };
}

/**
 * サンプルを開いたときの模擬の初期値（#311 F2a）。Project には入れず、
 * 編集 session の模擬値として持つ。タグ（外部名）ごとの値を、書いた時刻
 * `atMs` の模擬値にする。書込みの記録（`latest`）は作らない。
 */
export function seededSimulation(
  projectId: string,
  values: Readonly<Record<string, SlotValue>>,
  atMs: number,
): Simulation {
  return {
    projectId,
    values: new Map(
      Object.entries(values).map(([tag, value]) => [
        tag,
        { value: { ...value }, atMs },
      ]),
    ),
    latest: new Map(),
    sequence: 0,
  };
}

const latestKey = (equipmentId: string, slotName: string) =>
  `${equipmentId}\u0000${slotName}`;
const current = (simulation: Simulation, project: Project) =>
  simulation.projectId === project.manifest.projectId
    ? simulation
    : emptySimulation();

/**
 * 書ける条件（`write.when`、#311 F4a）を模擬値で確かめる（host
 * `condition_holds` と同じ規則）。条件の slot が未採用・模擬値が無い・型が
 * 合わない・値が含まれないときは満たさない。
 */
function conditionMet(
  type: EquipmentType | undefined,
  equipment: EquipmentInstance,
  slotName: string,
  values: Simulation["values"],
): boolean {
  const slot = type?.slots.find((item) => item.name === slotName);
  const when = slot?.write?.when;
  if (!when) return true;
  const target = type?.slots.find(
    (item) => item.name === when.slot && item.name !== slotName,
  );
  const tag = equipment.bindings.find(
    (binding) => binding.slotName === when.slot,
  )?.externalName;
  const entry = tag ? values.get(tag) : undefined;
  if (!target || !entry) return false;
  if (target.type === "bool")
    return (
      entry.value.type === "bool" && when.values.includes(entry.value.value)
    );
  if (target.type === "state")
    return (
      entry.value.type === "number" && when.values.includes(entry.value.value)
    );
  return false;
}

/** 照会（`operation_view` の代わり）。実 Hub の購読中は押せなくする。 */
export function simulatedView(
  project: Project,
  simulation: Simulation,
  equipmentId: string,
  readsHub: boolean,
): OperationView {
  const state = current(simulation, project);
  const equipment = project.equipment?.find((item) => item.id === equipmentId);
  const type = project.equipmentTypes?.find(
    (item) => item.id === equipment?.typeId,
  );
  return {
    projectId: project.manifest.projectId,
    projectDigest: SIMULATED_DIGEST,
    blocked: readsHub ? SIMULATED_ON_HUB : null,
    phase: SIMULATED_PHASE,
    slots: (type?.slots ?? [])
      .filter((slot) => slot.write)
      .map((slot) => ({
        slot: slot.name,
        latest: state.latest.get(latestKey(equipmentId, slot.name)) ?? null,
        blocked:
          !readsHub &&
          equipment &&
          !conditionMet(type, equipment, slot.name, state.values)
            ? "condition_not_met"
            : null,
      })),
  };
}

function refused(reason: string, tag: string | null = null): WriteResult {
  return {
    outcome: "refused",
    reason,
    tag,
    value: null,
    auditId: null,
    recordId: null,
    unrecorded: false,
  };
}

type Resolved = { tag: string; value: SlotValue };
/** host `resolve` の順で、書く値とタグを決める。拒否は理由のコード。 */
function resolveWrite(
  project: Project,
  request: OperationWriteRequest,
  values: Simulation["values"],
  /** 一括の行（#312 W4c）。配置は `select` を持つ表で、その行の機器が要求の機器。 */
  batchRow?: number,
): Resolved | { reason: string; tag?: string } {
  if (
    request.projectId !== project.manifest.projectId ||
    request.projectDigest !== SIMULATED_DIGEST
  )
    return { reason: "project_changed" };
  const equipment = project.equipment?.find(
    (item) => item.id === request.equipmentId,
  );
  if (!equipment) return { reason: "unknown_equipment" };
  const placement = project.screens
    .find((screen) => screen.id === request.screenId)
    ?.objects.find((object) => object.id === request.objectId);
  // 画面直下の表のセル（#312 W3b）は、そのセルが `press: "write"` を持ち、
  // `equipmentSlot` が要求の機器・slot と一致するか（host `placement_matches`）。
  if (batchRow !== undefined) {
    if (
      request.cell ||
      placement?.shape.type !== "table" ||
      !placement.shape.select ||
      tableRowEquipment(placement.shape, batchRow) !== request.equipmentId
    )
      return { reason: "invalid_request" };
  } else if (request.cell) {
    const cell =
      placement?.shape.type === "table"
        ? placement.shape.cells[request.cell.row]?.[request.cell.column]
        : undefined;
    // 書込みの入口（`press: "write"`）のセルだけ。同じ slot の表示だけの
    // セルは通さない（#472 レビュー）。
    const ref = cell?.press === "write" ? cell.equipmentSlot : undefined;
    if (
      ref?.equipmentId !== request.equipmentId ||
      ref.slotName !== request.slotName
    )
      return { reason: "invalid_request" };
  } else if (
    placement?.shape.type !== "symbol" ||
    placement.shape.equipmentId !== request.equipmentId
  )
    return { reason: "invalid_request" };
  const type = project.equipmentTypes?.find(
    (item) => item.id === equipment.typeId,
  );
  const slot = type?.slots.find((item) => item.name === request.slotName);
  if (!slot) return { reason: "unknown_slot" };
  if (!slot.write) return { reason: "no_write_def" };
  // host と同じく、権限の後・値の検査の前に書ける条件を確かめる。
  if (!conditionMet(type, equipment, request.slotName, values))
    return { reason: "condition_not_met" };
  const readType: SlotReadType = slotReadType(slot.type);
  let value: SlotValue;
  if (request.buttonIndex !== undefined) {
    const button = slot.write.buttons?.[request.buttonIndex];
    if (
      !button ||
      typeof button.value !== (readType === "bool" ? "boolean" : "number")
    )
      return { reason: "invalid_button" };
    value =
      typeof button.value === "boolean"
        ? { type: "bool", value: button.value }
        : { type: "number", value: button.value };
  } else if (request.input !== undefined) {
    const parsed = parseOperationInput(
      request.input,
      slot.type,
      inputDecimals(
        project,
        request.screenId,
        request.objectId,
        request.slotName,
        request.cell,
      ),
      slot.write.input ?? null,
    );
    if (!parsed.ok) return { reason: parsed.reason };
    value = { type: "number", value: parsed.value };
  } else return { reason: "invalid_request" };
  const tag = equipment.bindings.find(
    (binding) => binding.slotName === request.slotName,
  )?.externalName;
  if (!tag) return { reason: "unbound" };
  if (value.value !== request.expectedValue)
    return { reason: "project_changed", tag };
  return { tag, value };
}

/**
 * 模擬の書込み（`operation_write` の代わり）。通れば slot のタグの模擬値を
 * 書いた値に変え、機器・slot の最後の 1 件として残す。拒否は残さない。
 */
export function simulateWrite(
  project: Project,
  simulation: Simulation,
  request: OperationWriteRequest,
  nowMs: number,
  batchRow?: number,
): { simulation: Simulation; result: WriteResult } {
  const state = current(simulation, project);
  const resolved = resolveWrite(project, request, state.values, batchRow);
  if ("reason" in resolved)
    return { simulation, result: refused(resolved.reason, resolved.tag) };
  const sequence = state.sequence + 1;
  const id = `simulated-${sequence}`;
  const latest: OperationLatest = {
    id,
    state: "finished",
    outcome: "ok",
    reason: null,
    requestedAtMs: nowMs,
    finishedAtMs: nowMs,
    tag: resolved.tag,
    value: resolved.value.value,
    auditId: null,
  };
  return {
    simulation: {
      projectId: project.manifest.projectId,
      values: new Map(state.values).set(resolved.tag, {
        value: resolved.value,
        atMs: nowMs,
      }),
      latest: new Map(state.latest).set(
        latestKey(request.equipmentId, request.slotName),
        latest,
      ),
      sequence,
    },
    result: {
      outcome: "ok",
      reason: null,
      tag: resolved.tag,
      value: resolved.value.value,
      auditId: null,
      recordId: id,
      unrecorded: false,
    },
  };
}

/**
 * 模擬の一括の行どうしの間隔（ミリ秒）。Runtime の最小の間隔（端末の設定）は
 * Editor に無いので、進み具合と取消が見える固定の短い間を置く（#312 W4c）。
 */
export const SIMULATED_BATCH_INTERVAL_MS = 500;

/** 一括を止める行の結果（host `batch::stops`）。 */
const STOPPING_REASONS = new Set([
  "auth_changed",
  "phase_changed",
  "project_changed",
  "write_stopped",
  "key_invalid",
  "key_changed",
  "not_runtime",
]);
function stopsBatch(result: WriteResult): boolean {
  if (result.outcome === "uncertain" || result.outcome === "stopped")
    return true;
  return (
    result.outcome === "refused" && STOPPING_REASONS.has(result.reason ?? "")
  );
}

/** 一括の形（host `check_batch_shape`）: 1〜50 行、同じ行を 2 度持たない。 */
function batchShapeOk(request: OperationWriteBatchRequest): boolean {
  const rows = request.rows.map((row) => row.row);
  return (
    rows.length > 0 &&
    rows.length <= MAX_BATCH_ROWS &&
    new Set(rows).size === rows.length &&
    rows.every((row) => Number.isInteger(row) && row >= 0)
  );
}

/**
 * 確認した一覧と表の照合（host `resolve_batch`）。別の Project・模擬の版でなければ
 * `project_changed`、表・action・選べる行が無ければ `invalid_request`、行の機器・
 * slot・値が違えば `project_changed`。種別に slot・ボタンが無い行は行ごとの検査へ回す。
 */
export function resolveSimulatedBatch(
  project: Project,
  request: OperationWriteBatchRequest,
): { buttonIndex: number } | { reason: string } {
  if (
    request.projectId !== project.manifest.projectId ||
    request.projectDigest !== SIMULATED_DIGEST
  )
    return { reason: "project_changed" };
  const shape = batchTable(project, request.screenId, request.objectId);
  const action = shape?.actions?.[request.actionIndex];
  if (!shape || !action) return { reason: "invalid_request" };
  let changed = false;
  for (const row of request.rows) {
    const equipmentId = tableRowEquipment(shape, row.row);
    if (equipmentId === undefined) return { reason: "invalid_request" };
    if (row.equipmentId !== equipmentId || row.slotName !== action.slotName) {
      changed = true;
      continue;
    }
    const value = batchRowValue(project, equipmentId, action);
    if (value.ok && value.value !== row.expectedValue) changed = true;
  }
  return changed
    ? { reason: "project_changed" }
    : { buttonIndex: action.buttonIndex };
}

/** 模擬の一括の外からの口: 今の Project・取消・進み具合・行の間の待ち。 */
export interface SimulatedBatchControl {
  /** 行ごとに読み直す（一括の間に Project が変われば行の検査で止まる）。 */
  project: () => Project;
  now: () => number;
  isCancelled: () => boolean;
  onProgress: (progress: BatchProgress) => void;
  /** 2 行目から、行を始める前の待ち（`SIMULATED_BATCH_INTERVAL_MS`）。 */
  pause: () => Promise<void>;
  /** 行の模擬の書込みが通るたびに、その時点の模擬の状態を渡す。 */
  update?: (next: Simulation) => void;
  /**
   * 行ごとに今の模擬の状態を読み直す（#475 レビュー）。無ければ、始めに渡した
   * 状態に一括の書込みを重ねる。
   */
  simulation?: () => Simulation;
  /**
   * 実 Hub の購読中か。行ごとに確かめ、一括の途中で購読が始まったら残りを
   * `simulated_on_hub` で書かない（単発の模擬と同じ、#475 レビュー）。
   */
  readsHub?: () => boolean;
  /**
   * 模擬の札（equipment-tagout §8、#315 T3b）。札の機器の行は `tagged_out` で
   * 拒み、一括は次の行へ進む（§5 の一括）。
   */
  tagged?: (equipmentId: string) => boolean;
}

/**
 * 模擬の一括（`operation_write_batch` の代わり、#312 W4c）。host と同じ規則で、
 * 形 → 表との照合（1 行でも合わなければ全体を拒み、1 行も書かない）→ 行ごとに
 * `simulateWrite`（一括の行として配置を照合）。止める条件の行で止め、残りを
 * `batch_aborted`、取消は次の行の前に見て残りを `batch_cancelled` にする。
 * 途中で実 Hub の購読が始まったら残りを `simulated_on_hub` にする。
 * 拒否は記録しない（`recordId` null）。
 */
export async function simulateBatch(
  simulation: Simulation,
  request: OperationWriteBatchRequest,
  control: SimulatedBatchControl,
): Promise<{ simulation: Simulation; result: BatchResult }> {
  if (!batchShapeOk(request))
    return {
      simulation,
      result: { reason: "invalid_request", stoppedAt: null, rows: [] },
    };
  const whole = (reason: string) => ({
    simulation,
    result: {
      reason,
      stoppedAt: null,
      rows: request.rows.map((row) => ({ row: row.row, ...refused(reason) })),
    },
  });
  const resolved = resolveSimulatedBatch(control.project(), request);
  if ("reason" in resolved) return whole(resolved.reason);
  const total = request.rows.length;
  const rows: BatchRowResult[] = [];
  const report = (index: number, row: number, result: WriteResult) => {
    control.onProgress({ index, total, row, result });
    rows.push({ row, ...result });
  };
  let state = simulation;
  let stoppedAt: number | null = null;
  let rest: string | null = null;
  let index = 0;
  for (; index < total; index++) {
    const row = request.rows[index];
    if (index > 0) await control.pause();
    if (control.isCancelled()) {
      rest = "batch_cancelled";
      break;
    }
    if (control.readsHub?.()) {
      rest = SIMULATED_ON_HUB;
      break;
    }
    // 行ごとに今の Project の表と action を照合し直す。待ちの間に表や action が
    // 変わったら、その行を `project_changed` にして残りを書かない（host の送信の
    // 直前の照合と同じ、#475 レビュー）。
    const current = resolveSimulatedBatch(control.project(), request);
    if ("reason" in current || current.buttonIndex !== resolved.buttonIndex) {
      report(index, row.row, refused("project_changed"));
      stoppedAt = row.row;
      rest = "batch_aborted";
      index++;
      break;
    }
    if (control.tagged?.(row.equipmentId)) {
      report(index, row.row, refused(TAGGED_OUT));
      continue;
    }
    control.onProgress({ index, total, row: row.row, result: null });
    if (control.simulation) state = control.simulation();
    const written = simulateWrite(
      control.project(),
      state,
      {
        projectId: request.projectId,
        projectDigest: request.projectDigest,
        screenId: request.screenId,
        objectId: request.objectId,
        equipmentId: row.equipmentId,
        slotName: row.slotName,
        buttonIndex: resolved.buttonIndex,
        expectedValue: row.expectedValue,
      },
      control.now(),
      row.row,
    );
    if (written.result.outcome === "ok") {
      state = written.simulation;
      control.update?.(state);
    }
    report(index, row.row, written.result);
    if (stopsBatch(written.result)) {
      stoppedAt = row.row;
      rest = "batch_aborted";
      index++;
      break;
    }
  }
  if (rest)
    for (; index < total; index++)
      report(index, request.rows[index].row, refused(rest));
  return { simulation: state, result: { reason: null, stoppedAt, rows } };
}

/**
 * 模擬の一括と単発の模擬の書込みが共有する busy の門（#475 レビュー）。native の
 * host（`OperationLog::begin_batch`）と同じく、一括の間は単発を `busy` で拒み、
 * 一括の待ちの間の単発が一括に上書きされないようにする。
 */
export interface SimulatedWriteGate {
  /** 実行中の模擬の一括。null なら無い。 */
  batch: { cancelled: boolean } | null;
}

export function createSimulatedWriteGate(): SimulatedWriteGate {
  return { batch: null };
}

/**
 * Editor の模擬の一括の host。実 Hub の購読中は全体を `simulated_on_hub` で拒む。
 * 取消は実行中の一括の次の行の前に効く。
 */
export function createSimulatedBatchHost(options: {
  project: () => Project;
  simulation: () => Simulation;
  readsHub: () => boolean;
  update: (next: Simulation) => void;
  now?: () => number;
  /** 行の間の待ち。既定は `SIMULATED_BATCH_INTERVAL_MS` の setTimeout。 */
  pause?: () => Promise<void>;
  /** 単発の模擬の host（`createSimulatedOperationHost`）と同じものを渡す。 */
  gate?: SimulatedWriteGate;
  /** 模擬の札が掛かっているか（#315 T3b）。 */
  tagged?: (equipmentId: string) => boolean;
}): BatchHost {
  const now = options.now ?? Date.now;
  const pause =
    options.pause ??
    (() =>
      new Promise<void>((resolve) =>
        setTimeout(resolve, SIMULATED_BATCH_INTERVAL_MS),
      ));
  const gate = options.gate ?? createSimulatedWriteGate();
  return {
    simulated: true,
    run: async (request, onProgress) => {
      if (options.readsHub())
        return {
          reason: SIMULATED_ON_HUB,
          stoppedAt: null,
          rows: request.rows.map((row) => ({
            row: row.row,
            ...refused(SIMULATED_ON_HUB),
          })),
        };
      if (gate.batch)
        return {
          reason: "busy",
          stoppedAt: null,
          rows: request.rows.map((row) => ({
            row: row.row,
            ...refused("busy"),
          })),
        };
      const mine = { cancelled: false };
      gate.batch = mine;
      try {
        const { result } = await simulateBatch(options.simulation(), request, {
          project: options.project,
          now,
          isCancelled: () => mine.cancelled,
          onProgress,
          pause,
          // 書いた行はその場で模擬値に反映する（進み具合と表示を合わせる）。
          update: options.update,
          simulation: options.simulation,
          readsHub: options.readsHub,
          tagged: options.tagged,
        });
        return result;
      } finally {
        if (gate.batch === mine) gate.batch = null;
      }
    },
    cancel: async () => {
      if (!gate.batch) return false;
      gate.batch.cancelled = true;
      return true;
    },
  };
}

/** Editor の模擬の host。`simulated` で小窓に「模擬」と出す。 */
export function createSimulatedOperationHost(options: {
  project: () => Project;
  simulation: () => Simulation;
  /** プレビューが実 Hub を購読しているか。 */
  readsHub: () => boolean;
  update: (next: Simulation) => void;
  now?: () => number;
  /** 模擬の一括の host と同じものを渡す。一括の間は `busy` で拒む。 */
  gate?: SimulatedWriteGate;
  /** 模擬の札が掛かっているか（#315 T3b）。札の機器は `tagged_out` で拒む。 */
  tagged?: (equipmentId: string) => boolean;
}): OperationHost {
  const now = options.now ?? Date.now;
  const gate = options.gate ?? createSimulatedWriteGate();
  return {
    simulated: true,
    get projectId() {
      return options.project().manifest.projectId;
    },
    projectDigest: SIMULATED_DIGEST,
    view: async (equipmentId) =>
      simulatedView(
        options.project(),
        options.simulation(),
        equipmentId,
        options.readsHub(),
      ),
    write: async (request) => {
      if (options.readsHub()) return refused(SIMULATED_ON_HUB);
      if (gate.batch) return refused("busy");
      if (options.tagged?.(request.equipmentId)) return refused(TAGGED_OUT);
      const { simulation, result } = simulateWrite(
        options.project(),
        options.simulation(),
        request,
        now(),
      );
      if (result.outcome === "ok") options.update(simulation);
      return result;
    },
  };
}

function provenance(atMs: number): SlotProvenance {
  return {
    catalogRevision: 0,
    runId: null,
    collectionMode: "configured",
    valueSource: "simulation",
    sourceTimestampMs: atMs,
  };
}

/**
 * 読取の表示に模擬値を重ねる（実 Hub を購読していないときだけ使う）。
 * 模擬値のあるタグは Good（SIM つき）にし、ほかは元の表示のまま。
 */
export function simulatedReadContext(
  base: { readings: TagReadings; equipmentContext: EquipmentContext },
  simulation: Simulation,
  project: Project,
): { readings: TagReadings; equipmentContext: EquipmentContext } {
  const values = current(simulation, project).values;
  if (!values.size) return base;
  const reading = (name: string): NumericReading | undefined => {
    const entry = values.get(name);
    if (!entry) return base.readings.get(name);
    const origin = provenance(entry.atMs);
    return entry.value.type === "bool"
      ? {
          state: "resolved",
          quality: "good",
          numericValue: null,
          boolValue: entry.value.value,
          provenance: origin,
        }
      : {
          state: "resolved",
          quality: "good",
          numericValue: entry.value.value,
          provenance: origin,
        };
  };
  const names = () => new Set([...base.readings.keys(), ...values.keys()]);
  const copy = () =>
    new Map([...names()].map((name) => [name, reading(name)!] as const));
  const readings: TagReadings = {
    get: reading,
    has: (key) => values.has(key) || base.readings.has(key),
    get size() {
      return names().size;
    },
    keys: () => copy().keys(),
    values: () => copy().values(),
    entries: () => copy().entries(),
    [Symbol.iterator]: () => copy().entries(),
    forEach: (callback, thisArg) =>
      copy().forEach((value, key) =>
        callback.call(thisArg, value, key, readings),
      ),
  };
  const readSlot: EquipmentContext["readSlot"] = (
    equipmentId,
    slotName,
    expectedType,
    externalName,
  ) => {
    const entry = values.get(externalName);
    if (!entry || entry.value.type !== expectedType)
      return (
        base.equipmentContext.readSlot?.(
          equipmentId,
          slotName,
          expectedType,
          externalName,
        ) ?? slotPresentation("disconnected")
      );
    return {
      state: "good",
      label: "Good",
      text: String(entry.value.value),
      value: { ...entry.value },
      provenance: provenance(entry.atMs),
    };
  };
  return {
    readings,
    equipmentContext: { ...base.equipmentContext, readSlot },
  };
}
