import {
  THREE_PANE_IDS,
  reconcileThreePaneLayout,
  threePaneDockLayout,
  type DockLayout,
  type DockNode,
  type DockPanelNode,
} from "@banto/dock-svelte";

/**
 * Designer の枠（#331 D2）。`ThreePaneDock` の左 = Project、中央 = 画面プレビュー、
 * 右 = Inspector に、追加パネルのレイヤー・部品・タグ参照（D5）を足す。左の 4 つは既定で
 * 左の区画に dock のタブとしてまとめ、最初は Project が表。
 */
export const DESIGNER_PANE_IDS = {
  project: THREE_PANE_IDS.left,
  layers: "layers",
  parts: "parts",
  references: "references",
  inspector: THREE_PANE_IDS.right,
} as const;
export type DesignerLeftPane = "project" | "layers" | "parts" | "references";
export const DESIGNER_LEFT_PANES: readonly DesignerLeftPane[] = [
  "project",
  "layers",
  "parts",
  "references",
];
/** 左のパネルの既定の表示。タグ参照は既定では隠す（D5。今までの「閉」と同じ）。 */
export const DEFAULT_LEFT_PANES: Readonly<Record<DesignerLeftPane, boolean>> = {
  project: true,
  layers: true,
  parts: true,
  references: false,
};
export const DESIGNER_PANE_TITLES = {
  project: "プロジェクト",
  layers: "レイヤー",
  parts: "部品",
  references: "タグ参照",
  center: "キャンバス",
  inspector: "プロパティ",
} as const;
/** 今までの 1100px 未満の切り替えと同じ幅で、dock の狭い表示にする。 */
export const DESIGNER_NARROW_BREAKPOINT = 1099;
const LEFT_TABS_ID = "designer:left-tabs";
/**
 * 左右の区画の既定の幅（px）。左は 4 つのタブ（タグ参照を含む。どれが表でも ⋯・✕ を
 * 含めて）の題名が省略されずに収まる幅（#331 D3・D5。Chromium で 350px がちょうどなので、
 * 字形の違いに余裕を持たせる。260px ではタグ参照を出すと 4 つとも省略された）。
 */
export const DESIGNER_PANE_WIDTHS = {
  leftWidth: 360,
  rightWidth: 288,
} as const;

export interface DesignerDockLayoutOptions {
  hostWidth: number;
  leftWidth: number;
  rightWidth: number;
}

/**
 * 最初の配置: 左の区画に Project・レイヤー・部品・タグ参照のタブ（Project が表）、中央、右に
 * Inspector。幅は `threePaneDockLayout` と同じく px を host の幅の比率へ直す。
 * 保存した配置（D3）が無いとき・「標準レイアウトに戻す」でこの配置を使う。
 */
export function designerDockLayout(
  options: DesignerDockLayoutOptions,
): DockLayout {
  const base = threePaneDockLayout({
    hostWidth: options.hostWidth,
    leftWidth: options.leftWidth,
    rightWidth: options.rightWidth,
    panels: {
      left: { title: DESIGNER_PANE_TITLES.project },
      center: { title: DESIGNER_PANE_TITLES.center },
      right: { title: DESIGNER_PANE_TITLES.inspector },
    },
  });
  const pane = (id: string, title: string): DockPanelNode => ({
    type: "panel",
    id,
    title,
  });
  const tabs: DockNode = {
    type: "tabs",
    id: LEFT_TABS_ID,
    activeIndex: 0,
    children: [
      pane(DESIGNER_PANE_IDS.project, DESIGNER_PANE_TITLES.project),
      pane(DESIGNER_PANE_IDS.layers, DESIGNER_PANE_TITLES.layers),
      pane(DESIGNER_PANE_IDS.parts, DESIGNER_PANE_TITLES.parts),
      pane(DESIGNER_PANE_IDS.references, DESIGNER_PANE_TITLES.references),
    ],
  };
  const root = base.docked;
  if (root?.type !== "split")
    throw new Error("designerDockLayout: 既定の配置が左右の分割ではありません");
  return {
    ...base,
    docked: {
      ...root,
      children: root.children.map((child) =>
        child.type === "panel" && child.id === DESIGNER_PANE_IDS.project
          ? tabs
          : child,
      ),
    },
  };
}

/**
 * 保存した配置（D3）を最初の配置に使えるか。dock は使えない値を自分の既定（左3つの
 * タブの組の無い配置）へ戻すので、その前にここで見分けて Designer の既定を使う。
 * 使えるなら保存値をそのまま返し（照らし合わせは dock がもう一度行う）、使えなければ `null`。
 */
export function usableDesignerLayout(saved: string | null): string | null {
  if (saved === null) return null;
  saved = withReferencesPane(saved);
  const { status } = reconcileThreePaneLayout(saved, {
    hostWidth: 0,
    panels: {
      left: { title: DESIGNER_PANE_TITLES.project },
      center: { title: DESIGNER_PANE_TITLES.center },
      right: { title: DESIGNER_PANE_TITLES.inspector },
      extra: [
        {
          id: DESIGNER_PANE_IDS.layers,
          title: DESIGNER_PANE_TITLES.layers,
          initial: { edge: "left" },
        },
        {
          id: DESIGNER_PANE_IDS.parts,
          title: DESIGNER_PANE_TITLES.parts,
          initial: { edge: "left" },
        },
        {
          id: DESIGNER_PANE_IDS.references,
          title: DESIGNER_PANE_TITLES.references,
          initial: { edge: "left" },
        },
      ],
    },
  });
  return status === "default" ? null : saved;
}

