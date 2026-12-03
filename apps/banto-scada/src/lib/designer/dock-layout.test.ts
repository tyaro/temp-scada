import { describe, expect, it } from "vitest";
import {
  designerDockLayout,
  frontLeftPanes,
  usableDesignerLayout,
  withDesignerPaneWidths,
  withReferencesPane,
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

describe("withReferencesPane", () => {
  const legacy = (docked: unknown, floating: unknown[] = []) =>
    JSON.stringify({
      schema: 1,
      panels: ["left", "layers", "parts", "center", "right"],
      layout: { version: 4, floating, docked },
    });
  const row = (left: unknown) => ({
    type: "split",
    id: "three-pane:root",
    direction: "row",
    sizes: [0.3, 0.5, 0.2],
    children: [
      left,
      { type: "panel", id: "center", title: "キャンバス" },
      { type: "panel", id: "right", title: "プロパティ" },
    ],
  });

  it("D5 より前の保存値では、左の組のタブにタグ参照を足し、配置と幅は変えない", () => {
    const tabs = {
      type: "tabs",
      id: "designer:left-tabs",
      activeIndex: 1,
      children: [
        { type: "panel", id: "left", title: "プロジェクト" },
        { type: "panel", id: "parts", title: "部品" },
      ],
    };
    const result = JSON.parse(
      withReferencesPane(
        legacy(row(tabs), [{ id: "references", open: false }]),
      ),
    );
    expect(result.panels).toContain("references");
    expect(result.layout.docked.sizes).toEqual([0.3, 0.5, 0.2]);
    expect(result.layout.docked.children[0]).toMatchObject({
      activeIndex: 1,
      children: [{ id: "left" }, { id: "parts" }, { id: "references" }],
    });
    expect(result.layout.floating).toEqual([]);
  });

  it("Project が単独の区画なら、Project とタグ参照のタブの組にする", () => {
    const result = JSON.parse(
      withReferencesPane(
        legacy(row({ type: "panel", id: "left", title: "プロジェクト" })),
      ),
    );
    expect(result.layout.docked.children[0]).toMatchObject({
      type: "tabs",
      activeIndex: 0,
      children: [{ id: "left" }, { id: "references" }],
    });
  });

  it("タグ参照を知っている保存値・読めない値はそのまま返す", () => {
    const current = JSON.stringify({
      schema: 1,
      panels: ["left", "references"],
      layout: {
        version: 4,
        floating: [],
        docked: row({ type: "panel", id: "left", title: "プロジェクト" }),
      },
    });
    expect(withReferencesPane(current)).toBe(current);
    expect(withReferencesPane("{")).toBe("{");
  });

  it("形の壊れた旧保存値は例外にせず、そのまま返して Designer の既定へ戻す", () => {
    const broken = legacy({ type: "tabs" });
    expect(withReferencesPane(broken)).toBe(broken);
    expect(usableDesignerLayout(broken)).toBeNull();
    const nested = legacy({ type: "split", direction: "row", sizes: [1] });
    expect(withReferencesPane(nested)).toBe(nested);
    expect(usableDesignerLayout(nested)).toBeNull();
  });

  it("配列でない floating や null の項目の旧保存値も、例外にせず Designer の既定へ戻す", () => {
    const project = { type: "panel", id: "left", title: "プロジェクト" };
    const objectFloating = JSON.stringify({
      schema: 1,
      panels: ["left", "layers", "parts", "center", "right"],
      layout: { version: 4, floating: {}, docked: row(project) },
    });
    expect(withReferencesPane(objectFloating)).toBe(objectFloating);
    expect(usableDesignerLayout(objectFloating)).toBeNull();
    const nullFloating = legacy(row(project), [null]);
    expect(withReferencesPane(nullFloating)).toBe(nullFloating);
    expect(usableDesignerLayout(nullFloating)).toBeNull();
  });
});
