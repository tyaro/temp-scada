import { describe, expect, it } from "vitest";
import sample from "../../../../examples/instrument-faceplate.project.json";
import {
  BATCH_PROGRESS_EVENT,
  BatchNotSentError,
  buildBatchPlan,
  createBatchHost,
  parseBatchProgress,
  type BatchProgress,
  type OperationWriteBatchRequest,
} from "./operation-batch";
import {
  createSimulatedBatchHost,
  createSimulatedOperationHost,
  createSimulatedWriteGate,
  emptySimulation,
  SIMULATED_DIGEST,
  simulateBatch,
  type Simulation,
} from "./operation-simulation";
import { parseProject, type Project, type TableShape } from "./project";

const SCREEN = "0199f900-0000-7000-8000-000000000002";
const TABLE = "0199f900-0000-7000-8000-000000000602";
const TIC01 = "0199f900-0000-7000-8000-000000000201";
const TIC02 = "0199f900-0000-7000-8000-000000000202";
const LI01 = "0199f900-0000-7000-8000-000000000203";
const PROJECT_ID = sample.manifest.projectId;

/** 計器のサンプル。`extra` の機器の行を表の末尾に足す。 */
function project(extra: string[] = [], edit?: (doc: typeof sample) => void) {
  const doc = structuredClone(sample);
  const table = doc.screens
    .find((screen) => screen.id === SCREEN)!
    .objects.find((object) => object.id === TABLE)!
    .shape as unknown as TableShape;
  for (const equipmentId of extra) {
    table.cells.push([
      { text: "" },
      { text: equipmentId.slice(-3) },
      { text: "", equipmentSlot: { equipmentId, slotName: "pv" } },
    ]);
    table.rows.push(1);
  }
  edit?.(doc);
  return parseProject(JSON.stringify(doc));
}

function plan(p: Project, selected: number[], actionIndex = 0) {
  return buildBatchPlan(p, {
    projectId: PROJECT_ID,
    projectDigest: SIMULATED_DIGEST,
    screenId: SCREEN,
    objectId: TABLE,
    actionIndex,
    selected,
  });
}

function request(p: Project, selected: number[], actionIndex = 0) {
  const built = plan(p, selected, actionIndex);
  if (!built.ok || !built.request) throw new Error("no request");
  return built.request;
}

