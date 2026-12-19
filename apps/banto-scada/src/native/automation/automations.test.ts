import { describe, expect, it } from "vitest";
import type { Automation } from "../../lib/automations";
import {
  automationBadge,
  automationErrorText,
  automationIssues,
  automationRows,
  createAutomationHost,
  executionText,
  nextSnapshot,
  orphanExecutions,
  runChange,
  runOutcomeText,
  triggerText,
  type AutomationSnapshot,
  type AutomationStatus,
  type OpenExecution,
  type RunRecord,
} from "./automations";

const automation = (
  id: string,
  over: Partial<Automation> = {},
): Automation => ({
  id,
  name: `処理 ${id}`,
  enabled: true,
  trigger: { kind: "risingEdge", tag: `REQ.${id}` },
  handshake: { done: `DONE.${id}`, requestOffTimeoutMs: 30_000 },
  action: { kind: "write", target: "T", value: { constant: 1 } },
  ...over,
});
const open = (
  id: string,
  over: Partial<OpenExecution> = {},
): OpenExecution => ({
  runId: `run-${id}`,
  automationId: id,
  automationName: `処理 ${id}`,
  revision: 1,
  hubId: "hub",
  tags: { request: `REQ.${id}`, done: `DONE.${id}` },
  state: "running",
  startedAtMs: 1,
  updatedAtMs: 2,
  ...over,
});
const run = (id: string, over: Partial<RunRecord> = {}): RunRecord => ({
  seq: 1,
  id: `run-${id}`,
  automationId: id,
  automationName: `処理 ${id}`,
  revision: 1,
  triggerValue: 1,
  triggeredAtMs: 1,
  outcome: "uncertain",
  writes: 1,
  correlationId: `run-${id}`,
  ...over,
});
const status = (over: Partial<AutomationStatus> = {}): AutomationStatus => ({
  applied: {
    revision: 1,
    appliedAtMs: 1,
    appliedBy: "chief",
    hubId: "hub",
    projectId: "p",
    projectDigest: "d",
    automations: [automation("a"), automation("b")],
  },
  onAppliedHub: true,
  openExecutions: [],
  stopped: [],
  standingRequests: [],
  uncertainRuns: [],
  ...over,
});
const loaded = (value: AutomationStatus): AutomationSnapshot => ({
  kind: "loaded",
  status: value,
  stale: null,
});
const kinds = (value: AutomationStatus) =>
  automationIssues(value).map((issue) => issue.kind);
const stopped = (id: string, over = {}) => ({
  automationId: id,
  automationName: `処理 ${id}`,
  stoppedAtMs: 3,
  starts: 60,
  ...over,
});

describe("what to check", () => {
  it("lists every kind, the gravest first", () => {
    const value = status({
      onAppliedHub: false,
      openExecutions: [
        open("a", {
          state: "done",
          resultWrite: "accepted",
          requestLateAtMs: 5,
        }),
        open("b", { state: "clear_failed", reason: "still_on" }),
        open("c", { state: "uncertain", reason: "transport" }),
      ],
      stopped: [stopped("b")],
      standingRequests: [
        {
          automationId: "d",
          automationName: "処理 d",
          requestTag: "REQ.d",
          reason: "not_seen_off",
        },
      ],
      // The open execution's own run is told once.
      uncertainRuns: [run("c"), run("e")],
    });
    expect(kinds(value)).toEqual([
      "clearFailed",
      "uncertain",
      "uncertain",
      "otherHub",
      "stopped",
      "requestLate",
      "standing",
    ]);
    const badge = automationBadge(loaded(value))!;
    expect(badge.variant).toBe("danger");
    expect(badge.label).toBe(
      "自動: 後始末の失敗 1・結果不明 2・別の Hub・止まった処理 1・要求が落ちない 1・受けていない要求 1",
    );
    expect(automationIssues(value)[0].text).toContain("0 を書いても 1 のまま");
    expect(automationIssues(value)[0].action).toEqual({
      kind: "cleanup",
      requestTag: "REQ.b",
      runId: "run-b",
      name: "処理 b",
    });
  });

  it("tells an answer that was not given as unknown, but not one given or being cleared", () => {
    for (const state of ["done", "ng"] as const) {
      for (const resultWrite of ["rejected", "unknown"] as const)
        expect(
          kinds(
            status({ openExecutions: [open("a", { state, resultWrite })] }),
          ),
        ).toEqual(["uncertain"]);
      for (const resultWrite of ["unsent", "sending", "accepted"] as const)
        expect(
          kinds(
            status({ openExecutions: [open("a", { state, resultWrite })] }),
          ),
        ).toEqual([]);
    }
    const clearing = open("a", {
      state: "clearing",
      resultWrite: "unknown",
      requestLateAtMs: 5,
    });
    expect(kinds(status({ openExecutions: [clearing] }))).toEqual([]);
  });

  it("says who stopped it, or the limit", () => {
    const texts = automationIssues(
      status({ stopped: [stopped("a"), stopped("b", { stoppedBy: "chief" })] }),
    ).map((issue) => issue.text);
    expect(texts[0]).toContain("1 分に 60 回");
    expect(texts[1]).toBe("chief が止めました。");
  });
});

