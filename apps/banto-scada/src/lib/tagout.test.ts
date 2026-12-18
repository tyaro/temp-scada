import { describe, expect, it } from "vitest";
import {
  createLostTagChanges,
  LOST_TAG_CHANGE_SETTLED_TEXT,
  LOST_TAG_CHANGE_UNSETTLED_TEXT,
  lostTagChangeSettled,
  tagChangeKey,
  asTagoutError,
  createSimulatedTagoutHost,
  createTagoutHost,
  createTagoutMirror,
  NOT_TRACKING,
  recheckTagChange,
  requestTagChange,
  equipmentTagView,
  isOutcomeUnknown,
  tagoutErrorText,
  MAX_TAG_REASON_CHARS,
  normalizeTagReason,
  SIMULATED_TAG_USER,
  tagBlockText,
  tagChangePendingText,
  TAGOUT_CHANGED_EVENT,
  TAG_OPERATOR_DENIED_TEXT,
  TAG_OPERATOR_TRANSITIONING_TEXT,
  TAG_OPERATOR_UNKNOWN_TEXT,
  tagOperator,
  tagOperatorChanged,
  tagPlacedByText,
  tagSummary,
  tagUserText,
  type TagOperatorAuth,
  type EquipmentTag,
  type TagList,
  type TagoutHost,
  type TagoutSnapshot,
} from "./tagout";

function tag(overrides: Partial<EquipmentTag> = {}): EquipmentTag {
  return {
    id: "tag-1",
    projectId: "p1",
    equipmentId: "e1",
    equipmentCode: "P-101",
    placedBy: "未ログイン",
    placedAtMs: Date.UTC(2026, 11, 7, 1, 2, 3),
    placedFrom: { name: "server の端末" },
    reason: "ポンプの点検\n2 行目",
    targets: ["PLC1.D100"],
    ...overrides,
  };
}

const loaded = (list: TagList, tracking = true): TagoutSnapshot => ({
  kind: "loaded",
  list,
  tracking,
});

describe("normalizeTagReason", () => {
  it("trims and follows the server's rules", () => {
    expect(normalizeTagReason("  点検  ")).toEqual({ ok: true, value: "点検" });
    expect(normalizeTagReason("   ")).toEqual({ ok: true, value: null });
    expect(normalizeTagReason("a\nb").ok).toBe(false);
    expect(normalizeTagReason("あ".repeat(MAX_TAG_REASON_CHARS)).ok).toBe(true);
    expect(normalizeTagReason("あ".repeat(MAX_TAG_REASON_CHARS + 1)).ok).toBe(
      false,
    );
    // 文字数は code point で数える（サロゲートの組は 1 文字）。
    expect(normalizeTagReason("𠀋".repeat(MAX_TAG_REASON_CHARS)).ok).toBe(true);
  });
});

