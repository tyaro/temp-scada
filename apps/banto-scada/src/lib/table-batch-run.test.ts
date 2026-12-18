import { describe, expect, it } from "vitest";
import type { WriteResult } from "./operation";
import type { OperationWriteBatchRequest } from "./operation-batch";
import type { TableShape } from "./project";
import {
  allTableRows,
  applyBatchProgress,
  applyBatchResult,
  batchProgressText,
  batchRowText,
  batchRowTone,
  batchSummaryText,
  batchValueText,
  markBatchUnsent,
  normalizeSelection,
  plannedRows,
  toggleTableRow,
} from "./table-batch-run";

const EQ = { equipmentId: "e", slotName: "mode" };
const shape = {
  cells: [
    [{ text: "選択" }, { text: "機器" }],
    [{ text: "" }, { text: "", equipmentSlot: EQ }],
    [{ text: "区切り" }, { text: "" }],
    [{ text: "" }, { text: "", equipmentSlot: EQ }],
  ],
} as unknown as TableShape;

const ok: WriteResult = {
  outcome: "ok",
  reason: null,
  tag: "T",
  value: 1,
  auditId: 1,
  recordId: "r",
  unrecorded: false,
};
const refused = (reason: string): WriteResult => ({
  ...ok,
  outcome: "refused",
  reason,
  auditId: null,
});

const request = {
  rows: [
    { row: 1, equipmentId: "a", slotName: "mode", expectedValue: 1 },
    { row: 3, equipmentId: "b", slotName: "mode", expectedValue: 1 },
  ],
} as OperationWriteBatchRequest;
const planned = () =>
  plannedRows([
    {
      row: 1,
      equipmentId: "a",
      code: "TIC-01",
      name: "",
      buttonLabel: "MAN",
      value: 1,
      blocked: null,
    },
    {
      row: 2,
      equipmentId: "x",
      code: "XX-01",
      name: "",
      buttonLabel: null,
      value: null,
      blocked: "unknown_slot",
    },
    {
      row: 3,
      equipmentId: "b",
      code: "TIC-02",
      name: "",
      buttonLabel: "MAN",
      value: 1,
      blocked: null,
    },
  ]);

describe("table selection", () => {
  it("toggles only selectable rows in table order", () => {
    expect(toggleTableRow(shape, [], 3)).toEqual([3]);
    expect(toggleTableRow(shape, [3], 1)).toEqual([1, 3]);
    expect(toggleTableRow(shape, [1, 3], 1)).toEqual([3]);
    expect(toggleTableRow(shape, [3], 0)).toEqual([3]);
    expect(toggleTableRow(shape, [3], 2)).toEqual([3]);
    expect(allTableRows(shape)).toEqual([1, 3]);
    expect(normalizeSelection(shape, [3, 9, 1, 1, 0])).toEqual([1, 3]);
  });
});

