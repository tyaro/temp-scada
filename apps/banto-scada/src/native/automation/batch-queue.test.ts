import { describe, expect, it } from "vitest";
import {
  automationBadge,
  automationIssues,
  changeText,
  createAutomationHost,
  runChange,
  stillAsked,
  type AutomationStatus,
} from "./automations";
import {
  WAITS_LONG_MS,
  dropOf,
  dropPlace,
  heldText,
  holdOf,
  lineStateText,
  moveOf,
  resendOf,
  type BatchLine,
  type BatchQueue,
  type QueuedBatch,
} from "./batch-queue";

const NOW = 1_000_000_000;
const line = (over: Partial<BatchLine> = {}): BatchLine => ({
  hubId: "hub-1",
  command: "batch_log",
  contractVersion: "v-1",
  waiting: 1,
  neverSent: 1,
  held: 0,
  firstStoredAtMs: NOW - 1000,
  appliedVersion: "v-1",
  ...over,
});
const status = (over: Partial<BatchQueue> = {}): AutomationStatus => ({
  hubId: "HUB-1",
  applied: {
    revision: 3,
    appliedAtMs: 1,
    appliedBy: "chief",
    hubId: "HUB-1",
    projectId: "p",
    projectDigest: "d",
    automations: [],
  },
  onAppliedHub: true,
  openExecutions: [],
  stopped: [],
  standingRequests: [],
  uncertainRuns: [],
  batches: {
    keepsChanges: true,
    sending: { kind: "allowed" },
    limit: 10_000,
    lines: [],
    ...over,
  },
});
const queued = (
  over: Partial<QueuedBatch["batch"]> = {},
  resendTo: string | undefined = "v-1",
): QueuedBatch => ({
  automationName: "ロット",
  triggeredAtMs: 1,
  hubId: "hub-1",
  resendTo,
  batch: {
    runId: "run",
    command: "batch_log",
    contractVersion: "v-1",
    resend: false,
    recordName: "line_a",
    batchId: 42,
    storedAtMs: 1,
    sending: false,
    state: "held",
    changes: 4,
    tries: 1,
    reason: "batch_duplicate",
    ...over,
  },
});
const issues = (over: Partial<BatchQueue>) =>
  automationIssues(status(over), NOW).map((issue) => [issue.kind, issue.count]);
const stop = { id: "s", reason: "restored", stoppedAtMs: 1 } as const;

describe("待ち行列の、確かめること", () => {
  it("待っているだけなら、5 分を過ぎるまで出さない", () => {
    const old = NOW - WAITS_LONG_MS;
    expect(issues({ lines: [line()] })).toEqual([]);
    const lines = [line({ waiting: 7, firstStoredAtMs: old })];
    expect(issues({ lines })).toEqual([["batchWaiting", 7]]);
  });

  it("保留は、全部の件数を 1 つにまとめて出す", () => {
    const lines = [
      line({ held: 2, waiting: 0, firstStoredAtMs: undefined }),
      line({ held: 201, contractVersion: "v-0" }),
    ];
    expect(issues({ lines })).toEqual([["batchHeld", 203]]);
    const badge = automationBadge({
      kind: "loaded",
      status: status({ lines }),
      stale: null,
    });
    // 待ちの時刻は今の時計で見るので、保留の件数だけを確かめる。
    expect(badge?.label).toContain("バッチ保留 203");
    expect(badge?.variant).toBe("danger");
  });

  it("止まっていれば、待ちの長さに関わらず出す", () => {
    const stopped = { reason: "db_contract_changed", atMs: 1 };
    expect(issues({ lines: [line({ stopped })] })).toEqual([
      ["batchStopped", undefined],
    ]);
    // 何も控えていなくても、適用中の版なら新しいバッチが困る。
    const idle = { waiting: 0, neverSent: 0, firstStoredAtMs: undefined };
    expect(issues({ lines: [line({ ...idle, stopped })] })).toHaveLength(1);
    const before = line({ ...idle, stopped, appliedVersion: "v-2", held: 1 });
    expect(issues({ lines: [before] })).toEqual([["batchHeld", 1]]);
  });

  it("復元・照合の失敗・台帳の設定・満杯を出す", () => {
    expect(issues({ sending: { kind: "stopped", stop } })).toHaveLength(1);
    // 起動の直後や鍵が無いだけなら、困っていない。
    expect(issues({ sending: { kind: "notCompared" } })).toEqual([]);
    const error = "locked";
    const failed = automationIssues(
      status({ sending: { kind: "notCompared", error } }),
      NOW,
    );
    expect(failed[0].text).toContain(error);
    expect(failed[0].action).toBeUndefined();
    // バッチ記録を使っていなければ、台帳の設定は関係ない。
    expect(issues({ keepsChanges: false })).toEqual([]);
    expect(issues({ keepsChanges: false, lines: [line()] })).toHaveLength(1);
    expect(issues({ limit: 1, lines: [line()] })).toHaveLength(1);
  });
});