describe("equipmentTagView", () => {
  it("matches the tag by the Project and the equipment", () => {
    const list = { tagout: { state: "ready" as const }, tags: [tag()] };
    expect(equipmentTagView(loaded(list), "p1", "e1")).toMatchObject({
      kind: "tagged",
      checkable: true,
    });
    expect(equipmentTagView(loaded(list), "p1", "e2")).toEqual({
      kind: "clear",
    });
    expect(equipmentTagView(loaded(list), "p2", "e1")).toEqual({
      kind: "clear",
    });
  });

  it("does not let a list it cannot follow look clear", () => {
    const list = { tagout: { state: "ready" as const }, tags: [tag()] };
    expect(equipmentTagView(loaded(list, false), "p1", "e2")).toEqual({
      kind: "loading",
    });
    // 札のある機器は、知らせを受けられる前でも札を出す。
    expect(equipmentTagView(loaded(list, false), "p1", "e1").kind).toBe(
      "tagged",
    );
  });

  it("does not let an untrusted tag state look clear", () => {
    const list: TagList = {
      tagout: { state: "needs_reconcile", cause: "restored" },
      tags: [tag()],
    };
    expect(equipmentTagView(loaded(list), "p1", "e1")).toMatchObject({
      kind: "tagged",
      checkable: false,
    });
    const other = equipmentTagView(loaded(list), "p1", "e2");
    expect(other.kind).toBe("unknown");
    expect(tagBlockText(other)).toContain("照合");
  });

  it("lets the equipment be tagged while the server waits for reconciling (S9b-5 段 32)", () => {
    // server は照合待ちの間も掛け外しを受ける（#505 オーナー）。
    const reconciling: TagList = {
      tagout: { state: "needs_reconcile", cause: "restored" },
      tags: [],
    };
    expect(equipmentTagView(loaded(reconciling), "p1", "e1")).toMatchObject({
      kind: "unknown",
      placeable: true,
    });
    // 知らせを受けられる前でも、照合待ちと読めた一覧なら掛けられる（重なれば server が拒む）。
    expect(
      equipmentTagView(loaded(reconciling, false), "p1", "e1"),
    ).toMatchObject({ kind: "unknown", placeable: true });
    // 札の記録を読めない・届かないときは掛けられない。
    const unavailable: TagList = {
      tagout: { state: "unavailable", message: "x" },
      tags: [],
    };
    expect(equipmentTagView(loaded(unavailable), "p1", "e1")).toMatchObject({
      kind: "unknown",
      placeable: false,
    });
    expect(
      equipmentTagView(
        { kind: "failed", error: { code: "unreachable", message: "" } },
        "p1",
        "e1",
      ),
    ).toMatchObject({ kind: "unknown", placeable: false });
  });

  it("blocks the operation rows unless the equipment is clear", () => {
    expect(tagBlockText({ kind: "clear" })).toBeNull();
    expect(tagBlockText({ kind: "loading" })).not.toBeNull();
    const failed = equipmentTagView(
      { kind: "failed", error: { code: "unreachable", message: "" } },
      "p1",
      "e1",
    );
    expect(tagBlockText(failed)).toBe(
      "札を確かめられないため書けません（scada-server に接続できません）",
    );
    const tagged = equipmentTagView(
      loaded({ tagout: { state: "ready" }, tags: [tag()] }),
      "p1",
      "e1",
    );
    // 理由は最初の行だけ。
    expect(tagBlockText(tagged)).toMatch(
      /^操作禁止の札が掛かっています（未ログイン・2026-12-07 \d\d:02:03・ポンプの点検）$/,
    );
  });
});

describe("asTagoutError", () => {
  it("keeps the server's code and maps the rest", () => {
    expect(asTagoutError({ code: "already_tagged", message: "m" })).toEqual({
      code: "already_tagged",
      message: "m",
    });
    expect(asTagoutError("runtimeOnly").code).toBe("invalid_request");
    expect(asTagoutError(new Error("ipc")).code).toBe("unreachable");
  });
});

describe("createTagoutHost", () => {
  it("calls the commands and listens to both changes", async () => {
    const calls: [string, unknown][] = [];
    const invoke = async (command: string, args?: unknown) => {
      calls.push([command, args]);
      if (command === "tagout_place")
        throw { code: "auth_unavailable", message: "x" };
      return { tagout: { state: "ready" }, tags: [] };
    };
    const listened: string[] = [];
    const stopped: string[] = [];
    const host = createTagoutHost(invoke, async (event) => {
      listened.push(event);
      return () => stopped.push(event);
    });
    expect(host.simulated).toBe(false);
    await host.list();
    await expect(
      host.place(
        {
          projectId: "p1",
          projectDigest: "sha256:0",
          equipmentId: "e1",
          reason: "r",
        },
        "local:7",
      ),
    ).rejects.toEqual({ code: "auth_unavailable", message: "x" });
    await host.remove(
      { projectId: "p1", equipmentId: "e1", tagId: "t" },
      "local:7",
    );
    expect(calls.map(([c]) => c)).toEqual([
      "tagout_list",
      "tagout_place",
      "tagout_remove",
    ]);
    // The user the dialog showed goes with the request (§7, #594 owner).
    expect(calls[1][1]).toMatchObject({ operator: "local:7" });
    expect(calls[2][1]).toEqual({
      request: { projectId: "p1", equipmentId: "e1", tagId: "t" },
      operator: "local:7",
    });
    const stop = await host.onChange(() => {});
    expect(listened).toEqual([TAGOUT_CHANGED_EVENT, "server_status_changed"]);
    stop();
    expect(stopped).toHaveLength(2);
  });
});