describe("batch row views", () => {
  it("shows planned and blocked rows before running", () => {
    const rows = planned();
    expect(rows.map((row) => batchRowText(row))).toEqual([
      "送る",
      "書けない",
      "送る",
    ]);
    expect(batchRowText(rows[1]!, "unknown_slot")).toBe(
      "書けない: 項目が見つかりません",
    );
    expect(batchRowTone(rows[1]!)).toBe("warn");
    expect(rows.map((row) => batchValueText(row))).toEqual([
      "MAN（1）",
      "—",
      "MAN（1）",
    ]);
  });

  it("follows progress and lets the answer decide", () => {
    let rows = planned();
    rows = applyBatchProgress(rows, request, {
      index: 0,
      total: 2,
      row: 1,
      result: null,
    });
    expect(rows[0]!.state.kind).toBe("sending");
    expect(batchProgressText(rows, request)).toBe("1 / 2 行目を送っています");
    rows = applyBatchProgress(rows, request, {
      index: 0,
      total: 2,
      row: 1,
      result: ok,
    });
    expect(batchRowText(rows[0]!)).toBe("書込みました");
    expect(batchProgressText(rows, request)).toBe("1 / 2 行を終えました");
    // 答えが正: 進み具合が ok でも答えの結果に替える。
    const answer = {
      reason: null,
      stoppedAt: 3,
      rows: [
        { row: 1, ...refused("auth_changed") },
        { row: 3, ...refused("batch_aborted") },
      ],
    };
    rows = applyBatchResult(rows, request, answer);
    expect(rows.map((row) => batchRowTone(row))).toEqual([
      "warn",
      "warn",
      "warn",
    ]);
    expect(batchRowText(rows[2]!)).toBe(
      "送っていません: 一括を途中で止めたので送っていません",
    );
    // 確定した行は遅れて届いた進み具合で変えない。
    expect(
      applyBatchProgress(rows, request, {
        index: 0,
        total: 2,
        row: 1,
        result: ok,
      }),
    ).toEqual(rows);
    expect(batchSummaryText(rows, answer)).toBe(
      "TIC-02 で止めました。残りは送っていません",
    );
  });

  it("names the tag of a tagged_out row (#315 T2b)", () => {
    const tag = {
      id: "tag-1",
      projectId: "p",
      equipmentId: "a",
      equipmentCode: "TIC-01",
      placedBy: "山田",
      placedBySource: "verified" as const,
      placedById: "h-yamada",
      placedAtMs: Date.UTC(2026, 11, 8, 1, 2, 3),
      placedFrom: { id: "t-b", name: "B 端末" },
      reason: "点検中",
      targets: [],
    };
    let rows = planned();
    rows = applyBatchProgress(rows, request, {
      index: 0,
      total: 2,
      row: 1,
      result: { ...refused("tagged_out"), taggedOut: tag },
    });
    expect(batchRowText(rows[0]!)).toMatch(
      /^送っていません: 操作禁止の札が掛かっています（山田・.+・点検中）$/,
    );
    rows = applyBatchProgress(planned(), request, {
      index: 0,
      total: 2,
      row: 1,
      result: { ...refused("tag_unknown"), tagUnknownCause: "not_registered" },
    });
    expect(batchRowText(rows[0]!)).toBe(
      "送っていません: 札を確かめられないため書けません（理由: この端末は scada-server に未登録）",
    );
  });

  it("ignores progress of another batch (#475 owner)", () => {
    const rows = planned();
    // 行数の違う一括・要求に無い行・番号のずれは捨てる。
    for (const progress of [
      { index: 0, total: 3, row: 1, result: ok },
      { index: 0, total: 2, row: 5, result: ok },
      { index: 1, total: 2, row: 1, result: ok },
    ])
      expect(applyBatchProgress(rows, request, progress)).toEqual(rows);
  });

  it("marks rows missing from the answer as unknown", () => {
    const rows = applyBatchResult(planned(), request, {
      reason: null,
      stoppedAt: null,
      rows: [{ row: 1, ...ok }],
    });
    expect(rows[2]!.state.kind).toBe("unknown");
    expect(batchRowTone(rows[2]!)).toBe("danger");
    expect(rows[1]!.state.kind).toBe("blocked");
    expect(
      batchSummaryText(rows, { reason: "busy", stoppedAt: null, rows: [] }),
    ).toBe("送っていません: 別の書込みを送信中です");
    expect(
      batchSummaryText(rows, {
        reason: null,
        stoppedAt: null,
        rows: [{ row: 3, ...refused("batch_cancelled") }],
      }),
    ).toBe("取り消しました。送った行は取り消していません");
  });

  // 送信候補 2 行（1・3）＋対象外 1 行（2）で 3 つの場合を分ける（#476 オーナー）。
  it("tells unsent from unknown, keeping blocked rows (#476 owner)", () => {
    const kinds = (rows: ReturnType<typeof planned>) =>
      rows.map((row) => row.state.kind);
    // host が行の前に全体を断った（invalid_request、行なし）: 未送信。
    const refusedWhole = applyBatchResult(planned(), request, {
      reason: "invalid_request",
      stoppedAt: null,
      rows: [],
    });
    expect(kinds(refusedWhole)).toEqual(["unsent", "blocked", "unsent"]);
    expect(batchRowText(refusedWhole[0]!)).toBe("送っていません");
    expect(batchRowTone(refusedWhole[0]!)).toBe("warn");
    // 購読の準備に失敗して IPC を呼んでいない: 未送信。
    expect(kinds(markBatchUnsent(planned(), request))).toEqual([
      "unsent",
      "blocked",
      "unsent",
    ]);
    // IPC を呼んだ後に確かな答えが無い: 結果不明（再送しない）。
    const lost = applyBatchResult(planned(), request, {
      reason: null,
      stoppedAt: null,
      rows: [],
    });
    expect(kinds(lost)).toEqual(["unknown", "blocked", "unknown"]);
    expect(batchRowTone(lost[0]!)).toBe("danger");
    // 準備中の取消は全体の文で示す。
    expect(
      batchSummaryText(refusedWhole, {
        reason: "batch_cancelled",
        stoppedAt: null,
        rows: [],
      }),
    ).toBe("取り消しました。どの行も送っていません");
  });
});
