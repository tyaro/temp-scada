import { test } from "node:test";
import assert from "node:assert/strict";
import { matchesSectionDetail, mountOperator } from "./index.js";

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

test("画面の一覧は、形の合うものだけを渡す", () => {
  let receive;
  const contentWindow = {};
  const win = {
    location: { protocol: "https:", origin: "https://host.test" },
    addEventListener: (_, listener) => (receive = listener),
    removeEventListener() {},
  };
  const target = {
    ownerDocument: {
      defaultView: win,
      createElement: () => ({ style: {}, contentWindow, remove() {} }),
    },
    append() {},
  };
  const lists = [];
  mountOperator(target, { onScreens: (list) => lists.push(list) });
  const row = { id: "a", name: "A", templateId: null };
  const send = (screens, more = {}) =>
    receive({
      origin: "https://host.test",
      source: contentWindow,
      data: {
        protocol: "banto-scada/operator-v1",
        event: {
          type: "screens",
          projectId: "p",
          projectRevision: 3,
          screens,
          ...more,
        },
      },
    });
  for (const bad of [
    undefined,
    [null],
    [row, { ...row, id: 1 }],
    [{ ...row, name: null }],
    [{ ...row, templateId: undefined }],
    [{ ...row, nameTranslations: { en: 1 } }],
    [{ ...row, nameTranslations: null }],
  ])
    send(bad);
  send([row], { projectId: 1 });
  send([row], { projectRevision: "3" });
  assert.deepEqual(lists, []);
  const page = { ...row, nameTranslations: { en: "A" }, templateId: "t" };
  send([row, { ...page, extra: 1 }]);
  assert.deepEqual(lists, [
    { projectId: "p", projectRevision: 3, screens: [row, page] },
  ]);
});
