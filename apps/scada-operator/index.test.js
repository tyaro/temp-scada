import { test } from "node:test";
import assert from "node:assert/strict";
import { matchesSectionDetail } from "./index.js";

test("明細の初回応答・更新応答は現在の選択と着荷日の両方を照合する", () => {
  const cargo = { date: "2026-12-21", number: "101" };
  const initial = { type: "section-select", acquisition: "sample-1", cargo };
  assert.equal(matchesSectionDetail(initial, initial, cargo), true);
  for (const detail of [
    null,
    { ...cargo, number: "102" },
    { ...cargo, date: "2026-12-20" },
  ]) {
    assert.equal(matchesSectionDetail(initial, initial, detail), false);
  }
  assert.equal(matchesSectionDetail(initial, null, cargo), false);
  assert.equal(matchesSectionDetail(initial, { ...initial }, cargo), false);
});
