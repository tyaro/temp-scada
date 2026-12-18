import { describe, expect, it, vi } from "vitest";
import {
  createOperationHost,
  faceplateNotice,
  INITIALIZING_TEXT,
  ipcErrorText,
  writeErrorText,
  requestedValueText,
  WRITE_UNKNOWN_TEXT,
  LOADING_TEXT,
  NO_PLACEMENT_TEXT,
  rowConditionText,
  rowStatus,
  viewBlockedText,
  type ViewState,
} from "./operation-faceplate";
import { formatTagTime, type EquipmentTag } from "./tagout";
import { slotPresentation, type SlotPresentation } from "./slot-presentation";
import {
  reasonText,
  SENDING_TEXT,
  UNRECORDED_TEXT,
  type ServerWriter,
  type OperationLatest,
  type OperationView,
  type WriteResult,
} from "./operation";

const runtime = { projectId: "p", projectDigest: "d" };
const placement = { screenId: "s", objectId: "o" };
const view = (patch: Partial<OperationView> = {}): ViewState => ({
  status: "ready",
  view: {
    projectId: "p",
    projectDigest: "d",
    blocked: null,
    phase: "operational",
    slots: [],
    ...patch,
  },
});
const latest = (patch: Partial<OperationLatest> = {}): OperationLatest => ({
  id: "r1",
  state: "finished",
  outcome: "ok",
  reason: null,
  requestedAtMs: 1,
  finishedAtMs: 2,
  tag: "T",
  value: true,
  auditId: 42,
  ...patch,
});
const result = (patch: Partial<WriteResult> = {}): WriteResult => ({
  outcome: "ok",
  reason: null,
  tag: "T",
  value: true,
  auditId: 42,
  recordId: "r1",
  unrecorded: false,
  ...patch,
});

describe("faceplateNotice", () => {
  it("disables while loading, on an IPC error and when blocked, without the banner", () => {
    expect(
      faceplateNotice({ status: "loading" }, placement, false, runtime),
    ).toEqual({ disabled: LOADING_TEXT, banner: null });
    expect(
      faceplateNotice(
        { status: "error", message: "x" },
        placement,
        false,
        runtime,
      ).disabled,
    ).toContain("x");
    expect(
      faceplateNotice(
        view({ blocked: "hub_unsupported", phase: "initializing" }),
        placement,
        false,
        runtime,
      ),
    ).toEqual({
      disabled: "Hub が書込みに対応していません",
      banner: null,
    });
  });
  it("disables a view without the Runtime's Project", () => {
    for (const patch of [
      { projectId: null, projectDigest: null },
      { projectId: "other" },
      { projectDigest: "other" },
    ])
      expect(
        faceplateNotice(view(patch), placement, false, runtime).disabled,
      ).toBe("画面の定義が変わりました。小窓を開き直してください");
  });
  it("shows the initializing banner only when not blocked", () => {
    expect(
      faceplateNotice(
        view({ phase: "initializing" }),
        placement,
        false,
        runtime,
      ),
    ).toEqual({ disabled: null, banner: INITIALIZING_TEXT });
    expect(faceplateNotice(view(), placement, false, runtime)).toEqual({
      disabled: null,
      banner: null,
    });
  });
  it("does not promise a login-free write in the browser", () => {
    expect(
      faceplateNotice(view({ phase: "initializing" }), placement, false, {
        ...runtime,
        browser: true,
      }),
    ).toEqual({ disabled: null, banner: null });
  });
  it("needs the pressed placement and stops while sending", () => {
    expect(faceplateNotice(view(), null, false, runtime).disabled).toBe(
      NO_PLACEMENT_TEXT,
    );
    expect(faceplateNotice(view(), placement, true, runtime).disabled).toBe(
      SENDING_TEXT,
    );
  });
});

