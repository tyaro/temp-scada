import { describe, expect, it } from "vitest";
import { NOT_TRACKING, type EquipmentTag, type TagList } from "./tagout";
import { tagEntryBadge, tagListRows, tagoutUnknownReason } from "./tagout-list";

function tag(overrides: Partial<EquipmentTag> = {}): EquipmentTag {
  return {
    id: "tag-1",
    projectId: "p1",
    equipmentId: "e1",
    equipmentCode: "P-101",
    placedBy: "未ログイン",
    placedAtMs: Date.UTC(2026, 11, 7, 1, 2, 3),
    placedFrom: { name: "server の端末" },
    reason: "点検",
    targets: [],
    ...overrides,
  };
}

const ready = (tags: EquipmentTag[]): TagList => ({
  tagout: { state: "ready" },
  tags,
});

describe("tagEntryBadge", () => {
  it("shows the count, also when there are no tags", () => {
    expect(
      tagEntryBadge({ kind: "loaded", list: ready([]), tracking: true }),
    ).toMatchObject({ label: "札 0", variant: "neutral", known: true });
    expect(
      tagEntryBadge({
        kind: "loaded",
        list: ready([tag(), tag({ id: "tag-2", equipmentId: "e2" })]),
        tracking: true,
      }),
    ).toMatchObject({ label: "札 2", variant: "warning", known: true });
  });

  it("says it cannot confirm when the server is unreachable, reconciling or not tracking", () => {
    const unknown = { label: "札: 確かめられません", known: false };
    expect(
      tagEntryBadge({
        kind: "failed",
        error: { code: "unreachable", message: "" },
      }),
    ).toMatchObject(unknown);
    expect(
      tagEntryBadge({
        kind: "failed",
        error: { code: NOT_TRACKING, message: "" },
      }),
    ).toMatchObject(unknown);
    expect(
      tagEntryBadge({
        kind: "loaded",
        list: {
          tagout: { state: "needs_reconcile", cause: "missing" },
          tags: [tag()],
        },
        tracking: true,
      }),
    ).toMatchObject(unknown);
    expect(
      tagEntryBadge({
        kind: "loaded",
        list: { tagout: { state: "unavailable", message: "x" }, tags: [] },
        tracking: true,
      }),
    ).toMatchObject(unknown);
  });

  it("does not count before the change notices are registered", () => {
    expect(tagEntryBadge({ kind: "loading" })).toMatchObject({
      label: "札: 確認中",
      known: false,
    });
    expect(
      tagEntryBadge({ kind: "loaded", list: ready([tag()]), tracking: false }),
    ).toMatchObject({ label: "札: 確認中", known: false });
  });
});

describe("tagoutUnknownReason", () => {
  it("is null while loading or ready and the reason otherwise", () => {
    expect(tagoutUnknownReason({ kind: "loading" })).toBeNull();
    expect(
      tagoutUnknownReason({ kind: "loaded", list: ready([]), tracking: true }),
    ).toBeNull();
    expect(
      tagoutUnknownReason({
        kind: "loaded",
        list: {
          tagout: { state: "needs_reconcile", cause: "restored" },
          tags: [],
        },
        tracking: true,
      }),
    ).toContain("照合");
  });
});

describe("tagListRows", () => {
  const equipment = [
    { id: "e1", name: "ポンプ 1" },
    { id: "e2", name: "ポンプ 2" },
  ];

  it("puts tags whose equipment is not in the applied Project first", () => {
    const rows = tagListRows(
      [
        tag({ id: "a", equipmentId: "e2", equipmentCode: "P-102" }),
        tag({ id: "b", equipmentId: "e1", equipmentCode: "P-101" }),
        tag({ id: "c", projectId: "p2", equipmentCode: "X-1" }),
        tag({ id: "d", equipmentId: "gone", equipmentCode: "P-900" }),
      ],
      "p1",
      equipment,
    );
    expect(rows.map((row) => [row.tag.id, row.kind])).toEqual([
      ["d", "missing"],
      ["c", "other_project"],
      ["b", "current"],
      ["a", "current"],
    ]);
    expect(rows[0]).toMatchObject({
      kindText: "適用中の Project に無い機器",
      code: "P-900",
      name: "",
    });
    expect(rows[2]).toMatchObject({
      kindText: "",
      name: "ポンプ 1",
      placedFrom: "server の端末",
      reason: "点検",
    });
  });

  it("does not match a tag of another Project by the equipment id", () => {
    const [row] = tagListRows(
      [tag({ projectId: "p2", equipmentId: "e1" })],
      "p1",
      equipment,
    );
    expect(row.kind).toBe("other_project");
    expect(row.name).toBe("");
  });

  it("orders tags of the same kind and code by the time they were placed", () => {
    const rows = tagListRows(
      [
        tag({ id: "late", equipmentId: "x", placedAtMs: 2000 }),
        tag({ id: "early", equipmentId: "y", placedAtMs: 1000 }),
      ],
      "p1",
      [],
    );
    expect(rows.map((row) => row.tag.id)).toEqual(["early", "late"]);
  });
});