describe("buildBatchPlan", () => {
  it("lists the selected rows in table order with the button's value", () => {
    const built = plan(project(), [2, 1, 2], 1);
    expect(built.ok).toBe(true);
    if (!built.ok) return;
    expect(built.action.label).toBe("AUTO にする");
    expect(built.rows).toEqual([
      expect.objectContaining({
        row: 1,
        equipmentId: TIC01,
        code: "TIC-01",
        buttonLabel: "AUTO",
        value: 2,
        blocked: null,
      }),
      expect.objectContaining({ row: 2, equipmentId: TIC02, value: 2 }),
    ]);
    expect(built.request).toEqual({
      projectId: PROJECT_ID,
      projectDigest: SIMULATED_DIGEST,
      screenId: SCREEN,
      objectId: TABLE,
      actionIndex: 1,
      rows: [
        { row: 1, equipmentId: TIC01, slotName: "mode", expectedValue: 2 },
        { row: 2, equipmentId: TIC02, slotName: "mode", expectedValue: 2 },
      ],
    });
  });

  it("drops the heading row and rows outside the table", () => {
    const built = plan(project(), [0, 2, 9]);
    expect(built.ok && built.rows.map((row) => row.row)).toEqual([2]);
    expect(plan(project(), [0])).toEqual({ ok: false, reason: "no_rows" });
  });

  it("keeps a row whose type has no slot as unwritable, out of the request", () => {
    const built = plan(project([LI01]), [1, 3]);
    if (!built.ok) throw new Error("not ok");
    expect(built.rows[1]).toEqual(
      expect.objectContaining({
        row: 3,
        code: "LI-01",
        value: null,
        buttonLabel: null,
        blocked: "unknown_slot",
      }),
    );
    expect(built.request?.rows.map((row) => row.row)).toEqual([1]);
    // 書ける行が無ければ要求は無い（「実行」を押せない）。
    const none = plan(project([LI01]), [3]);
    expect(none.ok && none.request).toBe(null);
  });

  it("marks a missing write and a missing button", () => {
    const noWrite = project([], (doc) => {
      const mode = doc.equipmentTypes[0].slots.find((s) => s.name === "mode")!;
      delete (mode as { write?: unknown }).write;
    });
    expect(plan(noWrite, [1]).ok && plan(noWrite, [1])).toMatchObject({
      rows: [{ blocked: "no_write_def" }],
      request: null,
    });
    const noButton = project([], (doc) => {
      const table = doc.screens[0].objects.find((o) => o.id === TABLE)!
        .shape as unknown as TableShape;
      table.actions![0].buttonIndex = 3;
    });
    expect(plan(noButton, [1])).toMatchObject({
      ok: true,
      rows: [{ blocked: "invalid_button" }],
    });
  });

  it("refuses more than 50 rows and a missing table or action", () => {
    const many = Array.from({ length: 51 }, () => TIC01);
    const rows = Array.from({ length: 51 }, (_, i) => i + 3);
    expect(plan(project(many), rows)).toEqual({
      ok: false,
      reason: "too_many_rows",
    });
    expect(plan(project(many), rows.slice(0, 50)).ok).toBe(true);
    expect(plan(project(), [1], 5)).toEqual({
      ok: false,
      reason: "invalid_request",
    });
  });
});

/** 模擬の一括を待ちなしで走らせる。 */
async function run(
  p: Project,
  req: OperationWriteBatchRequest,
  options: {
    simulation?: Simulation;
    cancelAfter?: number;
    projectAfter?: { index: number; project: Project };
  } = {},
) {
  const progress: BatchProgress[] = [];
  let current = p;
  let paused = 0;
  const out = await simulateBatch(
    options.simulation ?? emptySimulation(),
    req,
    {
      project: () => current,
      now: () => 1000,
      isCancelled: () =>
        options.cancelAfter !== undefined && paused >= options.cancelAfter,
      onProgress: (item) => progress.push(item),
      pause: async () => {
        paused++;
        if (options.projectAfter && paused === options.projectAfter.index)
          current = options.projectAfter.project;
      },
    },
  );
  return { ...out, progress };
}