describe("the top bar", () => {
  it("is shown only on the server's terminal, once something is applied", () => {
    expect(automationBadge({ kind: "loading" })).toBeNull();
    expect(automationBadge({ kind: "absent" })).toBeNull();
    expect(automationBadge(loaded(status({ applied: undefined })))).toBeNull();
    const quiet = status();
    quiet.applied!.automations[1].enabled = false;
    expect(automationBadge(loaded(quiet))).toMatchObject({
      variant: "neutral",
      label: "自動 1",
    });
  });

  it("does not show an old state as the present one", () => {
    const before = loaded(status());
    const lost = nextSnapshot(before, { error: { code: "record_failed" } });
    expect(lost).toMatchObject({ kind: "loaded" });
    expect(automationBadge(lost)).toMatchObject({
      variant: "danger",
      label: "自動: 確かめられません",
    });
    expect(nextSnapshot({ kind: "loading" }, { error: "x" }).kind).toBe(
      "failed",
    );
    expect(nextSnapshot(before, { error: { code: "not_embedded" } })).toEqual({
      kind: "absent",
    });
    expect(nextSnapshot(lost, { status: status() })).toEqual(before);
  });
});

describe("the rows", () => {
  it("shows a stop by the id or the request tag", () => {
    const value = status({
      stopped: [stopped("a"), stopped("old", { requestTag: "REQ.b" })],
      openExecutions: [open("b"), open("gone")],
    });
    const rows = automationRows(value);
    expect(rows.map((row) => row.stopped)).toEqual([true, true]);
    expect(rows[0].state).toBe("止まっています");
    expect(rows[1].state).toBe("止まっています。受付中の 1 回: 処理中");
    expect(orphanExecutions(value).map((row) => row.runId)).toEqual([
      "run-gone",
    ]);
  });

  it("says why an automation does not run", () => {
    const state = (over: Partial<AutomationStatus>) =>
      automationRows(status(over))[0].state;
    expect(state({})).toBe("合図を待っています");
    expect(state({ onAppliedHub: undefined })).toBe("Hub の接続待ち");
    expect(state({ onAppliedHub: false })).toBe("動きません（別の Hub）");
  });

  it("puts triggers, executions and runs in words", () => {
    expect(triggerText({ kind: "timer", periodMs: 1500 })).toBe("1.5 秒ごと");
    expect(triggerText({ kind: "timer", at: "06:30" })).toBe("毎日 06:30");
    expect(
      executionText(
        open("a", { state: "done", resultWrite: "unsent", requestLostAtMs: 1 }),
      ),
    ).toContain("応答は返しません");
    expect(
      runOutcomeText(
        run("a", { outcome: "skipped", reason: "previous_run_not_finished" }),
      ),
    ).toBe("実行せず（前の実行が終わっていない）");
    expect(
      runOutcomeText(run("a", { outcome: "succeeded", closeNote: "cleared" })),
    ).toBe("成功");
  });
});

describe("the changes", () => {
  it("sends what the row shows", async () => {
    const calls: unknown[] = [];
    const host = createAutomationHost(async (command, args) => {
      calls.push([command, args]);
      return false as never;
    });
    await runChange(host, { kind: "stop", automationId: "a", name: "A" });
    expect(
      await runChange(host, { kind: "resume", automationId: "a", name: "A" }),
    ).toContain("止まっていませんでした");
    await runChange(host, {
      kind: "cleanup",
      requestTag: "REQ",
      runId: "r",
      name: "A",
    });
    expect(calls).toEqual([
      ["server_automation_stop", { automationId: "a" }],
      ["server_automation_resume", { automationId: "a" }],
      ["server_automation_cleanup_retry", { requestTag: "REQ", runId: "r" }],
    ]);
  });

  it("does not claim an unknown answer did nothing", () => {
    expect(automationErrorText("change", "lost")).toContain("確かめられません");
    expect(automationErrorText("change", "unauthorized")).toContain(
      "変更していません",
    );
  });
});
