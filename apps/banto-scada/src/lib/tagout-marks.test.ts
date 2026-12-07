import { describe, expect, it } from "vitest";
import type { EquipmentTag, TagList, TagoutSnapshot } from "./tagout";
import type { BatchPlan } from "./operation-batch";
import {
  batchPlanWithTags,
  diagramTagMark,
  pressTagBlock,
  pressTagView,
  withTagBlock,
  type TagoutDisplay,
} from "./tagout-marks";

function tag(overrides: Partial<EquipmentTag> = {}): EquipmentTag {
  return {
    id: "tag-1",
    projectId: "p1",
    equipmentId: "e1",
    equipmentCode: "P-101",
    placedBy: "未ログイン",
    placedAtMs: Date.UTC(2026, 11, 7, 1, 2, 3),
    placedFrom: { name: "server の端末" },
    reason: "点検\n二行目",
    targets: [],
    ...overrides,
  };
}

const list = (
  tags: EquipmentTag[],
  tagout: TagList["tagout"] = { state: "ready" },
): TagList => ({ tagout, tags });
const display = (snapshot: TagoutSnapshot): TagoutDisplay => ({
  snapshot,
  projectId: "p1",
});
const loaded = (tags: EquipmentTag[], tracking = true) =>
  display({ kind: "loaded", list: list(tags), tracking });

describe("diagramTagMark", () => {
  it("marks the tagged equipment of the same Project by id", () => {
    expect(diagramTagMark(loaded([tag()]), "e1")).toEqual({
      tagId: "tag-1",
      label: "札: 未ログイン・点検",
      title: "操作禁止の札（未ログイン・点検）",
    });
    expect(diagramTagMark(loaded([tag()]), "e2")).toBeNull();
    expect(
      diagramTagMark(loaded([tag({ projectId: "other" })]), "e1"),
    ).toBeNull();
  });

  it("keeps the mark while the tags cannot be trusted, and marks nothing else", () => {
    const reconciling = display({
      kind: "loaded",
      list: list([tag()], { state: "needs_reconcile", cause: "restored" }),
      tracking: true,
    });
    expect(diagramTagMark(reconciling, "e1")?.tagId).toBe("tag-1");
    expect(diagramTagMark(reconciling, "e2")).toBeNull();
    expect(
      diagramTagMark(
        display({
          kind: "failed",
          error: { code: "unreachable", message: "" },
        }),
        "e1",
      ),
    ).toBeNull();
  });

  it("draws nothing without a mirror or an equipment", () => {
    expect(diagramTagMark(undefined, "e1")).toBeNull();
    expect(diagramTagMark(loaded([tag()]), undefined)).toBeNull();
  });
});

describe("pressTagBlock", () => {
  it("blocks a tagged equipment with the faceplate's text", () => {
    expect(pressTagBlock(loaded([tag()]), "e1")).toMatch(
      /^操作禁止の札が掛かっています（未ログイン・.*・点検）$/,
    );
    expect(pressTagBlock(loaded([tag()]), "e2")).toBeNull();
  });

  it("blocks every equipment while the tags cannot be confirmed", () => {
    expect(pressTagBlock(display({ kind: "loading" }), "e2")).toBe(
      "札を確かめています",
    );
    expect(pressTagBlock(loaded([], false), "e2")).toBe("札を確かめています");
    expect(
      pressTagBlock(
        display({
          kind: "failed",
          error: { code: "unreachable", message: "" },
        }),
        "e2",
      ),
    ).toMatch(/^札を確かめられないため書けません/);
    expect(
      pressTagBlock(
        display({
          kind: "loaded",
          list: list([], { state: "needs_reconcile", cause: "missing" }),
          tracking: true,
        }),
        "e2",
      ),
    ).toMatch(/^札を確かめられないため書けません/);
  });

  it("does not block without a mirror", () => {
    expect(pressTagView(undefined, "e1")).toBeNull();
    expect(pressTagBlock(undefined, "e1")).toBeNull();
  });
});

describe("withTagBlock", () => {
  it("puts the tag first, then other reasons, then an unknown tag state", () => {
    const tagged = pressTagView(loaded([tag()]), "e1");
    const unknown = pressTagView(display({ kind: "loading" }), "e1");
    const clear = pressTagView(loaded([]), "e1");
    expect(withTagBlock(tagged, "権限がありません")).toMatch(/^操作禁止の札/);
    expect(withTagBlock(unknown, "権限がありません")).toBe("権限がありません");
    expect(withTagBlock(unknown, null)).toBe("札を確かめています");
    expect(withTagBlock(clear, null)).toBeNull();
    expect(withTagBlock(null, "x")).toBe("x");
  });
});

describe("batchPlanWithTags", () => {
  const plan: BatchPlan = {
    ok: true,
    action: { label: "停止", slotName: "cmd", buttonIndex: 0 } as never,
    rows: [
      {
        row: 0,
        equipmentId: "e1",
        code: "P-101",
        name: "",
        buttonLabel: "停止",
        value: 0,
        blocked: null,
      },
      {
        row: 1,
        equipmentId: "e2",
        code: "P-102",
        name: "",
        buttonLabel: "停止",
        value: 0,
        blocked: null,
      },
      {
        row: 2,
        equipmentId: "",
        code: "",
        name: "",
        buttonLabel: null,
        value: null,
        blocked: "unknown_equipment",
      },
    ],
    request: {
      projectId: "p1",
      projectDigest: "d",
      screenId: "s",
      objectId: "o",
      actionIndex: 0,
      rows: [
        { row: 0, equipmentId: "e1", slotName: "cmd", expectedValue: 0 },
        { row: 1, equipmentId: "e2", slotName: "cmd", expectedValue: 0 },
      ],
    },
  };

  it("drops the tagged rows from the request with the reason", () => {
    const result = batchPlanWithTags(plan, (id) => (id === "e1" ? "札" : null));
    expect(result.tagTexts).toEqual(new Map([[0, "札"]]));
    if (!result.plan.ok) throw new Error("plan");
    expect(result.plan.rows.map((row) => row.blocked)).toEqual([
      "tagged_out",
      null,
      "unknown_equipment",
    ]);
    expect(result.plan.request?.rows.map((row) => row.row)).toEqual([1]);
  });

  it("leaves no request when every writable row is tagged", () => {
    const result = batchPlanWithTags(plan, () => "確かめられない");
    if (!result.plan.ok) throw new Error("plan");
    expect(result.plan.request).toBeNull();
    expect([...result.tagTexts.keys()]).toEqual([0, 1]);
  });

  it("keeps the plan as it is without tags", () => {
    expect(batchPlanWithTags(plan, () => null).plan).toBe(plan);
    const refused: BatchPlan = { ok: false, reason: "no_rows" };
    expect(batchPlanWithTags(refused, () => "x").plan).toBe(refused);
  });
});
