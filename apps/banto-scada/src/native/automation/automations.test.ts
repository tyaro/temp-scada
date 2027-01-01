import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Automation } from "../../lib/automations";
import {
  ANSWER_TIMEOUT_MS,
  MAX_UNANSWERED,
  automationBadge,
  automationErrorText,
  automationIssues,
  automationRows,
  createAutomationHost,
  createReader,
  executionText,
  nextSnapshot,
  orphanExecutions,
  runChange,
  rowPlace,
  runOutcomeText,
  stillAsked,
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
  batches: {
    keepsChanges: true,
    sending: { kind: "allowed" },
    limit: 10_000,
    lines: [],
  },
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
  stopId: `stop-${id}`,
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

  it("tells a clean-up that is still being retried 30 s after the request fell", () => {
    const value = status({
      openExecutions: [
        open("a", {
          state: "clearing",
          requestFellAtMs: 1_000,
          reason: "write_failed",
        }),
      ],
    });
    expect(automationIssues(value, 30_999)).toEqual([]);
    const [issue] = automationIssues(value, 31_000);
    expect(issue.kind).toBe("clearing");
    expect(issue.text).toContain("Hub が PLC へ書けなかった");
    expect(issue.action).toBeUndefined();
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
    expect(nextSnapshot(lost, { value: status() })).toEqual(before);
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

  it("keeps an execution of other tags apart, also under the same id", () => {
    const before = open("a", {
      runId: "run-before",
      state: "done",
      resultWrite: "accepted",
      tags: { request: "OLD", done: "OLD.DONE" },
    });
    const value = status({ openExecutions: [before, open("a")] });
    expect(automationRows(value)[0].state).toBe("処理中");
    expect(orphanExecutions(value)).toEqual([before]);
    const errorCode = open("a", {
      tags: { ...open("a").tags, errorCode: "CODE" },
    });
    expect(
      orphanExecutions(status({ openExecutions: [errorCode] })),
    ).toHaveLength(1);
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

describe("a batch record", () => {
  const batchRow = automation("a", {
    action: { kind: "batchRecord", command: "c", batchId: "LOT", values: [] },
  });
  const status = (over: Partial<AutomationStatus>): AutomationStatus => ({
    applied: {
      revision: 1,
      appliedAtMs: 1,
      appliedBy: "x",
      hubId: "hub",
      projectId: "p",
      projectDigest: "d",
      automations: [batchRow],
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
    },
    ...over,
  });
  const issueOf = (over: Partial<AutomationStatus>) =>
    automationIssues(status(over))[0];

  it("says what is not known of the database, not of the equipment", () => {
    const lost = issueOf({
      uncertainRuns: [
        run("a", { reason: "batch_answer_lost", batchSent: true }),
      ],
    });
    expect(lost.text).toContain("DB に記録されたか分かりません（Hub の答えを");
    expect(lost.text).toContain("動いたまま");
    expect(lost.text).not.toContain("設備");
    expect(lost.batch).toEqual({ runId: "run-a", sent: true });
    const reported = issueOf({
      openExecutions: [
        open("a", {
          state: "uncertain",
          reason: "batch_result_unknown",
          batchSent: true,
        }),
      ],
    });
    expect(reported.text).toContain("受付は止まっています。");
    expect(reported.text).toContain("REQ.a が落ちるのを待っています");
    expect(reported.batch).toEqual({ runId: "run-a", sent: true });
  });

  it("knows a batch that was never sent", () => {
    const stored = issueOf({
      uncertainRuns: [run("a", { reason: "interrupted", batchSent: false })],
    });
    expect(stored.text).toContain("記録されていません");
    expect(stored.batch?.sent).toBe(false);
    // The server says of which it is, whatever is applied now.
    const write = issueOf({
      uncertainRuns: [run("a", { reason: "interrupted" })],
    });
    expect(write.text).toContain("設備の値");
    expect(write.batch).toBeUndefined();
  });

  it("puts the reasons into words", () => {
    const text = (reason: string) =>
      runOutcomeText(run("a", { outcome: "failed", reason }));
    expect(text("db_registration_stopped")).toBe(
      "失敗（Hub の DB 登録受付が止まっている）",
    );
    expect(text("db_other")).toBe("失敗（Hub が DB への登録を断った: other）");
  });
});

describe("the changes", () => {
  it("sends what the row shows", async () => {
    const calls: unknown[] = [];
    const host = createAutomationHost(async (command, args) => {
      calls.push([command, args]);
      return false as never;
    });
    await runChange(host, {
      kind: "stop",
      automationId: "a",
      name: "A",
      revision: 1,
    });
    expect(
      await runChange(host, {
        kind: "resume",
        automationId: "a",
        name: "A",
        confirmed: { revision: 1, stops: [] },
      }),
    ).toContain("止まっていませんでした");
    await runChange(host, {
      kind: "cleanup",
      requestTag: "REQ",
      runId: "r",
      name: "A",
    });
    expect(calls).toEqual([
      ["server_automation_stop", { automationId: "a" }],
      [
        "server_automation_resume",
        { automationId: "a", confirmed: { revision: 1, stops: [] } },
      ],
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

describe("what a confirmation was about", () => {
  const place = rowPlace("b");
  const value = status({
    stopped: [stopped("old", { requestTag: "REQ.b" }), stopped("x")],
  });
  const change = automationRows(value)[1].change;

  it("names the definition and every stop the resume drops", () => {
    expect(change).toEqual({
      kind: "resume",
      automationId: "b",
      name: "処理 b",
      confirmed: {
        revision: 1,
        stops: ["stop-old"],
      },
    });
    expect(stillAsked(value, place, change)).toBe(true);
  });

  it("is over once the definition or the stop is another one", () => {
    const applied = { ...value.applied!, revision: 2 };
    expect(stillAsked({ ...value, applied }, place, change)).toBe(false);
    const again = [stopped("old", { requestTag: "REQ.b", stopId: "stop-2" })];
    expect(stillAsked({ ...value, stopped: again }, place, change)).toBe(false);
    expect(stillAsked({ ...value, stopped: [] }, place, change)).toBe(false);
  });
});

describe("a read without an answer", () => {
  beforeEach(() => void vi.useFakeTimers());
  afterEach(() => void vi.useRealTimers());
  function held() {
    const answers: ((value: string) => void)[] = [];
    const heard: unknown[] = [];
    const reader = createReader<string>(
      () => new Promise((done) => answers.push(done)),
      (answer) => heard.push("value" in answer ? answer.value : "none"),
    );
    return { answers, heard, reader };
  }
  const flush = () => vi.advanceTimersByTimeAsync(0);

  it("is told once the time is over, and its late answer is not taken", async () => {
    const { answers, heard, reader } = held();
    reader.ask();
    await vi.advanceTimersByTimeAsync(ANSWER_TIMEOUT_MS - 1);
    expect(heard).toEqual([]);
    expect(reader.waiting()).toBe(true);
    await vi.advanceTimersByTimeAsync(1);
    expect(heard).toEqual(["none"]);
    expect(reader.waiting()).toBe(false);
    reader.ask();
    answers[0]("late");
    await flush();
    expect(heard).toEqual(["none"]);
    answers[1]("now");
    await flush();
    expect(heard).toEqual(["none", "now"]);
    await vi.advanceTimersByTimeAsync(ANSWER_TIMEOUT_MS);
    expect(heard).toEqual(["none", "now"]);
  });

  it("is not asked again without end, and is once one answers", async () => {
    const { answers, heard, reader } = held();
    for (let i = 0; i < MAX_UNANSWERED + 3; i += 1) {
      reader.ask();
      await vi.advanceTimersByTimeAsync(ANSWER_TIMEOUT_MS);
    }
    expect(answers).toHaveLength(MAX_UNANSWERED);
    expect(heard).toEqual(Array(MAX_UNANSWERED + 3).fill("none"));
    answers[0]("late");
    await flush();
    reader.ask();
    expect(answers).toHaveLength(MAX_UNANSWERED + 1);
    answers[MAX_UNANSWERED]("now");
    await flush();
    expect(heard.at(-1)).toBe("now");
  });

  it("takes only the answer of the last one asked", async () => {
    const { answers, heard, reader } = held();
    reader.ask();
    reader.ask();
    answers[0]("before");
    answers[1]("after");
    await flush();
    expect(heard).toEqual(["after"]);
    reader.ask();
    reader.cancel();
    answers[2]("cancelled");
    await vi.advanceTimersByTimeAsync(ANSWER_TIMEOUT_MS);
    expect(heard).toEqual(["after"]);
  });
});
