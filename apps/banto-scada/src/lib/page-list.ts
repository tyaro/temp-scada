import { frameScreenIds } from "./operator-frame";
import type { NavButtonShape, PageListShape, Project } from "./project";

/** 画面の一覧（`pageList`）の純関数。仕様: docs/design/graphics/page-list.md */

/** 並べる画面が存在し、運転表示の枠のヘッダー・フッターでないことを確かめる。 */
export function validatePageLists(
  project: Pick<Project, "screens" | "operatorFrame">,
): void {
  const ids = new Set(project.screens.map((screen) => screen.id));
  const framed = frameScreenIds(project.operatorFrame);
  for (const { shape } of project.screens.flatMap((screen) => screen.objects)) {
    if (shape.type !== "pageList") continue;
    for (const id of shape.screenIds) {
      if (!ids.has(id))
        throw new Error("画面の一覧に並べる画面が見つかりません");
      if (framed.has(id))
        throw new Error("ヘッダー・フッターの画面は画面の一覧に並べられません");
    }
  }
}

export interface PageListCell {
  screenId: string;
  x: number;
  y: number;
  width: number;
  height: number;
  /** このボタンを描く、画面切替ボタンの形。 */
  button: NavButtonShape;
}

/**
 * 枠を `columns` 列に分け、左上から右へ、下へ並べる。行の高さは画面の数で決まり、
 * すべてのボタンが必ず枠に入る。間隔は、ボタンが消えない大きさまで詰める。
 */
export function pageListCells(
  shape: PageListShape,
  width: number,
  height: number,
  screens: readonly { id: string; name: string }[],
): PageListCell[] {
  const { screenIds, columns } = shape;
  const rows = Math.ceil(screenIds.length / columns);
  const gapX = Math.min(shape.gap, width / (columns * 2));
  const gapY = Math.min(shape.gap, height / (rows * 2));
  const cellWidth = (width - gapX * (columns - 1)) / columns;
  const cellHeight = (height - gapY * (rows - 1)) / rows;
  return screenIds.map((screenId, index) => ({
    screenId,
    x: (index % columns) * (cellWidth + gapX),
    y: Math.floor(index / columns) * (cellHeight + gapY),
    width: cellWidth,
    height: cellHeight,
    button: {
      type: "navButton",
      target: { kind: "screen", screenId },
      label: screens.find((screen) => screen.id === screenId)?.name ?? "",
      fontSize: shape.fontSize,
      fill: shape.fill,
      textColor: shape.textColor,
      ...(shape.currentFill ? { currentFill: shape.currentFill } : {}),
      ...(shape.currentTextColor
        ? { currentTextColor: shape.currentTextColor }
        : {}),
    },
  }));
}