describe("列の様子", () => {
  const state = (over: Partial<BatchQueue>, of: Partial<BatchLine> = {}) => {
    const row = line(of);
    return lineStateText(status({ ...over, lines: [row] }), row);
  };
  it("送れると言うのは、止める理由が 1 つも無いときだけ", () => {
    expect(state({})).toBe("順番に送ります");
    for (const other of [
      state({}, { firstReason: "db_busy" }),
      state({}, { stopped: { reason: "db_schema_changed", atMs: 1 } }),
      state({}, { hubId: "hub-2" }),
      state({ keepsChanges: false }),
      state({ notSent: "batch_no_key" }),
      state({ sending: { kind: "stopped", stop } }),
      state({ sending: { kind: "notCompared" } }),
    ])
      expect(other).not.toContain("順番に送ります");
    expect(state({}, { hubId: "hub-2" })).toContain("hub-2");
    expect(state({ notSent: "batch_no_key" })).toContain("キー");
  });
});

describe("管理者の操作", () => {
  it("確かめたとおりのものを server へ送る", async () => {
    const calls: unknown[] = [];
    const host = createAutomationHost(async (command, args) => {
      calls.push([command, args]);
      return { moved: 3, held: 1 } as never;
    });
    const old = line({ appliedVersion: "v-2", neverSent: 4 });
    const now = status({ lines: [old] });
    const first = queued({ state: "waiting", runId: "head" });
    await runChange(host, resendOf(queued({}, "v-2"))!);
    await runChange(host, dropOf(queued()));
    await runChange(host, holdOf(old, { held: [], first: [first] })!);
    const moved = await runChange(host, moveOf(now, old)!);
    expect(moved).toContain("3 件");
    expect(moved).toContain("1 件は列が違う");
    const restored = automationIssues(
      status({ sending: { kind: "stopped", stop } }),
      NOW,
    );
    await runChange(host, restored[0].action!);
    const same = {
      hubId: "HUB-1",
      revision: 3,
      command: "batch_log",
      from: "v-1",
      to: "v-2",
    };
    expect(calls).toEqual([
      [
        "server_automation_batch_resend",
        { runId: "run", confirmed: { changes: 4, contractVersion: "v-2" } },
      ],
      ["server_automation_batch_drop", { runId: "run", changes: 4 }],
      ["server_automation_batch_hold", { runId: "head", changes: 4 }],
      ["server_automation_batches_move", { same }],
      ["server_automation_batch_sending_resume", { stopId: "s" }],
    ]);
  });

  it("同じ名前・番号でも、Hub と記録の名前で見分けられる", () => {
    const hubs = ["5e8a1c7d-2f4b-4a6c", "9b8a1c7d-2f4b-4a6c"];
    const rows = [
      { ...queued(), hubId: hubs[0] },
      { ...queued(), hubId: hubs[1] },
      { ...queued({ recordName: "line_b" }), hubId: hubs[0] },
    ];
    const changes = rows.map(dropOf);
    expect(new Set(changes.map((change) => change.name)).size).toBe(3);
    rows.forEach((row, index) => {
      const { confirm } = changeText(changes[index]);
      expect(confirm).toContain(row.hubId);
      expect(confirm).toContain(`記録の名前 ${row.batch.recordName}、`);
    });
    const moves = hubs.map((hubId) =>
      moveOf(status(), line({ hubId, appliedVersion: "v-2" })),
    );
    expect(changeText(moves[1]!).confirm).toContain(hubs[1]);
    expect(moves[0]!.name).not.toBe(moves[1]!.name);
  });

  it("別の版で送るときだけ、登録先を確かめさせる", () => {
    const text = (to: string) => changeText(resendOf(queued({}, to))!).confirm;
    expect(text("v-1")).not.toContain("登録先");
    expect(text("v-2")).toContain("登録先");
    expect(text("v-2")).toContain("v-2");
  });

  it("前に送った分が分からないことを、決める前に言う", () => {
    const sent = queued({ sentAtMs: 1, reason: "batch_answer_lost" });
    for (const change of [resendOf(sent)!, dropOf(sent)])
      expect(changeText(change).confirm).toContain("分かっていません");
    expect(heldText(sent)).toContain("分かりません");
    expect(changeText(dropOf(queued())).confirm).toContain(
      "DB に記録されません",
    );
  });

  it("できない操作は出さない", () => {
    const unfit = { ...queued(), resendTo: undefined };
    expect(resendOf(unfit)).toBeNull();
    expect(heldText(unfit)).toContain("列が違う");
    const head = (over: object) => ({ held: [], first: [queued(over)] });
    expect(holdOf(line(), head({ sending: true }))).toBeNull();
    expect(holdOf(line(), head({ contractVersion: "v-9" }))).toBeNull();
    expect(holdOf(line(), null)).toBeNull();
    const now = status();
    expect(moveOf(now, line())).toBeNull();
    expect(moveOf(now, line({ appliedVersion: undefined }))).toBeNull();
    const none = line({ appliedVersion: "v-2", neverSent: 0 });
    expect(moveOf(now, none)).toBeNull();
  });

  it("確かめている間に行が変わったら、古い確かめを続けない", () => {
    const now = status({ lines: [line({ held: 1 })] });
    const change = dropOf(queued());
    const at = dropPlace("run");
    const asked = (held: QueuedBatch[]) =>
      stillAsked(now, at, change, { held, first: [] });
    expect(asked([queued()])).toBe(true);
    expect(asked([queued({ changes: 5 })])).toBe(false);
    expect(asked([])).toBe(false);
  });
});
