import { expect, test } from "vitest";
import {
  centers,
  readSections,
  type Conveyor,
  type SectionArrays,
} from "./conveyor";
const layout: Conveyor = {
  id: "line",
  count: 150,
  points: [
    { x: 0, y: 0 },
    { x: 100, y: 0 },
    { x: 100, y: 200 },
  ],
  inputs: { presence: "p", cargo: "c", state: "s" },
  colors: { "1": "#147acc" },
};
const arrays = (): SectionArrays =>
  Object.fromEntries(
    Object.entries({
      p: true,
      c: { date: "2026-12-21", number: "101" },
      s: 1,
    }).map(([key, value]) => [
      key,
      {
        acquisition: "tick1",
        values: Array.from({ length: 150 }, () => ({ value, quality: "good" })),
      },
    ]),
  );
test("区画の中心は経路長で決まり、区画数変更・重複点・全長ゼロを扱う", () => {
  const points = centers(layout.points, 150);
  expect([points[0], points[74], points[149]]).toEqual([
    { x: 1, y: 0 },
    { x: 100, y: 49 },
    { x: 100, y: 199 },
  ]);
  expect(centers([layout.points[0], ...layout.points], 1)).toEqual([
    { x: 100, y: 50 },
  ]);
  expect(centers([layout.points[0], layout.points[0]], 150)).toEqual([]);
});
test("在席・空席・不明を分け、短い配列・品質不良・別採取で前回値を出さない", () => {
  const data = arrays();
  data.c.values[0].value = { date: "2026-12-21", number: 101 };
  data.p.values[74].value = false;
  data.c.values[74].value = null;
  data.s.values.pop();
  data.p.values[1].quality = "bad";
  const rows = readSections(layout, data);
  expect(rows[0]).toMatchObject({
    section: 1,
    status: "occupied",
    color: "#147acc",
    cargo: { number: "101" },
  });
  expect(rows[74].status).toBe("empty");
  expect(rows[149].status).toBe("unknown");
  expect(rows[1].status).toBe("unknown");
  data.s.acquisition = "different";
  expect(
    readSections(layout, data).every(
      (r) => r.status === "unknown" && r.cargo === null,
    ),
  ).toBe(true);
});
