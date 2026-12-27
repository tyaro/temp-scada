import { describe, expect, it } from "vitest";
import {
  batchResultText,
  investigationSteps,
  otherHubText,
  sentValueText,
  type AutomationBatch,
} from "./batch-record";

const kept = (
  outcome: AutomationBatch["run"]["outcome"],
  reason?: string,
  sentAtMs?: number,
): AutomationBatch => ({
  sourceId: "server",
  hubId: "hub-a",
  run: {
    seq: 1,
    id: "run",
    automationId: "a",
    automationName: "A",
    revision: 1,
    triggeredAtMs: 1,
    outcome,
    writes: 0,
    correlationId: "run",
    reason,
  },
  batch: {
    runId: "run",
    command: "c",
    contractVersion: "v",
    recordName: "r",
    batchId: 1,
    storedAtMs: 1,
    sentAtMs,
  },
});

describe("バッチ記録の控え", () => {
  it("送ったか分からないときだけ、調べ方を出す", () => {
    const lost = investigationSteps(kept("uncertain", "batch_answer_lost", 2));
    expect(lost.join()).toContain("応答喪失を報告");
    const reported = investigationSteps(
      kept("uncertain", "batch_result_unknown", 2),
    );
    expect(reported).toHaveLength(lost.length);
    expect(reported.join()).not.toContain("応答喪失を報告");
    for (const other of [
      kept("uncertain", "interrupted"),
      kept("failed", "db_busy", 2),
      kept("succeeded", undefined, 2),
      kept("running", undefined, 2),
    ])
      expect(investigationSteps(other)).toEqual([]);
  });

  it("送った Hub で調べさせ、別の Hub につながっていれば止める", () => {
    const lost = kept("uncertain", "batch_answer_lost", 2);
    expect(investigationSteps(lost).join()).toContain("hub-a");
    expect(otherHubText(lost, "hub-a")).toBeNull();
    expect(otherHubText(lost)).toBeNull();
    expect(otherHubText(lost, "hub-b")).toContain("hub-b");
    const unknown = { ...lost, hubId: undefined };
    expect(investigationSteps(unknown)).toEqual([]);
    expect(otherHubText(unknown, "hub-b")).toContain("分かりません");
    expect(otherHubText(kept("failed", "db_busy", 2), "hub-b")).toBeNull();
  });

  it("重複は、今回送った値と DB の値を分ける", () => {
    expect(batchResultText(kept("failed", "batch_duplicate", 2))).toContain(
      "DB にある値とは違う",
    );
    expect(batchResultText(kept("failed", "db_busy", 2))).toContain(
      "記録していません",
    );
    expect(batchResultText(kept("uncertain", "interrupted"))).toContain(
      "記録されていません",
    );
  });

  it("送った JSON の値をそのまま見せる", () => {
    expect([true, "12.50", 0, null].map(sentValueText)).toEqual([
      "true",
      "12.50",
      "0",
      "null",
    ]);
  });
});
