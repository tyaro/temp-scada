/** 画面に置く警報の一覧の形。仕様: docs/design/graphics/event-list-part.md */
import type { EventListColumn, EventListShape, Project } from "./project";

export const EVENT_LIST_LIMIT = 8;

/** 選べる列と、Inspector での呼び名（既定の並び）。 */
export const EVENT_LIST_COLUMNS: readonly (readonly [
  EventListColumn,
  string,
])[] = [
  ["state", "状態"],
  ["severity", "重要度"],
  ["time", "発生"],
  ["name", "名前"],
  ["limit", "限界"],
  ["message", "メッセージ"],
  ["unavailable", "評価不能"],
];

/** 外せない列。状態を文字で示し、どの警報かが分かるようにする。 */
export const REQUIRED_EVENT_LIST_COLUMNS: readonly EventListColumn[] = [
  "state",
  "name",
];

export function newEventListShape(): EventListShape {
  return {
    type: "eventList",
    source: "alarmCurrent",
    ack: true,
    columns: ["state", "severity", "time", "name", "message"],
    style: { fontSize: 14 },
  };
}

export function validateEventLists(project: Pick<Project, "screens">): void {
  for (const screen of project.screens)
    if (
      screen.objects.filter((object) => object.shape.type === "eventList")
        .length > EVENT_LIST_LIMIT
    )
      throw new Error("警報の一覧は1つの画面に8個まで置けます");
}

/** 行の位置（表の上端から）。 */
export interface EventListRowBox {
  readonly top: number;
  readonly height: number;
  readonly unacked: boolean;
}

/** 見えている範囲（`from`〜`to`）の外にある未確認の行の数。半分以上見えていれば中とする。 */
export function outsideUnacked(
  rows: readonly EventListRowBox[],
  from: number,
  to: number,
): number {
  return rows.filter(({ top, height, unacked }) => {
    const middle = top + height / 2;
    return unacked && (middle < from || middle > to);
  }).length;
}