describe("rowStatus", () => {
  it("shows the record's last row", () => {
    expect(rowStatus(null, null)).toBeNull();
    expect(rowStatus(latest(), null)).toEqual({
      texts: ["書込みました"],
      reason: null,
      atMs: 2,
      value: "true",
      notice: null,
    });
    expect(
      rowStatus(
        latest({ outcome: "refused", reason: "too_soon", finishedAtMs: 3 }),
        null,
      ),
    ).toEqual({
      texts: ["送っていません"],
      reason: "前の書込みから間がありません",
      atMs: 3,
      value: "true",
      notice: null,
    });
    expect(
      rowStatus(
        latest({ state: "sending", outcome: null, finishedAtMs: null }),
        null,
      ),
    ).toEqual({
      texts: [SENDING_TEXT],
      reason: null,
      atMs: null,
      value: "true",
      notice: null,
    });
    expect(
      rowStatus(latest({ state: "unrecorded", outcome: null }), null)?.texts,
    ).toEqual([UNRECORDED_TEXT]);
    expect(
      rowStatus(latest({ state: "unrecorded", outcome: "failed" }), null)
        ?.texts,
    ).toEqual([UNRECORDED_TEXT, "書込みは成立していません"]);
  });
  it("prefers the record once it holds this answer", () => {
    expect(
      rowStatus(latest(), {
        kind: "result",
        result: result(),
        atMs: 9,
      })?.atMs,
    ).toBe(2);
  });
  it("shows an answer the record does not hold", () => {
    expect(
      rowStatus(latest(), {
        kind: "result",
        result: result({
          outcome: "refused",
          reason: "invalid_request",
          recordId: null,
        }),
        atMs: 9,
      }),
    ).toEqual({
      texts: ["送っていません"],
      reason: "要求の形が正しくありません",
      atMs: 9,
      value: "true",
      notice: null,
    });
    expect(
      rowStatus(latest(), {
        kind: "result",
        result: result({ outcome: "uncertain", unrecorded: true }),
        atMs: 9,
      })?.texts,
    ).toEqual(["書けたか分かりません。現在値を確かめてください", "記録に失敗"]);
    // The write's answer was lost: a notice kept apart from the record's
    // last row, which may be another operation's, and never cleared by it.
    const lost = {
      kind: "error" as const,
      message: WRITE_UNKNOWN_TEXT,
      value: 12.5,
    };
    expect(rowStatus(null, lost)).toEqual({
      texts: [],
      reason: null,
      atMs: null,
      value: null,
      notice: { text: WRITE_UNKNOWN_TEXT, value: "12.5" },
    });
    const other = rowStatus(latest(), lost);
    expect(other?.texts).toEqual(["書込みました"]);
    expect(other?.notice).toEqual({ text: WRITE_UNKNOWN_TEXT, value: "12.5" });
    // A newer row with another id does not clear the notice either.
    expect(rowStatus(latest({ id: "newer" }), lost)?.notice?.text).toBe(
      WRITE_UNKNOWN_TEXT,
    );
  });
});

describe("requestedValueText", () => {
  it("names the button of the value, else the value itself", () => {
    const row = {
      buttons: [
        { index: 0, label: "運転", value: true },
        { index: 1, label: "停止", value: false },
      ],
    };
    expect(requestedValueText(false, row)).toBe("停止（false）");
    expect(requestedValueText(12.5, row)).toBe("12.5");
    expect(requestedValueText(true, null)).toBe("true");
    expect(requestedValueText(null, row)).toBeNull();
    expect(requestedValueText(undefined, row)).toBeNull();
    // The record's last row shows its value with the button's label.
    expect(rowStatus(latest({ value: false }), null, row)?.value).toBe(
      "停止（false）",
    );
  });
});