describe("simulateBatch", () => {
  it("writes every row in order and reports each start and result", async () => {
    const p = project();
    const { simulation, result, progress } = await run(p, request(p, [1, 2]));
    expect(result.reason).toBe(null);
    expect(result.stoppedAt).toBe(null);
    expect(result.rows.map((row) => [row.row, row.outcome])).toEqual([
      [1, "ok"],
      [2, "ok"],
    ]);
    expect(simulation.values.get("Sample.Loop1.MODE")?.value).toEqual({
      type: "number",
      value: 1,
    });
    expect(simulation.values.get("Sample.Loop2.MODE")?.value.value).toBe(1);
    expect(
      progress.map((item) => [item.index, item.row, !item.result]),
    ).toEqual([
      [0, 1, true],
      [0, 1, false],
      [1, 2, true],
      [1, 2, false],
    ]);
  });

  it("goes on after a row refused on its own", async () => {
    const p = project([LI01, TIC02]);
    const req = request(p, [1]);
    // 種別に slot の無い行を要求に入れても、行ごとの拒否で次へ進む。
    req.rows.push(
      { row: 3, equipmentId: LI01, slotName: "mode", expectedValue: 1 },
      { row: 4, equipmentId: TIC02, slotName: "mode", expectedValue: 1 },
    );
    const { result } = await run(p, req);
    expect(result.stoppedAt).toBe(null);
    expect(result.rows.map((row) => [row.outcome, row.reason])).toEqual([
      ["ok", null],
      ["refused", "unknown_slot"],
      ["ok", null],
    ]);
  });

  it("stops at a changed Project and leaves the rest batch_aborted", async () => {
    const p = project([TIC01]);
    const changed = project([TIC01], (doc) => {
      const mode = doc.equipmentTypes[0].slots.find((s) => s.name === "mode")!;
      const write = mode.write as { buttons: { value: number }[] };
      write.buttons[0].value = 9;
    });
    const { result, progress } = await run(p, request(p, [1, 2, 3]), {
      projectAfter: { index: 1, project: changed },
    });
    expect(result.stoppedAt).toBe(2);
    expect(result.rows.map((row) => [row.outcome, row.reason])).toEqual([
      ["ok", null],
      ["refused", "project_changed"],
      ["refused", "batch_aborted"],
    ]);
    expect(progress.at(-1)).toMatchObject({ index: 2, row: 3 });
  });

  it("cancels before the next row as batch_cancelled", async () => {
    const p = project([TIC01]);
    const { result, simulation } = await run(p, request(p, [1, 2, 3]), {
      cancelAfter: 1,
    });
    expect(result.stoppedAt).toBe(null);
    expect(result.rows.map((row) => [row.row, row.reason])).toEqual([
      [1, null],
      [2, "batch_cancelled"],
      [3, "batch_cancelled"],
    ]);
    expect(simulation.values.has("Sample.Loop2.MODE")).toBe(false);
  });

  it("writes no row when the confirmed list does not match the table", async () => {
    const p = project();
    const req = request(p, [1, 2]);
    req.rows[1].expectedValue = 3;
    const { result, simulation, progress } = await run(p, req);
    expect(result.reason).toBe("project_changed");
    expect(result.rows.map((row) => row.reason)).toEqual([
      "project_changed",
      "project_changed",
    ]);
    expect(simulation.values.size).toBe(0);
    expect(progress).toEqual([]);
    req.rows[1] = { ...req.rows[1], equipmentId: TIC01, expectedValue: 1 };
    expect((await run(p, req)).result.reason).toBe("project_changed");
    req.rows[1] = { ...req.rows[1], row: 0 };
    expect((await run(p, req)).result.reason).toBe("invalid_request");
  });

  it("refuses a malformed batch without rows", async () => {
    const p = project();
    const req = request(p, [1]);
    req.rows.push({ ...req.rows[0] });
    expect((await run(p, req)).result).toEqual({
      reason: "invalid_request",
      stoppedAt: null,
      rows: [],
    });
  });
});

describe("createSimulatedBatchHost", () => {
  it("refuses on the real Hub and cancels a running batch", async () => {
    const p = project();
    let simulation = emptySimulation();
    let readsHub = true;
    let release: () => void = () => {};
    const host = createSimulatedBatchHost({
      project: () => p,
      simulation: () => simulation,
      readsHub: () => readsHub,
      update: (next) => (simulation = next),
      now: () => 1,
      pause: () => new Promise<void>((resolve) => (release = resolve)),
    });
    const req = request(p, [1, 2]);
    expect((await host.run(req, () => {})).reason).toBe("simulated_on_hub");
    readsHub = false;
    expect(await host.cancel()).toBe(false);
    const running = host.run(req, () => {});
    await Promise.resolve();
    expect((await host.run(req, () => {})).reason).toBe("busy");
    expect(await host.cancel()).toBe(true);
    release();
    const result = await running;
    expect(result.rows.map((row) => row.reason)).toEqual([
      null,
      "batch_cancelled",
    ]);
    expect(simulation.values.has("Sample.Loop1.MODE")).toBe(true);
  });
});

