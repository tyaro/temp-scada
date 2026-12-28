import { describe, expect, it } from "vitest";
import type { Automation } from "../../lib/automations";
import {
  applyAnswerMessage,
  applyBlocked,
  applyComparison,
  applyDiff,
  applyErrorMessage,
  automationApplyPort,
  readErrorText,
  reappliesBatches,
  type ApplyView,
  type AutomationApplyError,
} from "./automation-apply";
import type { AutomationStatus, OpenExecution } from "./automations";

const automation = (
  id: string,
  over: Partial<Automation> = {},
): Automation => ({
  id,
  name: `処理 ${id}`,
  enabled: true,
  trigger: { kind: "risingEdge", tag: `REQ.${id}` },
  action: { kind: "write", target: "T", value: { constant: 1 } },
  ...over,
});
const applied = (
  automations: Automation[],
  projectId = "p",
): NonNullable<AutomationStatus["applied"]> => ({
  revision: 3,
  appliedAtMs: 1,
  appliedBy: "chief",
  hubId: "hub",
  projectId,
  projectDigest: "old",
  automations,
});
const view = (
  saved: Automation[],
  status: Partial<AutomationStatus> = {},
): ApplyView => ({
  status: {
    hubId: "hub",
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
    ...status,
  },
  saved: {
    kind: "saved",
    saved: { projectId: "p", projectDigest: "new", automations: saved },
  },
});
const execution: OpenExecution = {
  runId: "r",
  automationId: "a",
  automationName: "前の処理",
  revision: 2,
  hubId: "hub",
  tags: { request: "REQ.a", done: "DONE.a" },
  state: "done",
  startedAtMs: 1,
  updatedAtMs: 1,
};

describe("what is applied against what is saved", () => {
  it("names the added, changed and removed, whatever the order of the fields", () => {
    const a = automation("a");
    const reordered = Object.fromEntries(
      Object.entries(a).reverse(),
    ) as unknown as Automation;
    expect(
      applyDiff(
        [a, automation("b"), automation("c")],
        [reordered, automation("b", { enabled: false }), automation("d")],
      ),
    ).toEqual({
      added: ["処理 d"],
      changed: ["処理 b"],
      removed: ["処理 c"],
      enabled: 2,
    });
  });

  it("compares by the automations, not by the file", () => {
    const rows = [automation("a")];
    const of = (status: Partial<AutomationStatus>, saved = rows) =>
      applyComparison(view(saved, status));
    expect(of({})).toBe("notApplied");
    expect(of({ applied: applied(rows), onAppliedHub: true })).toBe("same");
    expect(of({ applied: applied(rows) })).toBe("same");
    expect(of({ applied: applied(rows) }, [])).toBe("differs");
    expect(of({ applied: applied(rows), onAppliedHub: false })).toBe(
      "otherHub",
    );
    expect(of({ applied: applied(rows, "q"), onAppliedHub: false })).toBe(
      "otherProject",
    );
  });

  it("offers an apply only when it would change something", () => {
    const rows = [automation("a")];
    expect(applyBlocked(null)).not.toBeNull();
    expect(applyBlocked(view([]))).toBe("適用する処理がありません");
    expect(applyBlocked(view(rows))).toBeNull();
    expect(applyBlocked(view(rows, { applied: applied(rows) }))).toBe(
      "適用済みと同じです",
    );
    // What the apply took of the DB Command may be another by now.
    const batch = [
      automation("a", {
        action: {
          kind: "batchRecord",
          command: "batch_log",
          batchId: "LOT",
          values: [{ column: "a", tag: "V" }],
        },
      }),
    ];
    const same = view(batch, { applied: applied(batch) });
    expect(applyBlocked(same)).toBeNull();
    expect(reappliesBatches(same)).toBe(true);
    expect(reappliesBatches(view(batch))).toBe(false);
    expect(
      applyBlocked({ ...same, status: { ...same.status, hubId: undefined } }),
    ).toContain("Hub につながっていない");
    // Removing every automation, and applying for the Hub of now.
    expect(applyBlocked(view([], { applied: applied(rows) }))).toBeNull();
    expect(
      applyBlocked(view(rows, { applied: applied(rows), onAppliedHub: false })),
    ).toBeNull();
    // Nothing to confirm as the target without a Hub.
    expect(applyBlocked(view(rows, { hubId: undefined }))).toContain(
      "Hub につながっていない",
    );
    const refused: ApplyView = {
      ...view(rows),
      saved: { kind: "refused", reason: "notRead" },
    };
    expect(applyComparison(refused)).toBeNull();
    expect(applyBlocked(refused)).toContain("読めていません");
  });
});

describe("the answers", () => {
  it("says an apply, and what goes on with the older definition", () => {
    const answer = (openExecutions: OpenExecution[]) =>
      applyAnswerMessage({
        kind: "applied",
        applied: { revision: 4, hubId: "hub", warnings: [], openExecutions },
      });
    expect(answer([])).toEqual({
      tone: "success",
      text: "版 4 を適用しました。",
    });
    expect(answer([execution]).text).toContain("受付中の実行 1 件");
  });

  it("says that nothing was applied for every refusal", () => {
    const server = { code: "hub_unreachable", message: "x" };
    const errors: AutomationApplyError[] = [
      { kind: "invalid", message: "重複" },
      { kind: "types", message: "カタログにタグがありません: A", hubId: "h" },
      { kind: "hub", error: server },
      { kind: "reserved", tags: [{ tag: "REQ.a", execution }] },
      { kind: "superseded", revision: 5 },
      { kind: "hubChanged", hubId: "hub-2" },
      { kind: "hubChanged" },
      { kind: "ledger", error: { code: "record_failed", message: "x" } },
    ];
    const texts = errors.map(
      (error) => applyAnswerMessage({ kind: "rejected", error }).text,
    );
    for (const text of texts) expect(text).toContain("適用していません");
    expect(texts[1]).toContain("カタログにタグがありません: A");
    expect(texts[2]).toContain("hub_unreachable");
    expect(texts[3]).toContain("REQ.a（前の処理）");
    expect(texts[4]).toContain("版 5");
    expect(texts[5]).toContain("今の Hub: hub-2");
    expect(
      applyAnswerMessage({ kind: "refused", reason: "projectChanged" }).text,
    ).toContain("適用していません");
  });

  it("does not claim that nothing was applied without an answer", () => {
    const lost = applyErrorMessage({ code: "server_stopped", message: "x" });
    expect(lost.text).toContain("確かめられません（server_stopped）");
    expect(lost.text).not.toContain("適用していません");
    expect(applyErrorMessage("forbidden").text).toContain("管理者");
    expect(readErrorText({ code: "not_embedded", message: "x" })).toContain(
      "server を動かす端末",
    );
  });
});

it("sends only the file, its digest and the revision shown", async () => {
  const sent: unknown[] = [];
  const port = automationApplyPort(async (command, args) => {
    sent.push([command, args]);
    return command;
  });
  expect(await port.read(7)).toEqual({
    status: "server_automations",
    saved: "server_automations_saved",
  });
  await port.apply(7, "d", 3, "hub");
  expect(sent).toEqual([
    ["server_automations", undefined],
    ["server_automations_saved", { fileId: 7 }],
    [
      "server_automations_apply",
      { fileId: 7, projectDigest: "d", revision: 3, hubId: "hub" },
    ],
  ]);
});