describe("host", () => {
  it("sends both commands as { request }", async () => {
    const invoke = vi.fn(async () => ({}));
    const host = createOperationHost(invoke, "p", "d");
    await host.view("e");
    expect(invoke).toHaveBeenLastCalledWith("operation_view", {
      request: { equipmentId: "e" },
    });
    const request = {
      projectId: "p",
      projectDigest: "d",
      screenId: "s",
      objectId: "o",
      equipmentId: "e",
      slotName: "run",
      expectedValue: true,
      buttonIndex: 0,
    };
    await host.write(request);
    expect(invoke).toHaveBeenLastCalledWith("operation_write", { request });
  });
  it("blocks the rows when the server cannot write now (S9b-5c)", async () => {
    const view: OperationView = {
      projectId: "p",
      projectDigest: "d",
      blocked: null,
      phase: "initializing",
      slots: [],
    };
    const invoke = vi.fn(async () => ({ ...view }));
    const at = (writer: () => Promise<ServerWriter | undefined>) =>
      createOperationHost(invoke, "p", "d", undefined, undefined, writer);
    // An Editor's server writes with the applied writer (PR-E1): an old
    // server's "editor" is not known here and stops nothing.
    expect(
      (await at(async () => "editor" as never).view("e")).blocked,
    ).toBeNull();
    expect((await at(async () => "no_writer").view("e")).blocked).toBe(
      "server_no_writer",
    );
    expect((await at(async () => "ready").view("e")).blocked).toBeNull();
    expect((await at(async () => "unknown").view("e")).blocked).toBeNull();
    // A status that cannot be read stops nothing: the server answers the write.
    expect(
      (
        await at(async () => {
          throw new Error("unreachable");
        }).view("e")
      ).blocked,
    ).toBeNull();
    // The host's own reason comes first.
    invoke.mockResolvedValueOnce({ ...view, blocked: "not_authorized" });
    expect((await at(async () => "no_writer").view("e")).blocked).toBe(
      "not_authorized",
    );
    // The server's reason comes before the Hub's (S9b-5 受入 気づき 1).
    invoke.mockResolvedValueOnce({ ...view, blocked: "hub_unsupported" });
    expect((await at(async () => "no_writer").view("e")).blocked).toBe(
      "server_no_writer",
    );
    invoke.mockResolvedValueOnce({ ...view, blocked: "hub_unidentified" });
    expect((await at(async () => "no_writer").view("e")).blocked).toBe(
      "server_no_writer",
    );
    // The Hub's reasons the server answers (PR-R4) come after it too.
    for (const hub of ["hub_unreachable", "hub_key_invalid", "hub_no_reader"]) {
      invoke.mockResolvedValueOnce({ ...view, blocked: hub });
      expect((await at(async () => "no_writer").view("e")).blocked, hub).toBe(
        "server_no_writer",
      );
    }
    invoke.mockResolvedValueOnce({ ...view, blocked: "hub_unsupported" });
    expect((await at(async () => "ready").view("e")).blocked).toBe(
      "hub_unsupported",
    );
    invoke.mockResolvedValueOnce({ ...view, blocked: "hub_unreachable" });
    expect((await at(async () => "ready").view("e")).blocked).toBe(
      "hub_unreachable",
    );
    expect(reasonText("hub_unavailable")).not.toContain("Editor");
  });
  it("words an IPC error", () => {
    expect(ipcErrorText("runtimeOnly")).toBe(
      "host が受け付けませんでした（不明な理由（runtimeOnly））",
    );
    expect(ipcErrorText(undefined)).toBe("host に届きません");
  });
  it("calls a lost write answer unknown, never not sent", () => {
    expect(writeErrorText("runtimeOnly")).toBe(
      "送っていません（Runtime の窓でだけ書込みできます）",
    );
    for (const error of [undefined, new Error("ipc"), "something"])
      expect(writeErrorText(error)).toBe(WRITE_UNKNOWN_TEXT);
  });
});

describe("rowConditionText", () => {
  const when = {
    slotName: "mode",
    slotType: "state" as const,
    values: [2, 3],
    text: "モードが自動・カスケードのときだけ書けます",
  };
  const good = (value: number) =>
    ({
      state: "good",
      label: "Good",
      text: String(value),
      value: { type: "number", value },
    }) as unknown as SlotPresentation;
  it("stops a row whose condition the faceplate or the host finds not met", () => {
    expect(rowConditionText({ when }, good(2), null)).toBeNull();
    expect(rowConditionText({ when }, good(1), null)).toBe(when.text);
    expect(rowConditionText({ when }, slotPresentation("bad"), null)).toBe(
      when.text,
    );
    expect(rowConditionText({ when }, null, null)).toBe(when.text);
    // The host read it again and found it not met.
    expect(rowConditionText({ when }, good(2), "condition_not_met")).toBe(
      when.text,
    );
    expect(rowConditionText({ when: null }, null, null)).toBeNull();
    expect(rowConditionText({ when: null }, null, "condition_not_met")).toBe(
      "書ける条件を満たしていません",
    );
  });
});