describe("the simulated busy gate (#475 review)", () => {
  it("refuses a single simulated write while a batch waits and keeps outside changes", async () => {
    const p = project();
    let simulation = emptySimulation();
    let release: () => void = () => {};
    let paused: () => void = () => {};
    const waiting = new Promise<void>((resolve) => (paused = resolve));
    const gate = createSimulatedWriteGate();
    const common = {
      project: () => p,
      simulation: () => simulation,
      readsHub: () => false,
      update: (next: Simulation) => (simulation = next),
      now: () => 1,
      gate,
    };
    const batch = createSimulatedBatchHost({
      ...common,
      pause: () => {
        paused();
        return new Promise<void>((resolve) => (release = resolve));
      },
    });
    const single = createSimulatedOperationHost(common);
    // MAN を 2 行（TIC-01, TIC-02）。
    const req = request(p, [1, 2], 0);
    const running = batch.run(req, () => {});
    await waiting;
    const man = simulation.values.get("Sample.Loop1.MODE");
    expect(man).toBeDefined();
    // 待ちの間の単発（TIC-01 を AUTO）は busy で、何も書かない。
    const auto = request(p, [1], 1);
    const refused = await single.write({
      projectId: auto.projectId,
      projectDigest: auto.projectDigest,
      screenId: auto.screenId,
      objectId: auto.objectId,
      equipmentId: TIC01,
      slotName: auto.rows[0].slotName,
      buttonIndex: 1,
      expectedValue: auto.rows[0].expectedValue,
    });
    expect(refused).toMatchObject({ outcome: "refused", reason: "busy" });
    // 一括の外で入った模擬の変化は、次の行で読み直して残る。
    simulation = {
      ...simulation,
      values: new Map(simulation.values).set("Sample.Outside", man!),
    };
    release();
    const result = await running;
    expect(result.rows.map((row) => row.outcome)).toEqual(["ok", "ok"]);
    expect(simulation.values.get("Sample.Loop1.MODE")).toEqual(man);
    expect(simulation.values.has("Sample.Outside")).toBe(true);
    expect(gate.batch).toBe(null);
  });
  it("stops writing when the real Hub reading begins during the pause", async () => {
    const p = project();
    let simulation = emptySimulation();
    let hub = false;
    let release: () => void = () => {};
    let paused: () => void = () => {};
    const waiting = new Promise<void>((resolve) => (paused = resolve));
    const batch = createSimulatedBatchHost({
      project: () => p,
      simulation: () => simulation,
      readsHub: () => hub,
      update: (next: Simulation) => (simulation = next),
      now: () => 1,
      pause: () => {
        paused();
        return new Promise<void>((resolve) => (release = resolve));
      },
    });
    const running = batch.run(request(p, [1, 2], 0), () => {});
    await waiting;
    const afterFirst = simulation;
    // 待ちの間に実 Hub の購読が始まると、残りの行は書かない（#475 レビュー）。
    hub = true;
    release();
    const result = await running;
    expect(result.rows.map((row) => [row.outcome, row.reason ?? null])).toEqual(
      [
        ["ok", null],
        ["refused", "simulated_on_hub"],
      ],
    );
    expect(simulation).toBe(afterFirst);
  });
});

describe("the simulated batch rechecks the table (#475 review)", () => {
  it("stops when the action changes during the pause", async () => {
    const p = project();
    let current = p;
    let simulation = emptySimulation();
    let release: () => void = () => {};
    let paused: () => void = () => {};
    const waiting = new Promise<void>((resolve) => (paused = resolve));
    const batch = createSimulatedBatchHost({
      project: () => current,
      simulation: () => simulation,
      readsHub: () => false,
      update: (next: Simulation) => (simulation = next),
      now: () => 1,
      pause: () => {
        paused();
        return new Promise<void>((resolve) => (release = resolve));
      },
    });
    const req = request(p, [1, 2], 0);
    const running = batch.run(req, () => {});
    await waiting;
    const afterFirst = simulation;
    // 待ちの間に action のボタンを MAN から AUTO に替える。
    current = structuredClone(p);
    const table = current.screens
      .flatMap((screen) => screen.objects)
      .find((object) => object.id === req.objectId)!.shape;
    if (table.type !== "table" || !table.actions) throw new Error("no actions");
    table.actions[0].buttonIndex = 1;
    release();
    const result = await running;
    expect(result.rows.map((row) => [row.outcome, row.reason ?? null])).toEqual(
      [
        ["ok", null],
        ["refused", "project_changed"],
      ],
    );
    expect(result.stoppedAt).toBe(req.rows[1].row);
    expect(simulation).toBe(afterFirst);
  });
});

