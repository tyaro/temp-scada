import { describe, expect, it, vi } from "vitest";
import {
  createHubApplyHost,
  hubApplyConfirmText,
  hubApplyDiffText,
  hubApplyNeeded,
  hubApplyReasonText,
  hubChangeRefusedText,
  hubAppliedText,
  writeKeyMissing,
  type HubApplyView,
} from "./hub-apply";
import { HubApplyState } from "./hub-apply.svelte";

const A = "http://hub-a:8722";
const B = "http://hub-b:8722";

const view = (
  appliedEndpoint: string | null,
  savedEndpoint: string | null,
  writeKeyEndpoint: string | null = null,
  savedMatchesApplied: boolean = appliedEndpoint === savedEndpoint,
): HubApplyView => ({
  appliedEndpoint,
  savedEndpoint,
  writeKeyEndpoint,
  savedMatchesApplied,
  savedToken: savedEndpoint ? `token:${savedEndpoint}` : null,
});

describe("hub apply (PR-E2)", () => {
  it("asks for the application only when the saved Hub differs", () => {
    expect(hubApplyNeeded(view(A, A))).toBe(false);
    expect(hubApplyNeeded(view(A, B))).toBe(true);
    expect(hubApplyNeeded(view(null, B))).toBe(true);
    expect(hubApplyNeeded(view(A, null))).toBe(false);
    expect(hubApplyNeeded(null)).toBe(false);
  });

  it("asks for the application when only the read key differs", () => {
    const same = view(A, A, A, false);
    expect(hubApplyNeeded(same)).toBe(true);
    expect(hubApplyDiffText(same)).toContain("読み用キー");
    expect(hubApplyDiffText(same)).toContain("違います");
    expect(hubApplyDiffText(view(A, B))).not.toContain("読み用キー");
    const text = hubApplyConfirmText(same);
    expect(text).toContain("同じ Hub のまま、新しい記録で読み直します");
    expect(text).not.toContain("の先が");
    expect(hubApplyNeeded(view(A, A, A, true))).toBe(false);
  });

  it("warns that a Hub without its write key cannot be written", () => {
    expect(writeKeyMissing(view(A, B, A))).toBe(true);
    expect(writeKeyMissing(view(A, B, null))).toBe(true);
    expect(writeKeyMissing(view(A, B, B))).toBe(false);
    const text = hubApplyConfirmText(view(A, B, A));
    expect(text).toContain(`server の読取りと書込みの先が ${B} に替わります`);
    expect(text).toContain("共有の端末の表示と書込みもこの Hub に替わります");
    expect(text).toContain("切替の間は書けません");
    expect(text).toContain("確かめ中の書込みの確認は閉じます（R5）");
    expect(text).toContain("no_writer");
    expect(hubApplyConfirmText(view(A, B, B))).not.toContain("no_writer");
    expect(hubAppliedText(view(B, B, A))).toContain("書込みはできません");
    expect(hubAppliedText(view(B, B, B))).toBe(`運用に適用しました: ${B}`);
  });

  it("names why nothing was applied", () => {
    expect(hubApplyReasonText("no_server")).toContain("server を持たない");
    expect(hubApplyReasonText("no_saved_hub")).toContain("接続先が無い");
    expect(hubApplyReasonText("saved_hub_unreadable")).toContain("読めない");
    expect(hubApplyReasonText("other")).toContain("other");
    expect(hubApplyReasonText("unauthorized")).toContain(
      "管理者のログインが必要",
    );
  });

  it("names a refusal of a Hub change, and nothing else", () => {
    expect(hubChangeRefusedText("unauthorized")).toContain("ログイン");
    expect(hubChangeRefusedText("forbidden")).toContain("管理者だけ");
    expect(hubChangeRefusedText("auth_unavailable")).toContain("認証の状態");
    expect(hubChangeRefusedText("auth_phase_unavailable")).toContain("移行");
    expect(hubChangeRefusedText("auth_changed")).toContain("途中で");
    expect(hubChangeRefusedText("hub_no_answer")).toContain("応答がない");
    expect(hubChangeRefusedText("offline")).toBeNull();
    expect(hubChangeRefusedText(new Error("x"))).toBeNull();
  });

  it("calls the commands by name", async () => {
    const invoke = vi.fn(async () => view(A, B));
    const host = createHubApplyHost(invoke as never);
    await host.applied();
    await host.apply("tok");
    expect(invoke.mock.calls.map((call) => (call as unknown[])[0])).toEqual([
      "server_hub_applied",
      "server_hub_apply",
    ]);
    // The stamp of the record the window showed goes with the command.
    expect((invoke.mock.calls[1] as unknown[])[1]).toEqual({
      savedToken: "tok",
    });
  });

  it("sends the stamp shown when the confirmation opened", async () => {
    let saved = view(A, B, B);
    const apply = vi.fn(async (_token: string) => view(B, B, B));
    const state = new HubApplyState({ applied: async () => saved, apply });
    await state.refresh();
    state.ask();
    // A record saved later is read, but the confirmation keeps its stamp.
    saved = { ...view(A, B, B), savedToken: "token:newer" };
    await state.refresh();
    await state.confirm();
    expect(apply).toHaveBeenCalledWith(`token:${B}`);
  });

  it("keeps the confirmation's text and stamp as they were when it opened", async () => {
    const C = "http://hub-c:8722";
    let saved = view(A, B, B);
    const apply = vi.fn(async (_token: string) => view(B, B, B));
    const state = new HubApplyState({ applied: async () => saved, apply });
    await state.refresh();
    state.ask();
    const text = hubApplyConfirmText(state.pinned!);
    expect(text).toContain(B);
    // Another Hub is saved and read while the confirmation is open.
    saved = view(A, C, C);
    await state.refresh();
    expect(state.view?.savedEndpoint).toBe(C);
    expect(state.pinned?.savedEndpoint).toBe(B);
    expect(hubApplyConfirmText(state.pinned!)).toBe(text);
    await state.confirm();
    expect(apply).toHaveBeenCalledWith(`token:${B}`);
  });

  it("cannot apply while a Hub connection is tried", async () => {
    const apply = vi.fn(async (_token: string) => view(B, B, B));
    const applied = vi.fn(async () => view(A, B, B));
    const state = new HubApplyState({ applied, apply });
    await state.refresh();
    state.ask();
    expect(state.confirming).toBe(true);
    // A connection starts: the open confirmation closes without sending.
    state.beginConnect();
    expect(state.confirming).toBe(false);
    await state.confirm();
    state.ask();
    expect(state.confirming).toBe(false);
    expect(apply).not.toHaveBeenCalled();
    // After the try the record is read again, then it can be applied.
    await state.endConnect();
    expect(state.connecting).toBe(false);
    expect(applied).toHaveBeenCalledTimes(2);
    state.ask();
    await state.confirm();
    expect(apply).toHaveBeenCalledTimes(1);
  });

  it("tells that the saved record changed, and reads it again", async () => {
    expect(hubApplyReasonText("saved_hub_changed")).toBe(
      "確認の間に保存済みの Hub の記録が替わりました。適用していません。表示を確かめ直してください。",
    );
    const applied = vi.fn(async () => view(A, B));
    const state = new HubApplyState({
      applied,
      apply: async () => {
        throw "saved_hub_changed";
      },
    });
    await state.refresh();
    state.ask();
    await state.confirm();
    expect(state.result?.ok).toBe(false);
    expect(state.result?.text).toContain("記録が替わりました");
    expect(applied).toHaveBeenCalledTimes(2);
  });

  it("applies once on confirmation and never on cancel", async () => {
    const apply = vi.fn(async () => view(B, B, B));
    const state = new HubApplyState({
      applied: async () => view(A, B, B),
      apply,
    });
    await state.refresh();
    state.ask();
    expect(state.confirming).toBe(true);
    state.cancel();
    expect(state.confirming).toBe(false);
    await state.confirm();
    expect(apply).not.toHaveBeenCalled();

    state.ask();
    await state.confirm();
    expect(apply).toHaveBeenCalledTimes(1);
    expect(state.view).toEqual(view(B, B, B));
    expect(state.result).toEqual({
      ok: true,
      text: `運用に適用しました: ${B}`,
    });
  });

  it("shows the refusal and reads the views again", async () => {
    const applied = vi.fn(async () => view(A, B));
    const state = new HubApplyState({
      applied,
      apply: async () => {
        throw "no_saved_hub";
      },
    });
    await state.refresh();
    state.ask();
    await state.confirm();
    expect(state.result?.ok).toBe(false);
    expect(state.result?.text).toContain("接続先が無い");
    expect(applied).toHaveBeenCalledTimes(2);
  });

  it("hides the section where the server cannot be asked", async () => {
    const state = new HubApplyState({
      applied: async () => {
        throw "no_server";
      },
      apply: async () => view(A, A),
    });
    await state.refresh();
    expect(state.view).toBeNull();
    state.ask();
    expect(state.confirming).toBe(false);
  });
});