describe("createTagoutHost registration", () => {
  it("undoes a partial registration and reports the refusal", async () => {
    const stopped: string[] = [];
    const host = createTagoutHost(
      async () => undefined,
      async (event) => {
        if (event === "server_status_changed") throw new Error("denied");
        return () => stopped.push(event);
      },
    );
    await expect(host.onChange(() => {})).rejects.toThrow("denied");
    expect(stopped).toEqual([TAGOUT_CHANGED_EVENT]);
  });
});

describe("createSimulatedTagoutHost", () => {
  const make = () =>
    createSimulatedTagoutHost({
      equipmentCode: (projectId, equipmentId) =>
        projectId === "p1" && equipmentId !== "gone"
          ? `${equipmentId}-code`
          : null,
      now: () => 1000,
      newId: () => "sim-1",
    });

  it("places and removes like the server", async () => {
    const host = make();
    let changes = 0;
    await host.onChange(() => changes++);
    const placed = await host.place({
      projectId: "p1",
      projectDigest: "d",
      equipmentId: "e1",
      reason: "  点検 ",
    });
    expect(placed).toMatchObject({
      equipmentCode: "e1-code",
      placedBy: SIMULATED_TAG_USER,
      reason: "点検",
      placedAtMs: 1000,
    });
    await expect(
      host.place({
        projectId: "p1",
        projectDigest: "d",
        equipmentId: "e1",
        reason: "x",
      }),
    ).rejects.toMatchObject({ code: "already_tagged" });
    await expect(
      host.remove({ projectId: "p1", equipmentId: "e1", tagId: "other" }),
    ).rejects.toMatchObject({ code: "tag_changed" });
    await host.remove({ projectId: "p1", equipmentId: "e1", tagId: "sim-1" });
    expect((await host.list()).tags).toEqual([]);
    expect(changes).toBe(2);
  });

  it("tells whether an equipment is tagged and clears on reset", async () => {
    const host = make();
    let changes = 0;
    await host.onChange(() => changes++);
    host.reset();
    expect(changes).toBe(0);
    await host.place({
      projectId: "p1",
      projectDigest: "d",
      equipmentId: "e1",
      reason: "r",
    });
    expect(host.tagged("p1", "e1")).toBe(true);
    expect(host.tagged("p1", "e2")).toBe(false);
    host.reset();
    expect(host.tagged("p1", "e1")).toBe(false);
    expect(changes).toBe(2);
  });

  it("refuses a blank reason and an equipment not in the Project", async () => {
    const host = make();
    await expect(
      host.place({
        projectId: "p1",
        projectDigest: "d",
        equipmentId: "e1",
        reason: " ",
      }),
    ).rejects.toMatchObject({ code: "invalid_request" });
    await expect(
      host.place({
        projectId: "p1",
        projectDigest: "d",
        equipmentId: "gone",
        reason: "r",
      }),
    ).rejects.toMatchObject({ code: "unknown_equipment" });
    expect(host.tags()).toEqual([]);
  });
});

