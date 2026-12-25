/** 画面に置く警報の一覧の形。仕様: docs/design/graphics/event-list-part.md */
import type {
  AlarmCurrentShape,
  AlarmHistoryShape,
  EventListColumn,
  EventListShape,
  EventListSource,
  Project,
} from "./project";

export const EVENT_LIST_LIMIT = 8;

/** 一覧に出すものと、Inspector での呼び名・選べる列（既定の並び）・外せない列。 */
export const EVENT_LIST_SOURCES: Readonly<
  Record<
    EventListSource,
    {
      readonly label: string;
      /** 見出しが空のときに出す文（日本語）。 */
      readonly title: string;
      readonly columns: readonly (readonly [EventListColumn, string])[];
      /** 状態や種類を文字で示し、どの警報かが分かるようにする。 */
      readonly required: readonly EventListColumn[];
    }
  >
> = {
  alarmCurrent: {
    label: "今出ている警報",
    title: "警報の一覧",
    columns: [
      ["state", "状態"],
      ["severity", "重要度"],
      ["time", "発生"],
      ["name", "名前"],
      ["limit", "限界"],
      ["message", "メッセージ"],
      ["unavailable", "評価不能"],
    ],
    required: ["state", "name"],
  },
  alarmHistory: {
    label: "警報の履歴",
    title: "警報の履歴",
    columns: [
      ["time", "時刻"],
      ["kind", "種類"],
      ["alarmId", "警報の id"],
      ["name", "名前"],
      ["limit", "限界"],
      ["judgedLimit", "判定の限界"],
      ["value", "値"],
      ["sourceTime", "値の時刻"],
      ["message", "メッセージ"],
      ["note", "備考"],
    ],
    required: ["time", "kind", "name"],
  },
};

/** 新しく置くとき・出すものを替えたときの、出すものに固有の項目。 */
export function eventListContent(
  source: EventListSource,
):
  | Pick<AlarmCurrentShape, "source" | "ack" | "columns">
  | Pick<AlarmHistoryShape, "source" | "columns"> {
  return source === "alarmCurrent"
    ? {
        source,
        ack: true,
        columns: ["state", "severity", "time", "name", "message"],
      }
    : { source, columns: ["time", "kind", "name", "message", "note"] };
}

export function newEventListShape(): EventListShape {
  return {
    type: "eventList",
    ...eventListContent("alarmCurrent"),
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
