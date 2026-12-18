import { describe, expect, it } from "vitest";
import demo from "../../../../examples/demo-water.project.json";
import { parseProject } from "./project";
import { HISTORY_OUTCOMES } from "./operation-history";
import { createTagoutHost } from "./tagout";
import {
  filterTagEvents,
  historyEmptyText,
  historyRequest,
  mergeHistory,
  TAG_HISTORY_LIMIT,
  tagHistoryIssueText,
  tagHistoryLine,
  tagHistoryTruncated,
  tagRefusalText,
  type TagEvent,
  type TagHistoryLine,
} from "./tag-history";
import type { OperationHistoryLine } from "./operation-history";

const PROJECT = "p-1";
const PUMP = "0199d301-0000-7000-8000-000000000022";
const ALL = HISTORY_OUTCOMES.map(([outcome]) => outcome);

function event(patch: Partial<TagEvent> = {}): TagEvent {
  return {
    seq: 5,
    kind: "placed",
    tagId: "t-1",
    user: "山田",
    userSource: "verified",
    userId: "h-1",
    phase: "commissioning",
    terminal: { id: "term-b", name: "B 端末" },
    atMs: 10_000,
    projectId: PROJECT,
    equipmentId: PUMP,
    equipmentCode: "P-101",
    reason: "点検中",
    ...patch,
  };
}

describe("historyEmptyText (#495 owner)", () => {
  const ok = { operationFailed: false, tagFailed: false, tagTruncated: false };
  it("says there is nothing only when everything was read", () => {
    expect(historyEmptyText(ok)).toBe("該当する履歴はありません。");
  });
  it("does not say there is nothing when a history could not be read", () => {
    expect(historyEmptyText({ ...ok, tagFailed: true })).toBeNull();
    expect(historyEmptyText({ ...ok, operationFailed: true })).toBeNull();
    expect(
      historyEmptyText({ ...ok, tagFailed: true, tagTruncated: true }),
    ).toBeNull();
  });
  it("limits the claim to the rows read when the tag history hit the limit", () => {
    expect(historyEmptyText({ ...ok, tagTruncated: true })).toBe(
      `読み込んだ範囲（札の履歴は新しい ${TAG_HISTORY_LIMIT} 件）に該当する履歴はありません。`,
    );
  });
});

describe("historyRequest", () => {
  const base = { from: "", to: "", equipmentId: "", outcomes: ALL };

  it("reads both kinds by default and narrows the tag rows the same way", () => {
    expect(historyRequest({ ...base, tags: true }, PROJECT)).toEqual({
      operation: {},
      tags: { projectId: PROJECT },
    });
    const from = "2026-11-20T08:00";
    const built = historyRequest(
      { ...base, from, equipmentId: PUMP, tags: true },
      PROJECT,
      11,
    );
    const fromMs = new Date(from).getTime();
    expect(built).toEqual({
      operation: { fromMs, equipmentId: PUMP, beforeSeq: 11 },
      tags: { projectId: PROJECT, fromMs, equipmentId: PUMP },
    });
  });

  it("skips the operation rows when no operation outcome is chosen", () => {
    expect(
      historyRequest({ ...base, outcomes: [], tags: true }, PROJECT),
    ).toEqual({ operation: null, tags: { projectId: PROJECT } });
    expect(historyRequest({ ...base, tags: false }, PROJECT)).toEqual({
      operation: {},
      tags: null,
    });
  });

  it("asks for an outcome or a valid period", () => {
    expect(
      historyRequest({ ...base, outcomes: [], tags: false }, PROJECT),
    ).toEqual({ issue: "区分を 1 つ以上選んでください。" });
    expect(
      historyRequest(
        {
          ...base,
          outcomes: [],
          from: "2026-11-21T00:00",
          to: "2026-11-20T00:00",
          tags: true,
        },
        PROJECT,
      ),
    ).toEqual({ issue: "開始は終了より前にしてください。" });
  });
});

describe("filterTagEvents", () => {
  const events = [
    event({ seq: 1, atMs: 1_000 }),
    event({ seq: 2, atMs: 2_000, projectId: "other" }),
    event({ seq: 3, atMs: 3_000, equipmentId: "e-x", equipmentCode: "X-1" }),
    event({
      seq: 4,
      atMs: 4_000,
      kind: "reconciled",
      tagId: undefined,
      projectId: undefined,
      equipmentId: undefined,
      equipmentCode: undefined,
    }),
  ];

  it("keeps the applied Project's rows (also of equipment it lacks)", () => {
    expect(
      filterTagEvents(events, { projectId: PROJECT }).map((e) => e.seq),
    ).toEqual([1, 3, 4]);
  });

  it("narrows by period (both ends included) and equipment", () => {
    expect(
      filterTagEvents(events, {
        projectId: PROJECT,
        fromMs: 1_000,
        toMs: 3_000,
      }).map((e) => e.seq),
    ).toEqual([1, 3]);
    expect(
      filterTagEvents(events, { projectId: PROJECT, equipmentId: PUMP }).map(
        (e) => e.seq,
      ),
    ).toEqual([1]);
  });

  it("says when the server's limit was reached", () => {
    expect(tagHistoryTruncated(events)).toBe(false);
    expect(
      tagHistoryTruncated(
        Array.from({ length: TAG_HISTORY_LIMIT }, (_, i) => event({ seq: i })),
      ),
    ).toBe(true);
  });
});

