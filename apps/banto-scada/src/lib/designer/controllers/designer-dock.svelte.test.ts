import { flushSync } from "svelte";
import { describe, expect, it } from "vitest";
import type { DockPanelChangeOutcome, DockState } from "@banto/dock-svelte";
import { DESIGNER_PANE_IDS } from "../dock-layout";
import {
  createDesignerDock,
  type DesignerDockView,
} from "./designer-dock.svelte";

/**
 * 承認を待たせる dock のモック。`setVisible` は `release` するまで終わらない。上流と同じく、
 * 承認待ちの間に同じ pane へ逆の値を頼むと最新の値が勝ち、古い依頼は `stale` になる。
 */
function delayedDock(narrow = false) {
  const visible = $state<Record<string, boolean>>(
    Object.fromEntries(
      Object.values(DESIGNER_PANE_IDS).map((id) => [id, true]),
    ),
  );
  const wanted = new Map<string, boolean>();
  const pending: (() => void)[] = [];
  const calls: string[] = [];
  // 左の表のタブ（広い表示）と引き出し（狭い表示）。上流と同じく、出した左のパネルが
  // 表のタブになり、狭い表示では隠れていたものを出すと左右を問わずその引き出しが開く
  // （上流 `revealNarrow` は適用の後に `openFlyout` を呼ぶ）。
  const leftIds: string[] = [
    DESIGNER_PANE_IDS.project,
    DESIGNER_PANE_IDS.layers,
    DESIGNER_PANE_IDS.parts,
    DESIGNER_PANE_IDS.references,
  ];
  const state = { front: "", flyout: null as string | null };
  const dock = {
    layout: { docked: null, floating: [], autoHidden: [] },
    isAutoHidden: (id: string) => narrow && (visible[id] ?? false),
    get flyoutPanel() {
      return state.flyout;
    },
    openFlyout(id: string) {
      state.flyout = id;
    },
    closeFlyout() {
      state.flyout = null;
    },
  } as unknown as DockState;
  const view: DesignerDockView = {
    isVisible: (id) => visible[id] ?? false,
    setVisible(id, want) {
      calls.push(`${id}:${want}`);
      wanted.set(id, want);
      return new Promise<DockPanelChangeOutcome>((resolve) =>
        pending.push(() => {
          if (wanted.get(id) !== want) return resolve("stale");
          const revealed = want && !visible[id];
          visible[id] = want;
          if (narrow) {
            if (revealed) state.flyout = id;
          } else if (want && leftIds.includes(id)) state.front = id;
          resolve("applied");
        }),
      );
    },
    restoreLayout: () => Promise.resolve("applied"),
  };
  const settle = async () => {
    for (let i = 0; i < 5; i++) await Promise.resolve();
    flushSync();
  };
  /** 待っている最も古い依頼を 1 つ通す。 */
  async function releaseOne() {
    pending.shift()?.();
    await settle();
  }
  /** 待っている依頼を順にすべて通す（通した後に出た依頼も）。 */
  async function release() {
    await settle();
    while (pending.length) await releaseOne();
  }
  return { view, dock, state, visible, calls, release, releaseOne };
}

// vitest は node（サーバー側の Svelte）で動くので、$effect は走らない。ここで確かめるのは
// アプリの側から出す依頼の順番と打ち切り（dock の側の変化の取り込みは e2e で確かめる）。
function setup(narrow = false) {
  const fake = delayedDock(narrow);
  const controller = createDesignerDock(fake.dock, {
    mode: "edit",
    previewFullscreen: false,
    narrow,
    narrowShown: narrow,
    inspectorWanted: true,
    inspectorAdoptable: true,
    adoptInspector() {},
  });
  controller.view = fake.view;
  return { ...fake, controller };
}