describe("createBatchHost", () => {
  it("listens before invoking and drops malformed progress", async () => {
    const calls: string[] = [];
    let handler: (event: { payload: unknown }) => void = () => {};
    const result = { reason: null, stoppedAt: null, rows: [] };
    const host = createBatchHost(
      async (command, args) => {
        calls.push(command);
        if (command === "operation_write_batch") {
          expect(args).toEqual({ request: { rows: [] } });
          handler({ payload: { index: 0, total: 1, row: 1, result: null } });
          handler({ payload: { index: "x" } });
          return result;
        }
        return true;
      },
      async (event, listener) => {
        expect(event).toBe(BATCH_PROGRESS_EVENT);
        calls.push("listen");
        handler = listener as typeof handler;
        return () => calls.push("unlisten");
      },
    );
    const progress: BatchProgress[] = [];
    expect(
      await host.run(
        { rows: [] } as unknown as OperationWriteBatchRequest,
        (item) => progress.push(item),
      ),
    ).toBe(result);
    expect(progress).toEqual([{ index: 0, total: 1, row: 1, result: null }]);
    // 終わった後の取消は host に聞かずに false（#476 オーナー）。
    expect(await host.cancel()).toBe(false);
    expect(calls).toEqual(["listen", "operation_write_batch", "unlisten"]);
    expect(parseBatchProgress(null)).toBe(null);
  });

  // 購読の準備を保留できる偽の listen と、呼んだコマンドを数える invoke。
  function fakeTauri() {
    const listeners: ((event: { payload: unknown }) => void)[] = [];
    let ready: () => void = () => {};
    let fail: (error: Error) => void = () => {};
    let answer: (value: unknown) => void = () => {};
    const commands: string[] = [];
    let cancelAnswer = true;
    const host = createBatchHost(
      async (command) => {
        commands.push(command);
        if (command === "operation_write_batch_cancel") return cancelAnswer;
        return new Promise((resolve) => (answer = resolve));
      },
      (_event, listener) =>
        new Promise((resolve, reject) => {
          fail = reject;
          ready = () => {
            listeners.push(listener as (typeof listeners)[number]);
            resolve(() =>
              listeners.splice(listeners.indexOf(listener as never), 1),
            );
          };
        }),
    );
    return {
      host,
      listeners,
      commands,
      ready: () => ready(),
      fail: (error: Error) => fail(error),
      answer: (value: unknown) => answer(value),
      cancelAnswers: (value: boolean) => (cancelAnswer = value),
    };
  }
  const tick = async () => {
    for (let i = 0; i < 4; i++) await Promise.resolve();
  };
  const req = { rows: [] } as unknown as OperationWriteBatchRequest;
  const done = { reason: null, stoppedAt: null, rows: [] };

  it("refuses a second batch while the first prepares, without the IPC (#476 owner)", async () => {
    const fake = fakeTauri();
    const seen: BatchProgress[] = [];
    const running = fake.host.run(req, (item) => seen.push(item));
    await tick();
    // 1 つ目の購読の準備中: 2 つ目は IPC に送らずここで busy。
    expect(await fake.host.run(req, () => {})).toEqual({
      reason: "busy",
      stoppedAt: null,
      rows: [],
    });
    expect(fake.commands).toEqual([]);
    fake.ready();
    await tick();
    expect(fake.commands).toEqual(["operation_write_batch"]);
    // 実行中も同じ。
    expect((await fake.host.run(req, () => {})).reason).toBe("busy");
    fake.listeners[0]!({
      payload: { index: 0, total: 1, row: 1, result: null },
    });
    fake.answer(done);
    expect(await running).toBe(done);
    expect(seen).toHaveLength(1);
    expect(fake.listeners).toHaveLength(0);
    expect(fake.commands).toEqual(["operation_write_batch"]);
  });

  it("stops a batch cancelled while it prepares before the IPC (#476 owner)", async () => {
    const fake = fakeTauri();
    const running = fake.host.run(req, () => {});
    await tick();
    expect(await fake.host.cancel()).toBe(true);
    // 2 度目は受け付けない（もう取り消した）。
    expect(await fake.host.cancel()).toBe(false);
    fake.ready();
    expect(await running).toEqual({
      reason: "batch_cancelled",
      stoppedAt: null,
      rows: [],
    });
    expect(fake.commands).toEqual([]);
    expect(fake.listeners).toHaveLength(0);
  });

  it("answers the host's cancel only while its IPC runs (#476 owner)", async () => {
    const fake = fakeTauri();
    // 何も走っていなければ host に聞かずに false。
    expect(await fake.host.cancel()).toBe(false);
    expect(fake.commands).toEqual([]);
    const running = fake.host.run(req, () => {});
    await tick();
    fake.ready();
    await tick();
    fake.cancelAnswers(false);
    expect(await fake.host.cancel()).toBe(false);
    fake.cancelAnswers(true);
    expect(await fake.host.cancel()).toBe(true);
    expect(fake.commands).toEqual([
      "operation_write_batch",
      "operation_write_batch_cancel",
      "operation_write_batch_cancel",
    ]);
    fake.answer(done);
    await running;
    expect(await fake.host.cancel()).toBe(false);
  });

  it("reports a failed subscription as not sent (#476 owner)", async () => {
    const fake = fakeTauri();
    const running = fake.host.run(req, () => {});
    await tick();
    fake.fail(new Error("no webview"));
    await expect(running).rejects.toBeInstanceOf(BatchNotSentError);
    expect(fake.commands).toEqual([]);
    // 次の一括は始められる。
    const next = fake.host.run(req, () => {});
    await tick();
    fake.ready();
    await tick();
    fake.answer(done);
    expect(await next).toBe(done);
  });
});

