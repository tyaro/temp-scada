import { describe, expect, it } from "vitest";
import {
  designerDockLayout,
  frontLeftPanes,
  usableDesignerLayout,
  withDesignerPaneWidths,
} from "./dock-layout";

describe("designerDockLayout", () => {
  it("左の 4 つ（タグ参照を含む）を Project が表のタブにまとめ、中央と Inspector を横に並べる", () => {
    const layout = designerDockLayout({
      hostWidth: 1200,
      leftWidth: 240,
      rightWidth: 288,
    });
    const root = layout.docked;
    expect(root?.type).toBe("split");
    if (root?.type !== "split") return;
    expect(root.direction).toBe("row");
    const [tabs, center, right] = root.children;
    expect(tabs).toMatchObject({
      type: "tabs",
      activeIndex: 0,
      children: [
        { id: "left" },
        { id: "layers" },
        { id: "parts" },
        { id: "references" },
      ],
    });
    expect(center).toMatchObject({ type: "panel", id: "center" });
    expect(right).toMatchObject({ type: "panel", id: "right" });
    expect(root.sizes[0]).toBeCloseTo(240 / 1200);
    expect(root.sizes[2]).toBeCloseTo(288 / 1200);
    expect(layout.floating).toEqual([]);
    expect(frontLeftPanes(layout)).toEqual(["project"]);
  });

  it("幅を標準に戻すときは配置を変えず、左右の区画の比率だけを直す", () => {
    const layout = designerDockLayout({
      hostWidth: 1200,
      leftWidth: 400,
      rightWidth: 400,
    });
    const reset = withDesignerPaneWidths(layout, {
      hostWidth: 1200,
      leftWidth: 240,
      rightWidth: 288,
    });
    const root = reset.docked;
    if (root?.type !== "split") throw new Error("split expected");
    expect(root.children).toEqual((layout.docked as typeof root).children);
    expect(root.sizes[0]).toBeCloseTo(240 / 1200);
    expect(root.sizes[2]).toBeCloseTo(288 / 1200);
    expect(root.sizes.reduce((sum, size) => sum + size, 0)).toBeCloseTo(1);
  });

  it("表のタブが変わると表に出ている左のパネルも変わる", () => {
    const layout = designerDockLayout({
      hostWidth: 1200,
      leftWidth: 240,
      rightWidth: 288,
    });
    const root = layout.docked;
    if (root?.type !== "split" || root.children[0].type !== "tabs")
      throw new Error("tabs expected");
    const tabs = { ...root.children[0], activeIndex: 2 };
    const next = {
      ...layout,
      docked: { ...root, children: [tabs, ...root.children.slice(1)] },
    };
    expect(frontLeftPanes(next)).toEqual(["parts"]);
  });

  it("保存した配置は使えるときだけ最初の配置にする", () => {
    const layout = designerDockLayout({
      hostWidth: 1600,
      leftWidth: 260,
      rightWidth: 288,
    });
    const saved = JSON.stringify({ schema: 1, layout });
    expect(usableDesignerLayout(saved)).toBe(saved);
    expect(usableDesignerLayout(null)).toBeNull();
    expect(
      usableDesignerLayout('{"schema":1,"layout":{"version":99}}'),
    ).toBeNull();
  });
});
