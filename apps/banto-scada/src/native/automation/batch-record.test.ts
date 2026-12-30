import { describe, expect, it } from "vitest";
import {
  batchResultText,
  investigationSteps,
  otherHubText,
  sentValueText,
  type AutomationBatch,
} from "./batch-record";

const kept = (
  state: AutomationBatch["batch"]["state"],
  reason?: string,
  sentAtMs?: number,
  sending = false,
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
    outcome: "succeeded",
    writes: 0,
    correlationId: "run",
  },
  batch: {
    runId: "run",
    command: "c",
    contractVersion: "v",
    resend: false,
    recordName: "r",
    batchId: 1,
    storedAtMs: 1,
    sentAtMs,
    sending,
    state,
    changes: 0,
    tries: 1,
    reason,
  },
});

describe("バッチ記録の控え", () => {
  it("送ったか分からないときだけ、調べ方を出す", () => {
    const lost = investigationSteps(kept("held", "batch_answer_lost", 2));
    expect(lost.join()).toContain("応答喪失を報告");
    const reported = investigationSteps(
      kept("held", "batch_result_unknown", 2),
    );
    expect(reported).toHaveLength(lost.length);
    expect(reported.join()).not.toContain("応答喪失を報告");
    for (const other of [
      kept("held", "batch_duplicate"),
      kept("not_recorded", "db_busy", 2),
      kept("recorded", undefined, 2),
      kept("waiting", undefined, 2),
    ])
      expect(investigationSteps(other)).toEqual([]);
  });

  it("送り直しを認めた版では、Hub に調査を登録させない", () => {
    const auto = (reason: string, sentAtMs?: number) => {
      const shown = kept("held", reason, sentAtMs);
      return { ...shown, batch: { ...shown.batch, resend: true } };
    };
    const changed = auto("db_contract_changed", 2);
    const steps = investigationSteps(changed).join();
    expect(steps).toContain("使いません");
    expect(steps).not.toContain("調査を登録」を押します");
    expect(steps).not.toContain("DB 登録受付を再開します");
    expect(batchResultText(changed)).toContain("分からないまま");
    expect(batchResultText(changed)).not.toContain("受付");
    expect(otherHubText(changed, "hub-b")).not.toContain("調査を登録");
    // DB にあるのは別の中身の行なので、送った分は入っていない。
    const differs = auto("batch_duplicate_differs", 2);
    expect(investigationSteps(differs)).toEqual([]);
    expect(batchResultText(differs)).toContain("入っていません");
    expect(batchResultText(auto("batch_duplicate_unverified"))).toContain(
      "比べられない",
    );
  });

  it("送った Hub で調べさせ、別の Hub につながっていれば止める", () => {
    const lost = kept("held", "batch_answer_lost", 2);
    expect(investigationSteps(lost).join()).toContain("hub-a");
    expect(otherHubText(lost, "hub-a")).toBeNull();
    expect(otherHubText(lost)).toBeNull();
    expect(otherHubText(lost, "hub-b")).toContain("hub-b");
    const unknown = { ...lost, hubId: undefined };
    expect(investigationSteps(unknown)).toEqual([]);
    expect(otherHubText(unknown, "hub-b")).toContain("分かりません");
    expect(otherHubText(kept("waiting", "db_busy"), "hub-b")).toBeNull();
  });

  it("実行が成功でも、DB に記録したと言うのは記録した後だけ", () => {
    const text = (...of: Parameters<typeof kept>) =>
      batchResultText(kept(...of));
    expect(text("recorded", undefined, 2)).toContain("DB に記録しました");
    expect(text("waiting")).toContain("まだ記録していません");
    expect(text("waiting", "db_busy")).toContain("まだ記録していません");
    // 送った後は、答えを台帳に書くまで、DB に行があることもある。
    expect(text("waiting", "db_busy", 2, true)).toContain("確定していません");
    expect(text("waiting", "db_busy", 2, true)).not.toContain(
      "記録していません",
    );
    // 結果不明のまま、もう一度送ると管理者が決めたもの。
    expect(text("waiting", "batch_answer_lost", 2)).toContain(
      "もう一度送ります",
    );
    expect(text("held", "batch_held_by_user")).toContain("管理者が保留");
    expect(text("held", "batch_held_by_user", 2)).toContain("分かりません");
    expect(text("held", "batch_columns_changed")).toContain("列が控えたとき");
    expect(text("dropped", "batch_duplicate")).toContain("記録していません");
    expect(text("dropped", "batch_answer_lost", 2)).toContain("分かりません");
    expect(text("held", "batch_duplicate")).toContain("DB にある値とは違う");
    expect(text("held", "db_invalid_request")).toContain("保留");
    expect(text("held", "batch_answer_lost", 2)).toContain("分かりません");
    expect(text("not_recorded", "db_busy", 2)).toContain("記録していません");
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