describe("createDesignerDock", () => {
  it("keeps the tag references hidden by default and shows them on request", async () => {
    const { controller, visible, release } = setup();
    expect(controller.isLeftPaneShown("references")).toBe(false);
    void controller.showLeftPane("references");
    await release();
    expect(controller.isLeftPaneShown("references")).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.references]).toBe(true);
  });

  it("lets a later show win over a hide-all still waiting for approval", async () => {
    const { controller, visible, calls, release } = setup();
    // 「左パネルを隠す」: Project の非表示が承認待ちの間に「左パネルを表示」。
    void controller.setSidebar(false);
    expect(calls).toEqual(["left:false"]);
    void controller.setSidebar(true);
    // 見た目はまだ出ているが、最新の希望を dock へ伝えて古い依頼を失効させる。
    expect(calls).toEqual(["left:false", "left:true"]);
    await release();

    // 古い一括の依頼は打ち切られ、レイヤー・部品を隠さない。
    expect(calls).toEqual(["left:false", "left:true"]);
    expect(visible[DESIGNER_PANE_IDS.project]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(controller.showSidebar).toBe(true);
  });

  it("stops an old batch after each await once a later request owns its panes", async () => {
    const { controller, visible, calls, release, releaseOne } = setup();
    void controller.setSidebar(false);
    // Project の非表示が通った後、レイヤーの非表示を待つ間に「左パネルを表示」。
    await releaseOne();
    expect(visible[DESIGNER_PANE_IDS.project]).toBe(false);
    expect(calls).toEqual(["left:false", "layers:false"]);
    void controller.setSidebar(true);
    await release();
    expect(visible[DESIGNER_PANE_IDS.project]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(calls).not.toContain("parts:false");
    expect(controller.showSidebar).toBe(true);
  });

  /**
   * Project が表の状態で左を隠し、一括の表示の最初の依頼（Project）を待つ間に
   * 「部品」を明示に出す。一括の残り（レイヤー）が表を奪っても、終わったときに
   * 部品を表に戻す（Project を選び直さない・引き出しを閉じない）。
   */
  async function showPartsDuringRevealAll(narrow: boolean) {
    const fake = setup(narrow);
    const { controller, release, releaseOne, calls } = fake;
    void controller.setSidebar(false);
    await release();
    expect(controller.showSidebar).toBe(false);
    calls.length = 0;
    void controller.setSidebar(true);
    expect(calls).toEqual(["left:true"]);
    void controller.showLeftPane("parts");
    expect(calls).toEqual(["left:true", "parts:true"]);
    // Project が通ると一括はレイヤーへ進む（部品は後の依頼が持ち主なので飛ばす）。
    await releaseOne();
    expect(calls).toEqual(["left:true", "parts:true", "layers:true"]);
    await release();
    return fake;
  }

  it("keeps a later explicit tab in front after an old reveal-all (wide)", async () => {
    const { state, visible } = await showPartsDuringRevealAll(false);
    expect(visible[DESIGNER_PANE_IDS.project]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(true);
    expect(state.front).toBe(DESIGNER_PANE_IDS.parts);
  });

  it("keeps a later explicit drawer open after an old reveal-all (narrow)", async () => {
    const { state, visible } = await showPartsDuringRevealAll(true);
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(true);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.parts);
  });

  it("keeps a later Inspector drawer open after an old reveal-all (narrow)", async () => {
    const { controller, state, visible, calls, release, releaseOne } =
      setup(true);
    void controller.setSidebar(false);
    await release();
    calls.length = 0;
    // 左の一括の表示の最初の依頼（Project）を待つ間に、帯の Inspector を明示に開く（F2 など）。
    void controller.setSidebar(true);
    expect(calls).toEqual(["left:true"]);
    await controller.revealInspector();
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.inspector);
    // 一括の残りを出すたびに上流は引き出しを左へ切り替えるが、終わったときに Inspector へ戻す。
    await releaseOne();
    await release();
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.inspector);
  });

  it("keeps a later Inspector drawer closed when Esc closed it during an old reveal-all (narrow)", async () => {
    const { controller, state, visible, release, releaseOne } = setup(true);
    void controller.setSidebar(false);
    await release();
    void controller.setSidebar(true);
    await controller.revealInspector();
    // node では effect が動かないので、引き出しの変化は effect の代わりに伝える。
    controller.noteFlyout(state.flyout);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.inspector);
    // 利用者が Esc で閉じる（上流は直接閉じ、アプリには依頼が来ない）。
    state.flyout = null;
    controller.noteFlyout(null);
    await releaseOne();
    await release();
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(state.flyout).toBe(null);
  });

  /**
   * 左を隠し、Inspector を帯から外した状態で `revealInspector()` を呼ぶ（承認待ちにする）。
   * docs/reviews/dock-d2-leftovers-2026-11-26.md §3 の再現の前半。
   */
  async function revealInspectorPending() {
    const fake = setup(true);
    const { controller, visible, calls, release } = fake;
    void controller.setSidebar(false);
    await release();
    visible[DESIGNER_PANE_IDS.inspector] = false;
    calls.length = 0;
    const revealed = controller.revealInspector();
    expect(calls).toEqual(["right:true"]);
    return { ...fake, revealed };
  }

  it("keeps the Inspector drawer open when a reveal-all starts while it waits (narrow)", async () => {
    const { controller, state, visible, calls, release, revealed } =
      await revealInspectorPending();
    void controller.setSidebar(true);
    await release();
    await revealed;
    expect(calls).toEqual([
      "right:true",
      "left:true",
      "layers:true",
      "parts:true",
      "references:true",
    ]);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.inspector);
  });

  it("keeps the Inspector drawer open when the narrow band starts while it waits", async () => {
    const { controller, state, visible, calls, release } = setup(true);
    // 狭い表示へ切り替えた直後: dock が左の pane と Inspector を外し、まだ帯に並んでいない。
    for (const pane of ["project", "layers", "parts", "inspector"] as const)
      visible[DESIGNER_PANE_IDS[pane]] = false;
    const revealed = controller.revealInspector();
    // 狭い表示の effect の代わりに、出しておく左のパネルを帯へ並べる処理を呼ぶ。
    void controller.bandLeftPanes();
    await release();
    await revealed;
    expect(calls).toEqual([
      "right:true",
      "left:true",
      "layers:true",
      "parts:true",
    ]);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.inspector);
  });

  it("does not reopen the Inspector drawer after it opened and the user switched left (narrow)", async () => {
    const { controller, state, release, revealed } =
      await revealInspectorPending();
    await release();
    await revealed;
    controller.noteFlyout(state.flyout);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.inspector);
    // 利用者が帯のタブで左の引き出しへ切り替える（上流が直接切り替え、閉じたとは数えない）。
    state.flyout = DESIGNER_PANE_IDS.project;
    controller.noteFlyout(state.flyout);
    void controller.setSidebar(true);
    await release();
    expect(state.flyout).toBe(null);
  });

  it("lets a left tab chosen while the Inspector waits win (narrow)", async () => {
    const { controller, state, release, revealed } =
      await revealInspectorPending();
    void controller.setSidebar(true);
    void controller.showLeftPane("parts");
    await release();
    await revealed;
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.parts);
  });

  it("keeps a band tab pressed while the Inspector waits (narrow)", async () => {
    const { controller, dock, state, visible, release } = setup(true);
    controller.noteFlyout(state.flyout);
    visible[DESIGNER_PANE_IDS.inspector] = false;
    const revealed = controller.revealInspector();
    // 利用者が端の帯にある Project のタブを押す（上流の DockAutoHide は直接 openFlyout を呼ぶ）。
    dock.openFlyout(DESIGNER_PANE_IDS.project);
    controller.noteFlyout(state.flyout);
    // Inspector の表示が適用されると、上流（モック）は Inspector の引き出しを開く。一括の
    // 処理は無いので、依頼の後で Project へ戻す（#424 再レビュー P2）。
    await release();
    await revealed;
    controller.noteFlyout(state.flyout);
    expect(visible[DESIGNER_PANE_IDS.inspector]).toBe(true);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.project);
  });

  it("keeps the drawer closed when a band tab was opened then closed while the Inspector waits (narrow)", async () => {
    const { controller, dock, state, visible, release } = setup(true);
    controller.noteFlyout(state.flyout);
    visible[DESIGNER_PANE_IDS.inspector] = false;
    const revealed = controller.revealInspector();
    // 利用者が端の帯の Project のタブを押して開き、同じタブをもう一度押して閉じる。
    dock.openFlyout(DESIGNER_PANE_IDS.project);
    controller.noteFlyout(state.flyout);
    dock.closeFlyout();
    controller.noteFlyout(state.flyout);
    // Inspector の表示が適用されると、上流（モック）は Inspector の引き出しを開く。最後の
    // 操作は「閉じる」なので、その古い依頼が開いた引き出しを閉じる（#424 再レビュー P2）。
    await release();
    await revealed;
    controller.noteFlyout(state.flyout);
    expect(visible[DESIGNER_PANE_IDS.inspector]).toBe(true);
    expect(state.flyout).toBeNull();
  });

  it("keeps a band tab pressed while the Inspector and the band wait, past upstream auto-opens (narrow)", async () => {
    const { controller, dock, state, visible, calls, releaseOne } = setup(true);
    controller.noteFlyout(state.flyout);
    // Project だけが帯にあり、レイヤー・部品・Inspector は帯から外れている。
    for (const pane of ["layers", "parts", "inspector"] as const)
      visible[DESIGNER_PANE_IDS[pane]] = false;
    const revealed = controller.revealInspector();
    void controller.bandLeftPanes();
    dock.openFlyout(DESIGNER_PANE_IDS.project);
    controller.noteFlyout(state.flyout);
    // 1 つずつ承認を通す。上流（モック）はレイヤー・部品を出すたびにその引き出しを開く
    // （アプリは適用の後に Project へ戻す）。effect の代わりに、引き出しが変わったその場で
    // 伝える（戻す前の自動で開いたものも見る）。
    let flyout = state.flyout;
    const opened: (string | null)[] = [];
    Object.defineProperty(state, "flyout", {
      get: () => flyout,
      set(open: string | null) {
        flyout = open;
        opened.push(open);
        controller.noteFlyout(open);
      },
    });
    for (let released = 0; calls.length > released; released++)
      await releaseOne();
    await revealed;
    expect(calls).toEqual(["right:true", "layers:true", "parts:true"]);
    expect(opened).toContain(DESIGNER_PANE_IDS.layers);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.project);
  });

  it("does not take the drawer's own reveal for a band tab press (narrow)", async () => {
    const { controller, state, visible, release } = setup(true);
    // effect の代わりに、引き出しが変わったその場で伝える（承認の結果を受け取る前にも
    // 見ることがある）。
    let flyout = state.flyout;
    const opened: (string | null)[] = [];
    Object.defineProperty(state, "flyout", {
      get: () => flyout,
      set(open: string | null) {
        flyout = open;
        opened.push(open);
        controller.noteFlyout(open);
      },
    });
    for (const pane of ["layers", "inspector"] as const)
      visible[DESIGNER_PANE_IDS[pane]] = false;
    const revealed = controller.revealInspector();
    void controller.bandLeftPanes();
    await release();
    await revealed;
    // 上流（モック）がレイヤーを出して開いた引き出しを、利用者の選択にしない。
    expect(opened).toContain(DESIGNER_PANE_IDS.layers);
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.inspector);
  });

  it("closes the left drawer after a narrow reveal-all with no later choice", async () => {
    const { controller, state, release } = setup(true);
    void controller.setSidebar(false);
    await release();
    void controller.setSidebar(true);
    await release();
    expect(state.flyout).toBe(null);
  });

  it("still picks the previous front tab when no later choice was made", async () => {
    const { controller, state, release } = setup();
    void controller.setSidebar(false);
    await release();
    void controller.setSidebar(true);
    await release();
    expect(state.front).toBe(DESIGNER_PANE_IDS.project);
  });

  // #331 D3b: 「表示」メニューの左の 3 つの個別の項目。
  it("hides one left pane and keeps the others and the sidebar shown", async () => {
    const { controller, visible, calls, release } = setup();
    void controller.setLeftPane("layers", false);
    await release();
    expect(calls).toEqual(["layers:false"]);
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(false);
    expect(visible[DESIGNER_PANE_IDS.project]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(controller.isLeftPaneShown("layers")).toBe(false);
    expect(controller.showSidebar).toBe(true);
  });

  it("counts the sidebar hidden once every left pane is hidden one by one", async () => {
    const { controller, release } = setup();
    for (const pane of ["project", "layers", "parts"] as const)
      void controller.setLeftPane(pane, false);
    await release();
    expect(controller.showSidebar).toBe(false);
    // 「左パネルを表示」はすべてを戻す。
    void controller.setSidebar(true);
    await release();
    expect(controller.isLeftPaneShown("layers")).toBe(true);
    expect(controller.showSidebar).toBe(true);
  });

  it("shows a hidden left pane as the front tab (wide)", async () => {
    const { controller, state, visible, release } = setup();
    void controller.setLeftPane("parts", false);
    await release();
    void controller.setLeftPane("parts", true);
    await release();
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(state.front).toBe(DESIGNER_PANE_IDS.parts);
  });

  it("opens the drawer of a left pane already in the edge band (narrow)", async () => {
    const { controller, state, release } = setup(true);
    expect(state.flyout).toBe(null);
    void controller.setLeftPane("layers", true);
    await release();
    expect(state.flyout).toBe(DESIGNER_PANE_IDS.layers);
  });

  it("lets a later single hide win over an old reveal-all", async () => {
    const { controller, visible, release, releaseOne } = setup();
    void controller.setSidebar(false);
    await release();
    void controller.setSidebar(true);
    void controller.setLeftPane("parts", false);
    await releaseOne();
    await release();
    expect(visible[DESIGNER_PANE_IDS.project]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(false);
    expect(controller.isLeftPaneShown("parts")).toBe(false);
  });

  it("puts back the individual left panes kept before hide-all (#418 review)", async () => {
    const { controller, visible, release } = setup();
    void controller.setLeftPane("layers", false);
    await release();
    const kept = controller.leftPanes();
    void controller.setSidebar(false);
    await release();
    void controller.setLeftPanes(kept);
    await release();
    expect(visible[DESIGNER_PANE_IDS.project]).toBe(true);
    expect(visible[DESIGNER_PANE_IDS.layers]).toBe(false);
    expect(visible[DESIGNER_PANE_IDS.parts]).toBe(true);
    expect(controller.isLeftPaneShown("layers")).toBe(false);
  });
});