describe("createTagoutMirror", () => {
  it("does not trust the old clear list while a change is being read (#494 owner)", async () => {
    const answers: ((list: TagList) => void)[] = [];
    let fire: () => void = () => {};
    const host: TagoutHost = {
      simulated: false,
      list: () => new Promise((resolve) => answers.push(resolve)),
      place: async () => tag(),
      remove: async () => tag(),
      onChange: async (handler) => {
        fire = handler;
        return () => {};
      },
    };
    const mirror = createTagoutMirror(host, () => {});
    await Promise.resolve();
    const known = { tagout: { state: "ready" as const }, tags: [tag()] };
    answers[0](known);
    answers[1](known);
    await new Promise((r) => setTimeout(r, 0));
    expect(equipmentTagView(mirror.current(), "p1", "e2")).toEqual({
      kind: "clear",
    });
    // 知らせの後、答えが届くまでは札の無い機器を押させず、札の印は残す。
    fire();
    expect(mirror.current()).toMatchObject({ rereading: true });
    expect(equipmentTagView(mirror.current(), "p1", "e2")).toEqual({
      kind: "loading",
    });
    expect(equipmentTagView(mirror.current(), "p1", "e1")).toMatchObject({
      kind: "tagged",
    });
    answers[2]({
      tagout: { state: "ready" },
      tags: [tag(), tag({ id: "tag-2", equipmentId: "e2" })],
    });
    await new Promise((r) => setTimeout(r, 0));
    expect(mirror.current()).not.toMatchObject({ rereading: true });
    expect(equipmentTagView(mirror.current(), "p1", "e2")).toMatchObject({
      kind: "tagged",
    });
    mirror.stop();
  });

  it("reads again on a change and keeps only the latest answer", async () => {
    const answers: ((list: TagList) => void)[] = [];
    let fire: () => void = () => {};
    const host: TagoutHost = {
      simulated: false,
      list: () => new Promise((resolve) => answers.push(resolve)),
      place: async () => tag(),
      remove: async () => tag(),
      onChange: async (handler) => {
        fire = handler;
        return () => {};
      },
    };
    const seen: TagoutSnapshot[] = [];
    const mirror = createTagoutMirror(host, (s) => seen.push(s));
    expect(mirror.current()).toEqual({ kind: "loading" });
    await Promise.resolve();
    fire();
    // 最初の読み・登録の後の読み・知らせの読み。
    expect(answers).toHaveLength(3);
    // 新しい読み直しが先に答え、遅れた古い答えは捨てる。
    answers[2]({ tagout: { state: "ready" }, tags: [tag()] });
    await new Promise((r) => setTimeout(r, 0));
    answers[1]({ tagout: { state: "ready" }, tags: [] });
    answers[0]({ tagout: { state: "ready" }, tags: [] });
    await new Promise((r) => setTimeout(r, 0));
    expect(seen).toHaveLength(1);
    expect(mirror.current()).toMatchObject({ kind: "loaded" });
    if (mirror.current().kind === "loaded") {
      expect((mirror.current() as { list: TagList }).list.tags).toHaveLength(1);
    }
    mirror.stop();
  });

  it("reads again once the listener is registered", async () => {
    let tags: EquipmentTag[] = [];
    let registered: () => void = () => {};
    const host: TagoutHost = {
      simulated: false,
      list: async () => ({ tagout: { state: "ready" }, tags: [...tags] }),
      place: async () => tag(),
      remove: async () => tag(),
      onChange: () =>
        new Promise((resolve) => {
          registered = () => resolve(() => {});
        }),
    };
    const mirror = createTagoutMirror(host, () => {});
    await new Promise((r) => setTimeout(r, 0));
    expect(mirror.current()).toMatchObject({ list: { tags: [] } });
    // 登録が済む前に掛かった札は知らせが来ない。登録の後の読み直しで追う。
    tags = [tag()];
    registered();
    await new Promise((r) => setTimeout(r, 0));
    expect(mirror.current()).toMatchObject({ list: { tags: [tag()] } });
    mirror.stop();
  });

  it("does not keep a list it cannot follow and registers again on refresh", async () => {
    let refuse = true;
    let registrations = 0;
    const host: TagoutHost = {
      simulated: false,
      list: async () => ({ tagout: { state: "ready" }, tags: [] }),
      place: async () => tag(),
      remove: async () => tag(),
      onChange: async () => {
        registrations++;
        if (refuse) throw new Error("denied");
        return () => {};
      },
    };
    const mirror = createTagoutMirror(host, () => {});
    await new Promise((r) => setTimeout(r, 0));
    // 一覧が札なしで読めても、知らせを受けられなければ押させない。
    expect(mirror.current()).toMatchObject({
      kind: "failed",
      error: { code: NOT_TRACKING },
    });
    expect(tagBlockText(equipmentTagView(mirror.current(), "p1", "e1"))).toBe(
      "札を確かめられないため書けません（札の変化の知らせを受けられません）",
    );
    refuse = false;
    await mirror.refresh();
    await new Promise((r) => setTimeout(r, 0));
    expect(registrations).toBe(2);
    expect(mirror.current()).toMatchObject({ kind: "loaded", tracking: true });
    mirror.stop();
  });

  it("waits on refresh for the read after a delayed registration", async () => {
    let refuse = true;
    let release: () => void = () => {};
    const host: TagoutHost = {
      simulated: false,
      list: async () => ({ tagout: { state: "ready" }, tags: [] }),
      place: async () => tag(),
      remove: async () => tag(),
      onChange: () => {
        if (refuse) return Promise.reject(new Error("denied"));
        return new Promise((resolve) => {
          release = () => resolve(() => {});
        });
      },
    };
    const mirror = createTagoutMirror(host, () => {});
    await new Promise((r) => setTimeout(r, 0));
    expect(mirror.current()).toMatchObject({ kind: "failed" });
    refuse = false;
    let done = false;
    const refreshing = mirror.refresh().then(() => (done = true));
    await new Promise((r) => setTimeout(r, 0));
    // 登録が済むまでは終わらず、先に読んだ一覧は tracking: false。
    expect(done).toBe(false);
    expect(mirror.current()).toMatchObject({ kind: "loaded", tracking: false });
    release();
    await refreshing;
    expect(mirror.current()).toMatchObject({ kind: "loaded", tracking: true });
    mirror.stop();
  });

  it("leaves no listener behind when stopped before the registration ends", async () => {
    let registered: () => void = () => {};
    let unlistened = 0;
    const host: TagoutHost = {
      simulated: false,
      list: async () => ({ tagout: { state: "ready" }, tags: [] }),
      place: async () => tag(),
      remove: async () => tag(),
      onChange: () =>
        new Promise((resolve) => {
          registered = () => resolve(() => unlistened++);
        }),
    };
    const seen: TagoutSnapshot[] = [];
    const mirror = createTagoutMirror(host, (s) => seen.push(s));
    await new Promise((r) => setTimeout(r, 0));
    expect(mirror.current()).toMatchObject({ tracking: false });
    mirror.stop();
    registered();
    await new Promise((r) => setTimeout(r, 0));
    expect(unlistened).toBe(1);
    expect(seen).toHaveLength(1);
  });

  it("shows a failed read as an error", async () => {
    const host: TagoutHost = {
      simulated: false,
      list: async () => {
        throw { code: "not_registered", message: "" };
      },
      place: async () => tag(),
      remove: async () => tag(),
      onChange: async () => () => {},
    };
    const mirror = createTagoutMirror(host, () => {});
    await new Promise((r) => setTimeout(r, 0));
    expect(mirror.current()).toEqual({
      kind: "failed",
      error: { code: "not_registered", message: "" },
    });
  });
});