describe("tagHistoryLine", () => {
  const project = parseProject(JSON.stringify(demo));

  it("shows a placement with the name from the Project", () => {
    const pump = project.equipment!.find((item) => item.id === PUMP)!;
    const line = tagHistoryLine(event({ reason: "点検中\n弁を閉" }), project);
    expect(line).toMatchObject({
      seq: 5,
      user: "山田",
      terminal: "B 端末",
      equipment: `P-101 ${pump.name}`,
      operation: "札を掛ける",
      outcome: "札: 掛けました",
      reason: "点検中 弁を閉",
      value: "",
      auditId: "",
    });
  });

  it("marks a terminal's statement and reads no source as nobody (tagout-operator-identity §5, §6)", () => {
    const userOf = (patch: Partial<TagEvent>) =>
      tagHistoryLine(event(patch), project).user;
    expect(userOf({ userSource: "local" })).toBe("山田");
    expect(userOf({ userSource: "claimed" })).toBe("山田（端末の申告）");
    expect(userOf({ user: "未ログイン", userSource: "none" })).toBe(
      "未ログイン",
    );
    // An older peer sends no source: read as nobody logged in.
    expect(userOf({ userSource: undefined, userId: undefined })).toBe(
      "未ログイン",
    );
  });

  it("shows the code alone for equipment the Project lacks", () => {
    const line = tagHistoryLine(
      event({ kind: "removed", equipmentId: "e-x", equipmentCode: "X-1" }),
      project,
    );
    expect(line.equipment).toBe("X-1");
    expect(line.outcome).toBe("札: 外しました");
    expect(line.operation).toBe("札を外す");
  });

  it("tells a refused placement from a refused removal, with the reason", () => {
    const placing = tagHistoryLine(
      event({ kind: "refused", tagId: undefined, refusal: "already_tagged" }),
      project,
    );
    expect(placing.operation).toBe("札を掛ける");
    expect(placing.outcome).toBe("札: 掛けるのを拒みました");
    expect(placing.reason).toBe("この機器にはすでに札が掛かっています・点検中");
    const removing = tagHistoryLine(
      event({
        kind: "refused",
        refusal: "auth_unavailable",
        reason: undefined,
      }),
      project,
    );
    expect(removing.outcome).toBe("札: 外すのを拒みました");
    expect(removing.reason).toBe(tagRefusalText("auth_unavailable"));
  });

  it("words unknown refusal codes by their code and reading failures", () => {
    expect(tagRefusalText("something_new")).toBe("理由のコード something_new");
    expect(tagRefusalText("invalid_request")).toBe(
      "要求の形が正しくありません",
    );
    expect(tagHistoryIssueText({ code: "unreachable", message: "" })).toBe(
      "札の履歴を読めません（scada-server に接続できません）",
    );
  });
});

describe("mergeHistory", () => {
  const op = (seq: number, atMs: number) => ({
    atMs,
    line: { seq } as OperationHistoryLine,
  });
  const tag = (seq: number, atMs: number) => ({
    atMs,
    line: { seq } as TagHistoryLine,
  });
  const keys = (entries: { key: string }[]) => entries.map((e) => e.key);

  it("puts the newest first, operations first on a tie", () => {
    expect(
      keys(
        mergeHistory([op(2, 300), op(1, 100)], false, [
          tag(9, 300),
          tag(8, 50),
        ]),
      ),
    ).toEqual(["op-2", "tag-9", "op-1", "tag-8"]);
  });

  it("holds back tag rows older than the operation rows read while more remain", () => {
    const tags = [tag(9, 300), tag(8, 150), tag(7, 50)];
    expect(keys(mergeHistory([op(2, 300), op(1, 100)], true, tags))).toEqual([
      "op-2",
      "tag-9",
      "tag-8",
      "op-1",
    ]);
    // さらに読んで操作の行を読み終えると、残りの札の行が重ならずに出る。
    expect(
      keys(mergeHistory([op(2, 300), op(1, 100), op(0, 10)], false, tags)),
    ).toEqual(["op-2", "tag-9", "tag-8", "op-1", "tag-7", "op-0"]);
    expect(keys(mergeHistory([], true, tags))).toEqual([]);
  });

  it("shows every tag row when the operation rows were not asked for", () => {
    expect(keys(mergeHistory(null, false, [tag(1, 5), tag(2, 9)]))).toEqual([
      "tag-2",
      "tag-1",
    ]);
  });
});

describe("createTagoutHost.history", () => {
  it("asks tagout_history with the limit and words its failure", async () => {
    const calls: unknown[] = [];
    const host = createTagoutHost(
      async (command, args) => {
        calls.push([command, args]);
        if (calls.length > 1) throw "boom";
        return [event()];
      },
      async () => () => {},
    );
    await expect(host.history(TAG_HISTORY_LIMIT)).resolves.toEqual([event()]);
    expect(calls).toEqual([["tagout_history", { limit: TAG_HISTORY_LIMIT }]]);
    await expect(host.history(1)).rejects.toEqual({
      code: "unreachable",
      message: "boom",
    });
  });
});