/**
 * D5 より前の保存値（タグ参照の pane が無い）に、タグ参照を左のパネルの組のタブとして足す。
 * dock の照らし合わせは保存値に無い追加パネルを閉じた浮動として補うので、そのままでは
 * 初めて開いたときに浮いて出る（#422 レビュー）。配置と幅はそのまま。左のパネルのタブの組
 * （無ければ単独の Project）が docked に無いとき・形が読めない・壊れているときは値をそのまま返す。
 */
export function withReferencesPane(saved: string): string {
  type Node = DockNode;
  let value: {
    panels?: unknown;
    layout?: { docked?: Node | null; floating?: { id: string }[] };
  };
  try {
    value = JSON.parse(saved);
  } catch {
    return saved;
  }
  const id = DESIGNER_PANE_IDS.references;
  const layout = value?.layout;
  if (!Array.isArray(value?.panels) || !layout?.docked) return saved;
  if (value.panels.includes(id)) return saved;
  const leftIds = new Set<string>(
    DESIGNER_LEFT_PANES.filter((pane) => pane !== "references").map(
      (pane) => DESIGNER_PANE_IDS[pane],
    ),
  );
  const node: DockPanelNode = {
    type: "panel",
    id,
    title: DESIGNER_PANE_TITLES.references,
  };
  let added = false;
  const visit = (current: Node): Node => {
    if (added) return current;
    if (current.type === "tabs") {
      if (!current.children.some((child) => leftIds.has(child.id)))
        return current;
      added = true;
      return { ...current, children: [...current.children, node] };
    }
    if (current.type === "panel") {
      if (current.id !== DESIGNER_PANE_IDS.project) return current;
      added = true;
      return {
        type: "tabs",
        id: LEFT_TABS_ID,
        activeIndex: 0,
        children: [current, node],
      };
    }
    return { ...current, children: current.children.map(visit) };
  };
  // 形の壊れた保存値（`children` の無い組、配列でない `floating` など）は組み直さずに返し、
  // 上流の検証で Designer の既定へ戻す（#423 レビュー。ここで例外にすると起動が止まる）。
  try {
    const docked = visit(layout.docked);
    if (!added) return saved;
    return JSON.stringify({
      ...value,
      panels: [...value.panels, id],
      layout: {
        ...layout,
        docked,
        floating: (layout.floating ?? []).filter((window) => window.id !== id),
      },
    });
  } catch {
    return saved;
  }
}

/**
 * 左のパネルのうち、今画面で表に出ているもの（タブの組なら選択中のタブ、単独の
 * pane ならそれ自身）。メニューや文脈の鍵の失効に使う。
 */
export function frontLeftPanes(layout: DockLayout): DesignerLeftPane[] {
  const ids = new Map<string, DesignerLeftPane>(
    DESIGNER_LEFT_PANES.map((pane) => [DESIGNER_PANE_IDS[pane], pane]),
  );
  const front: DesignerLeftPane[] = [];
  const visit = (node: DockNode | null) => {
    if (!node) return;
    if (node.type === "panel") {
      const pane = ids.get(node.id);
      if (pane) front.push(pane);
    } else if (node.type === "tabs") {
      const pane = ids.get(node.children[node.activeIndex]?.id ?? "");
      if (pane) front.push(pane);
    } else node.children.forEach(visit);
  };
  visit(layout.docked);
  for (const hidden of layout.autoHidden ?? []) visit(hidden.node);
  for (const window of layout.floating) {
    const pane = ids.get(window.id);
    if (pane && window.open) front.push(pane);
  }
  return front;
}

function containsPane(node: DockNode, id: string): boolean {
  if (node.type === "panel") return node.id === id;
  return node.children.some((child) => containsPane(child, id));
}

/**
 * 「パネルの幅を標準に戻す」: 根の横の分割のうち、左のパネルを含む区画と Inspector を
 * 含む区画の幅だけを既定の px に戻す（配置は変えない）。根が横の分割でないとき・
 * 中央を含む区画が無いときはそのまま返す。
 */
export function withDesignerPaneWidths(
  layout: DockLayout,
  options: DesignerDockLayoutOptions,
): DockLayout {
  const root = layout.docked;
  if (root?.type !== "split" || root.direction !== "row") return layout;
  const width = options.hostWidth > 0 ? options.hostWidth : 1280;
  const leftIds = DESIGNER_LEFT_PANES.map((pane) => DESIGNER_PANE_IDS[pane]);
  const kinds = root.children.map((child) =>
    containsPane(child, THREE_PANE_IDS.center)
      ? "center"
      : leftIds.some((id) => containsPane(child, id))
        ? "left"
        : containsPane(child, DESIGNER_PANE_IDS.inspector)
          ? "right"
          : "other",
  );
  const center = kinds.indexOf("center");
  if (center < 0) return layout;
  const sizes = [...root.sizes];
  let fixed = 0;
  kinds.forEach((kind, index) => {
    if (kind === "left") sizes[index] = options.leftWidth / width;
    else if (kind === "right") sizes[index] = options.rightWidth / width;
    if (index !== center) fixed += sizes[index];
  });
  const room = Math.max(0.2, 1 - fixed);
  sizes[center] = room;
  const total = sizes.reduce((sum, size) => sum + size, 0);
  return {
    ...layout,
    docked: { ...root, sizes: sizes.map((size) => size / total) },
  };
}
