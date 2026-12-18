import { describe, expect, it } from "vitest";
import sample from "../../../../examples/read-presentation.project.json";
import {
  parseProject,
  serializeProject,
  type Project,
  type ScreenObject,
  type TextStateDisplay,
} from "./project";
import { applyCommand } from "./editor";
import { emptyHistory, recordEdit, travelHistory } from "./history";
import {
  STATE_DISPLAY_FIELD,
  emptyTextStateDisplay,
  parseStateDisplayDraft,
  readStateDisplayDraft,
  stateDisplayDraft,
} from "./designer/forms/state-display";
import {
  ALARM_COLOR_DISPLAY_REASON,
  FOLLOWED_DISPLAY_REASON,
  textDisplayCommand,
  textDisplayMode,
} from "./designer/forms/text-display";

// 画面直下の Text の「表示」の選択（#598 S2）。仕様: docs/design/graphics/state-text.md

const state: TextStateDisplay = {
  source: "value",
  rows: [
    { match: 0, text: "停止", color: "#64748b" },
    { match: 1, text: "運転中", color: "#16a34a" },
    {
      match: 2,
      text: "異常",
      color: "#dc2626",
      blink: true,
      blinkColor: "#fde047",
    },
  ],
  otherwise: { text: "不明", color: "#9333ea" },
  unknownColor: "#d97706",
};
const bool = {
  trueText: "運転",
  trueColor: "#16a34a",
  falseText: "停止",
  falseColor: "#64748b",
  unknownColor: "#d97706",
};

const fresh = () => parseProject(JSON.stringify(sample));
const form = (values: Record<string, string>) =>
  new Map(Object.entries(values)) as unknown as Pick<FormData, "get">;
const values = {
  format: (format: { decimals?: string; unit?: string } = {}) => ({
    displayMode: "format",
    decimals: format.decimals ?? "",
    unit: format.unit ?? "",
  }),
  bool: () => ({ displayMode: "bool", ...bool }),
  state: (display: unknown = state) => ({
    displayMode: "state",
    [STATE_DISPLAY_FIELD]: JSON.stringify(display),
  }),
};
const shape = (project: Project) => project.screens[0].objects[6].shape;
function command(
  project: Project,
  data: Record<string, string>,
  owner = project.screens[0],
) {
  const selected = project.screens[0].objects[6];
  return textDisplayCommand(
    {
      data: form(data),
      objectId: selected.id,
      targetKey: `1:${project.screens[0].id}:false`,
    },
    {
      generation: 1,
      screenId: project.screens[0].id,
      definition: false,
      selected,
      owner,
    },
  );
}