describe("the tag of the host's check (#315 T2b)", () => {
  const tag: EquipmentTag = {
    id: "tag-1",
    projectId: "other",
    equipmentId: "x",
    equipmentCode: "P-201",
    placedBy: "山田",
    placedBySource: "verified",
    placedById: "h-yamada",
    placedAtMs: Date.UTC(2026, 11, 8, 1, 2, 3),
    placedFrom: { id: "t-b", name: "B 端末" },
    reason: ["点検中", "二行目"].join("\n"),
    targets: ["T"],
  };
  const tagged = `操作禁止の札が掛かっています（山田・${formatTagTime(tag.placedAtMs)}・点検中）`;

  it("shows who placed the tag, when and why, before the row's condition", () => {
    const when = {
      slotName: "mode",
      slotType: "state" as const,
      values: [2],
      text: "条件",
    };
    expect(rowConditionText({ when }, null, "tagged_out", tag)).toBe(tagged);
    expect(rowConditionText({ when: null }, null, "tagged_out", null)).toBe(
      "操作禁止の札が掛かっています",
    );
  });

  it("names the tag in a refused write and the cause of tag_unknown", () => {
    const status = rowStatus(null, {
      kind: "result",
      result: result({
        outcome: "refused",
        reason: "tagged_out",
        recordId: "r2",
        taggedOut: tag,
      }),
      atMs: 5,
    });
    expect(status?.reason).toBe(tagged);
    // The recorded row of the same answer has the code only: the answer's
    // tag is still shown.
    const recorded = rowStatus(
      latest({ id: "r2", outcome: "refused", reason: "tagged_out" }),
      {
        kind: "result",
        result: result({
          outcome: "refused",
          reason: "tagged_out",
          recordId: "r2",
          taggedOut: tag,
        }),
        atMs: 5,
      },
    );
    expect(recorded?.reason).toBe(tagged);
    const unknown = (cause?: string) =>
      rowStatus(null, {
        kind: "result",
        result: result({
          outcome: "refused",
          reason: "tag_unknown",
          recordId: "r2",
          ...(cause ? { tagUnknownCause: cause } : {}),
        }),
        atMs: 5,
      })?.reason;
    const base =
      "札を確かめられないため書けません（scada-server に接続できません）";
    expect(unknown()).toBe(base);
    expect(unknown("unreachable")).toBe(base);
    expect(unknown("timeout")).toBe(base);
    expect(unknown("not_registered")).toBe(
      "札を確かめられないため書けません（理由: この端末は scada-server に未登録）",
    );
    expect(unknown("unknown_terminal")).toBe(
      "札を確かめられないため書けません（理由: この端末の登録が失効）",
    );
    expect(unknown("something_new")).toBe(
      "札を確かめられないため書けません（理由: something_new）",
    );
  });

  it("blocks the whole faceplate with the cause before the confirmation", () => {
    expect(
      viewBlockedText({
        blocked: "tag_unknown",
        tagUnknownCause: "tag_unknown",
      }),
    ).toBe(
      "札を確かめられないため書けません（理由: scada-server の札が現場との照合を待っているか、札の記録を読めない）",
    );
    expect(
      faceplateNotice(
        view({ blocked: "tag_unknown", tagUnknownCause: "not_registered" }),
        placement,
        false,
        runtime,
      ).disabled,
    ).toBe(
      "札を確かめられないため書けません（理由: この端末は scada-server に未登録）",
    );
    expect(viewBlockedText({ blocked: "busy" })).toBe(reasonText("busy"));
  });
});