describe("requestTagChange (#492 owner)", () => {
  const lost = async () => {
    throw { code: "unreachable", message: "timeout" };
  };

  it("separates a lost answer from whether the list could be read again", async () => {
    const readable = await requestTagChange(lost, async () => true);
    expect(readable).toMatchObject({ kind: "unknown", confirmed: true });
    const unreadable = await requestTagChange(lost, async () => false);
    expect(unreadable).toMatchObject({ kind: "unknown", confirmed: false });
    expect(unreadable.kind === "unknown" && unreadable.text).toContain(
      "一覧も読み直せませんでした",
    );
    const thrown = await requestTagChange(lost, async () => {
      throw new Error("ipc");
    });
    expect(thrown).toMatchObject({ kind: "unknown", confirmed: false });
    // 再確認も送り直さず、読み直しだけ。
    expect(await recheckTagChange(async () => true)).toMatchObject({
      confirmed: true,
    });
  });

  it("reads again after a success and a changed tag, not after other refusals", async () => {
    let rereads = 0;
    const reread = async () => (rereads++, true);
    expect(await requestTagChange(async () => tag(), reread)).toEqual({
      kind: "done",
    });
    expect(rereads).toBe(1);
    const changed = await requestTagChange(async () => {
      throw { code: "tag_changed", message: "" };
    }, reread);
    expect(changed).toMatchObject({ kind: "refused" });
    expect(rereads).toBe(2);
    const auth = await requestTagChange(async () => {
      throw { code: "auth_unavailable", message: "" };
    }, reread);
    expect(auth).toMatchObject({ kind: "refused" });
    expect(rereads).toBe(2);
    // 利用者の断り（tagout-operator-identity §6）は、何も変えていない断り。
    for (const code of ["alarm_permission_denied", "alarm_session_expired"]) {
      const refused = await requestTagChange(async () => {
        throw { code, message: "" };
      }, reread);
      expect(refused).toMatchObject({ kind: "refused" });
      expect(isOutcomeUnknown({ code, message: "" })).toBe(false);
    }
    expect(rereads).toBe(2);
    expect(
      tagoutErrorText({ code: "alarm_permission_denied", message: "" }),
    ).toBe("札の掛け外しには、機器操作の権限を持つ利用者のログインが必要です");
    expect(
      tagoutErrorText({ code: "alarm_session_expired", message: "" }),
    ).toBe(
      "ログインが切れたか、利用者が替わったため、札は変えていません。ログインを確かめてから、もう一度操作してください",
    );
    expect(tagoutErrorText({ code: "auth_unavailable", message: "" })).toBe(
      "利用者を確かめられないため、札は変えていません",
    );
  });

  it("a placement recorded late arrives through the change notice", async () => {
    let tags: EquipmentTag[] = [];
    let fire: () => void = () => {};
    const host: TagoutHost = {
      simulated: false,
      list: async () => ({ tagout: { state: "ready" }, tags: [...tags] }),
      place: lost,
      remove: async () => tag(),
      onChange: async (handler) => {
        fire = handler;
        return () => {};
      },
    };
    const mirror = createTagoutMirror(host, () => {});
    await new Promise((r) => setTimeout(r, 0));
    const reread = async () => {
      await mirror.refresh();
      const now = mirror.current();
      return now.kind === "loaded" && now.tracking;
    };
    const outcome = await requestTagChange(
      () =>
        host.place(
          {
            projectId: "p1",
            projectDigest: "d",
            equipmentId: "e1",
            reason: "r",
          },
          "none",
        ),
      reread,
    );
    // 読み直せたが、まだ札は見えない。不成立とは言わない。
    expect(outcome).toMatchObject({ kind: "unknown", confirmed: true });
    expect(equipmentTagView(mirror.current(), "p1", "e1").kind).toBe("clear");
    // 遅れて記録された札が知らせで届く。
    tags = [tag()];
    fire();
    await new Promise((r) => setTimeout(r, 0));
    expect(equipmentTagView(mirror.current(), "p1", "e1").kind).toBe("tagged");
    mirror.stop();
  });
});