describe("simulated tags (#315 T3b)", () => {
  it("refuses a tagged equipment's single write and goes on past its batch row", async () => {
    const p = project();
    let simulation = emptySimulation();
    const tagged = (equipmentId: string) => equipmentId === TIC01;
    const common = {
      project: () => p,
      simulation: () => simulation,
      readsHub: () => false,
      update: (next: Simulation) => (simulation = next),
      now: () => 1,
      tagged,
    };
    const single = createSimulatedOperationHost(common);
    const one = request(p, [1], 0);
    const refused = await single.write({
      projectId: one.projectId,
      projectDigest: one.projectDigest,
      screenId: one.screenId,
      objectId: one.objectId,
      equipmentId: TIC01,
      slotName: one.rows[0].slotName,
      buttonIndex: 0,
      expectedValue: one.rows[0].expectedValue,
    });
    expect(refused).toMatchObject({ outcome: "refused", reason: "tagged_out" });
    expect(simulation.values.size).toBe(0);

    // 一括は札の行だけを拒み、次の行へ進む（§5）。
    const batch = createSimulatedBatchHost({
      ...common,
      pause: async () => {},
    });
    const result = await batch.run(request(p, [1, 2], 0), () => {});
    expect(result.stoppedAt).toBe(null);
    expect(
      result.rows.map((row) => [row.row, row.outcome, row.reason]),
    ).toEqual([
      [1, "refused", "tagged_out"],
      [2, "ok", null],
    ]);
    expect(simulation.values.get("Sample.Loop1.MODE")).toBeUndefined();
    expect(simulation.values.get("Sample.Loop2.MODE")?.value.value).toBe(1);
  });
});