describe("text display edit command", () => {
  it("switches between format, bool and state, leaving the others empty, one history entry each", () => {
    let project = fresh();
    let history = emptyHistory();
    const step = (data: Record<string, string>) => {
      const result = recordEdit(
        project,
        history,
        command(project, data),
        "edit",
      );
      project = result.project;
      history = result.history;
    };
    step(values.format({ decimals: "1", unit: "℃" }));
    expect(shape(project)).toMatchObject({
      format: { decimals: 1, unit: "℃" },
    });
    expect(textDisplayMode(shape(project))).toBe("format");

    step(values.state());
    expect(shape(project)).toMatchObject({ stateDisplay: state });
    expect("format" in shape(project)).toBe(false);
    expect("boolDisplay" in shape(project)).toBe(false);
    expect(textDisplayMode(shape(project))).toBe("state");

    step(values.bool());
    expect(shape(project)).toMatchObject({
      boolDisplay: {
        true: { text: "運転", color: "#16a34a" },
        false: { text: "停止", color: "#64748b" },
        unknownColor: "#d97706",
      },
    });
    expect("stateDisplay" in shape(project)).toBe(false);
    expect(textDisplayMode(shape(project))).toBe("bool");

    step(values.format());
    for (const key of ["format", "boolDisplay", "stateDisplay"])
      expect(key in shape(project)).toBe(false);
    expect(history.past).toHaveLength(4);
    expect(() => parseProject(serializeProject(project))).not.toThrow();

    // 1 回の Undo で 1 つ前の表示へ戻る。
    let back = travelHistory(project, history, "undo", "edit");
    expect(textDisplayMode(shape(back.project))).toBe("bool");
    back = travelHistory(back.project, back.history, "undo", "edit");
    expect(shape(back.project)).toMatchObject({ stateDisplay: state });
    expect("boolDisplay" in shape(back.project)).toBe(false);
  });

  it("checks each state row and the rows' limit", () => {
    const project = fresh();
    const row = (patch: Record<string, unknown>) =>
      values.state({ ...state, rows: [{ ...state.rows[0], ...patch }] });
    expect(() => command(project, row({ match: null }))).toThrow(
      /状態の行1: 値は整数/,
    );
    expect(() => command(project, row({ text: "あ".repeat(65) }))).toThrow(
      /状態の行1: 文字は64文字以内/,
    );
    expect(() => command(project, row({ text: "a\nb" }))).toThrow(/改行/);
    expect(() => command(project, row({ color: "red" }))).toThrow(/色は/);
    expect(() =>
      command(
        project,
        values.state({
          ...state,
          rows: [state.rows[0], { ...state.rows[1], match: 0 }],
        }),
      ),
    ).toThrow(/状態の行2: 同じ値の行が上にあります/);
    expect(() =>
      command(
        project,
        values.state({
          ...state,
          source: "bits",
          rows: [{ ...state.rows[0], match: 32 }],
        }),
      ),
    ).toThrow(/ビットは0〜31/);
    expect(() =>
      command(
        project,
        values.state({ ...state, otherwise: { text: "x", color: "" } }),
      ),
    ).toThrow(/該当なし/);
    expect(() =>
      command(
        project,
        values.state({
          ...state,
          rows: Array.from({ length: 65 }, (_, match) => ({
            match,
            text: "",
            color: "#000000",
          })),
        }),
      ),
    ).toThrow(/64件以下/);
    // 行が空でも使える（該当なしだけを出す）。
    expect(
      command(project, values.state({ ...state, rows: [] })),
    ).toMatchObject({ patch: { stateDisplay: { rows: [] } } });
  });

  it("refuses an unknown color equal to a row or the otherwise color, ignoring case", () => {
    const project = fresh();
    const before = serializeProject(project);
    for (const unknownColor of ["#16A34A", "#9333EA"])
      expect(() =>
        command(project, values.state({ ...state, unknownColor })),
      ).toThrow(/取得不能の色は状態の行・該当なしの色と別の色/);
    expect(serializeProject(project)).toBe(before);
  });

  it("refuses bool and state on a Text with an alarm color, but keeps the format", () => {
    const project = fresh();
    const text = shape(project);
    if (text.type !== "text") throw new Error("text expected");
    text.alarmColor = { alarmId: "alarm" };
    expect(() => command(project, values.bool())).toThrow(
      ALARM_COLOR_DISPLAY_REASON,
    );
    expect(() => command(project, values.state())).toThrow(
      ALARM_COLOR_DISPLAY_REASON,
    );
    expect(command(project, values.format({ decimals: "2" }))).toMatchObject({
      patch: { format: { decimals: 2 }, boolDisplay: null, stateDisplay: null },
    });
  });

  it("keeps a followed bool display: switching away is refused, applying bool again is not", () => {
    const project = applyCommand(
      fresh(),
      command(fresh(), values.bool()),
      "edit",
    );
    const screen = project.screens[0];
    const owner = {
      ...screen,
      objects: [
        ...screen.objects,
        {
          id: "follower",
          shape: {
            type: "rectangle",
            stateColor: { textId: screen.objects[6].id },
          },
        } as unknown as ScreenObject,
      ],
    };
    expect(() => command(project, values.state(), owner)).toThrow(
      FOLLOWED_DISPLAY_REASON,
    );
    expect(() => command(project, values.format(), owner)).toThrow(
      FOLLOWED_DISPLAY_REASON,
    );
    expect(
      command(project, { ...values.bool(), trueText: "稼働" }, owner),
    ).toMatchObject({ patch: { boolDisplay: { true: { text: "稼働" } } } });
  });

  it("removes the state display together with the tag in one history entry", () => {
    const project = applyCommand(
      fresh(),
      command(fresh(), values.state()),
      "edit",
    );
    const result = recordEdit(
      project,
      emptyHistory(),
      {
        type: "update",
        screenId: project.screens[0].id,
        objectId: project.screens[0].objects[6].id,
        patch: { binding: null },
      },
      "edit",
    );
    expect("binding" in shape(result.project)).toBe(false);
    expect("stateDisplay" in shape(result.project)).toBe(false);
    expect(result.history.past).toHaveLength(1);
    expect(
      shape(
        travelHistory(result.project, result.history, "undo", "edit").project,
      ),
    ).toMatchObject({ stateDisplay: state });
  });

  it("refuses a stale target, a Text without a tag and an unknown mode", () => {
    const project = fresh();
    expect(() =>
      textDisplayCommand(
        { data: form(values.bool()), objectId: "x", targetKey: "0:x:false" },
        {
          generation: 1,
          screenId: project.screens[0].id,
          definition: false,
          selected: project.screens[0].objects[6],
        },
      ),
    ).toThrow(/選択し直して/);
    expect(() =>
      textDisplayCommand(
        {
          data: form(values.bool()),
          objectId: project.screens[0].objects[1].id,
          targetKey: `1:${project.screens[0].id}:false`,
        },
        {
          generation: 1,
          screenId: project.screens[0].id,
          definition: false,
          selected: project.screens[0].objects[1],
        },
      ),
    ).toThrow(/選択し直して/);
    expect(() => command(project, { displayMode: "other" })).toThrow(
      /表示を選択/,
    );
  });
});

describe("state display draft", () => {
  it("writes a fixed key order and reads a value being typed as NaN", () => {
    expect(stateDisplayDraft(undefined)).toBe(
      stateDisplayDraft(emptyTextStateDisplay()),
    );
    const reordered = {
      unknownColor: state.unknownColor,
      otherwise: { color: "#9333ea", text: "不明" },
      rows: state.rows.map(({ color, text, match, blink, blinkColor }) => ({
        blinkColor,
        blink,
        color,
        text,
        match,
      })),
      source: "value",
    } as unknown as TextStateDisplay;
    expect(stateDisplayDraft(reordered)).toBe(stateDisplayDraft(state));
    const typing = readStateDisplayDraft(
      stateDisplayDraft({ ...state, rows: [{ ...state.rows[0], match: NaN }] }),
    );
    expect(Number.isNaN(typing.rows[0].match)).toBe(true);
    expect(readStateDisplayDraft("not json")).toEqual(emptyTextStateDisplay());
    expect(parseStateDisplayDraft(stateDisplayDraft(state))).toEqual(state);
  });
});