describe("tagChangePendingText (S9b-5c)", () => {
  it("never says placed while the server has not answered", () => {
    expect(tagChangePendingText("place")).toBe(
      "札はまだ成立していません（先に始まった書込みの終わりを待っています）",
    );
    expect(tagChangePendingText("remove")).toContain("まだ外れていません");
  });
});

describe("lost tag changes (#492 owner, #315 T2b, #506 owner)", () => {
  const place = { kind: "place", projectId: "p", equipmentId: "e" } as const;
  const remove = { kind: "remove", tagId: "t" } as const;
  const tagOn = (equipmentId: string, id = "t"): EquipmentTag => ({
    id,
    projectId: "p",
    equipmentId,
    equipmentCode: "P-1",
    placedBy: "山田",
    placedAtMs: 0,
    placedFrom: { id: "a", name: "A" },
    reason: "点検",
    targets: [],
  });

  it("keeps a lost place even when the equipment shows a tag", () => {
    const lost = createLostTagChanges();
    const key = tagChangeKey(place);
    expect(lost.lost(key)).toBe(false);
    lost.mark(key);
    expect(lost.lost(key)).toBe(true);
    expect(lost.lost(tagChangeKey(remove))).toBe(false);
    // No answer, then the list is read (any time later): the earlier place
    // may still be waiting, with or without a tag in the list.
    expect(lost.settle(key, lostTagChangeSettled(place, []))).toBe(false);
    expect(lost.settle(key, lostTagChangeSettled(place, null))).toBe(false);
    // Another terminal's tag: if it is removed later, the earlier place
    // could still be established, so a resend stays stopped (#506 owner).
    expect(lost.settle(key, lostTagChangeSettled(place, [tagOn("e")]))).toBe(
      false,
    );
    expect(lost.settle(key, lostTagChangeSettled(place, []))).toBe(false);
    expect(lost.lost(key)).toBe(true);
  });

  it("settles a lost remove once its tag is gone", () => {
    const lost = createLostTagChanges();
    const key = tagChangeKey(remove);
    lost.mark(key);
    expect(lost.settle(key, lostTagChangeSettled(remove, null))).toBe(false);
    expect(
      lost.settle(key, lostTagChangeSettled(remove, [tagOn("e", "t")])),
    ).toBe(false);
    expect(lost.lost(key)).toBe(true);
    expect(
      lost.settle(key, lostTagChangeSettled(remove, [tagOn("e", "u")])),
    ).toBe(true);
    expect(lost.lost(key)).toBe(false);
  });

  it("tells an unsettled reread apart from a settled one", () => {
    expect(LOST_TAG_CHANGE_UNSETTLED_TEXT).toContain(
      "前の要求の結果は分かりません",
    );
    expect(LOST_TAG_CHANGE_UNSETTLED_TEXT).toContain("送り直しません");
    expect(LOST_TAG_CHANGE_SETTLED_TEXT).toContain(
      "前の要求で外れたかは分かりません",
    );
  });
});

