/** 画面に置く警報の一覧の形。仕様: docs/design/graphics/event-list-part.md */
import type { AlarmTable } from "./alarms";
import type {
  AlarmCurrentShape,
  AlarmHistoryShape,
  EventListColumn,
  EventListShape,
  EventListSource,
  OperationHistoryShape,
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
  operationHistory: {
    label: "操作履歴",
    title: "操作履歴",
    columns: [
      ["time", "受付時刻"],
      ["user", "利用者"],
      ["terminal", "端末"],
      ["equipment", "機器"],
      ["operation", "操作"],
      ["value", "書こうとした値"],
      ["outcome", "区分"],
      ["reason", "理由"],
      ["repeat", "回数"],
      ["duration", "所要時間"],
      ["auditId", "監査 id"],
    ],
    required: ["time", "equipment", "operation", "outcome"],
  },
};

/** 新しく置くとき・出すものを替えたときの、出すものに固有の項目。 */
export function eventListContent(
  source: EventListSource,
):
  | Pick<AlarmCurrentShape, "source" | "ack" | "columns">
  | Pick<AlarmHistoryShape, "source" | "columns">
  | Pick<OperationHistoryShape, "source" | "columns"> {
  switch (source) {
    case "alarmCurrent":
      return {
        source,
        ack: true,
        columns: ["state", "severity", "time", "name", "message"],
      };
    case "alarmHistory":
      return { source, columns: ["time", "kind", "name", "message", "note"] };
    case "operationHistory":
      return {
        source,
        columns: [
          "time",
          "user",
          "equipment",
          "operation",
          "value",
          "outcome",
          "reason",
        ],
      };
  }
}

export function newEventListShape(): EventListShape {
  return {
    type: "eventList",
    ...eventListContent("alarmCurrent"),
    style: { fontSize: 14 },
  };
}

/** 一覧の部品が出す警報の表の id。すべての警報を出すものと、ほかの部品は undefined。 */
export const eventListTableId = (shape: {
  type: string;
}): string | undefined =>
  shape.type === "eventList" ? (shape as AlarmCurrentShape).table : undefined;

/** 配置が指す警報の表の id（同じ表は 1 件）。 */
export const referencedAlarmTableIds = (
  objects: readonly { shape: { type: string } }[],
): Set<string> =>
  new Set(objects.flatMap(({ shape }) => eventListTableId(shape) ?? []));

export function validateEventLists(
  project: Pick<Project, "screens" | "alarms">,
): void {
  const tables = new Set((project.alarms?.tables ?? []).map(({ id }) => id));
  for (const { objects } of project.screens) {
    if (
      objects.filter((object) => object.shape.type === "eventList").length >
      EVENT_LIST_LIMIT
    )
      throw new Error("警報の一覧は1つの画面に8個まで置けます");
    for (const id of referencedAlarmTableIds(objects))
      if (!tables.has(id))
        throw new Error("警報の一覧に出す警報の表が見つかりません");
  }
}

/**
 * 貼り付ける一覧が指す表が、貼付け先にあるか。表は id で照合し、clipboard の表は
 * 取り込まない（名前は文言にだけ使う）。無ければ Error。
 */
export function assertEventListPasteTarget(
  shape: { type: string },
  copied: readonly AlarmTable[],
  destination: readonly AlarmTable[],
): void {
  const id = eventListTableId(shape);
  if (id === undefined || destination.some((table) => table.id === id)) return;
  const name = copied.find((table) => table.id === id)?.name ?? id;
  throw new Error(
    `貼り付け先の Project に、警報の一覧に出す表「${name}」がありません。表は id で照合します。コピー元の Project か、その表を引き継いだ Project へ貼り付けるか、「出す表」を「すべての警報」にしてからコピーしてください。`,
  );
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