describe("the user of a tag operation (tagout-operator-identity §5, §7)", () => {
  it("adds the terminal's statement to a claimed user only", () => {
    expect(tagUserText("山田", "verified")).toBe("山田");
    expect(tagUserText("山田", "local")).toBe("山田");
    expect(tagUserText("山田", "claimed")).toBe("山田（端末の申告）");
    expect(tagUserText("未ログイン", "none")).toBe("未ログイン");
    // An older peer leaves the source out: nobody logged in (§6).
    expect(tagUserText("未ログイン", undefined)).toBe("未ログイン");
    const claimed = tag({
      placedBy: "山田",
      placedBySource: "claimed",
      placedById: "term-a:3",
    });
    expect(tagPlacedByText(claimed)).toBe("山田（端末の申告）");
    expect(tagSummary(claimed)).toMatch(/^山田（端末の申告）・/);
  });

  const ready = (
    phase: "initializing" | "transitioning" | "operational",
    session: Extract<TagOperatorAuth, { status: "ready" }>["session"],
  ): TagOperatorAuth => ({ status: "ready", phase, session });
  const yamada = {
    kind: "account",
    id: "yamada",
    name: "山田",
    mayOperate: true,
    operatorKey: "local:7",
  };

  it("needs no login in development and initial setup", () => {
    expect(tagOperator(ready("initializing", null))).toEqual({
      name: "未ログイン",
      key: "none",
      blocked: null,
    });
    // A session there is not recorded: the tag reads nobody logged in.
    expect(
      tagOperator(ready("initializing", { ...yamada, mayOperate: false })),
    ).toMatchObject({ name: "未ログイン", blocked: null });
  });

  it("names the user who may operate in operation", () => {
    expect(tagOperator(ready("operational", yamada))).toEqual({
      name: "山田",
      key: "local:7",
      blocked: null,
    });
  });

  it("opens but does not send without a login or the permission (§6)", () => {
    expect(tagOperator(ready("operational", null))).toEqual({
      name: "未ログイン",
      key: "none",
      blocked: TAG_OPERATOR_DENIED_TEXT,
    });
    // No permission, a guest or an unknown role: the host's may_operate is false.
    expect(
      tagOperator(ready("operational", { ...yamada, mayOperate: false })),
    ).toMatchObject({ name: "山田", blocked: TAG_OPERATOR_DENIED_TEXT });
    expect(TAG_OPERATOR_DENIED_TEXT).toBe(
      tagoutErrorText({ code: "alarm_permission_denied", message: "" }),
    );
    // The host could not read the permission.
    expect(
      tagOperator(ready("operational", { ...yamada, mayOperate: undefined })),
    ).toMatchObject({ blocked: TAG_OPERATOR_UNKNOWN_TEXT });
    // No key from the host: the host could not be told who it was.
    expect(
      tagOperator(ready("operational", { ...yamada, operatorKey: undefined })),
    ).toMatchObject({ key: null, blocked: TAG_OPERATOR_UNKNOWN_TEXT });
    expect(tagOperator(ready("transitioning", null)).blocked).toBe(
      TAG_OPERATOR_TRANSITIONING_TEXT,
    );
    for (const status of ["loading", "unavailable"] as const)
      expect(tagOperator({ status })).toMatchObject({
        key: null,
        blocked: TAG_OPERATOR_UNKNOWN_TEXT,
      });
  });

  it("closes the dialog when the user changes, by the host's key, not by name", () => {
    const keyOf = (session: typeof yamada | null) =>
      tagOperator(ready("operational", session)).key;
    const a = keyOf(yamada);
    expect(tagOperatorChanged(a, keyOf({ ...yamada, name: "山田 太郎" }))).toBe(
      false,
    );
    expect(tagOperatorChanged(a, keyOf({ ...yamada, mayOperate: false }))).toBe(
      false,
    );
    // A renamed login keeps the host's key; another user has another.
    expect(tagOperatorChanged(a, keyOf({ ...yamada, id: "yamada2" }))).toBe(
      false,
    );
    expect(
      tagOperatorChanged(a, keyOf({ ...yamada, operatorKey: "local:8" })),
    ).toBe(true);
    expect(tagOperatorChanged(a, keyOf(null))).toBe(true);
    // Moving to operation changes nobody into a user.
    expect(
      tagOperatorChanged(tagOperator(ready("initializing", null)).key, a),
    ).toBe(true);
    // While the user cannot be read, nothing is said to have changed.
    expect(tagOperatorChanged(a, null)).toBe(false);
    expect(tagOperatorChanged(null, a)).toBe(false);
  });

  it("passes the operator through the Runtime's host", () => {
    const operator = () => tagOperator(ready("operational", yamada));
    const host = createTagoutHost(
      async () => undefined,
      async () => () => {},
      operator,
    );
    expect(host.operator?.().name).toBe("山田");
    expect(
      createTagoutHost(
        async () => undefined,
        async () => () => {},
      ).operator,
    ).toBeUndefined();
  });
});
