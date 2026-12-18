import { describe, expect, it } from "vitest";
import sample from "../../../../examples/shape-label.project.json";
import { applyCommand as apply, type EditCommand } from "./editor";
const applyCommand = (project: Project, command: EditCommand) =>
  apply(project, command, "edit");
import { emptyHistory, recordEdit, travelHistory } from "./history";
import {
  isAreaShape,
  parseProject,
  serializeProject,
  type Project,
  type ScreenObject,
  type TextStateDisplay,
} from "./project";
import { STATE_DISPLAY_FIELD } from "./designer/forms/state-display";
import {
  labelContrastNotes,
  readLabelDisplay,
  shapeBindingName,
  shapeLabelDisplayCommand,
  shapeLabelDisplayMode,
  shapeLabelDisplayValues,
} from "./designer/forms/shape-label-display";
import { shapeLabelCommand } from "./designer/forms/shape-label";

// 図形の中の文字の「文字の状態表示」の Inspector（#598 S4）。

const state: TextStateDisplay = {
  source: "value",
  rows: [
    { match: 0, text: "停止", color: "#64748b" },
    { match: 1, text: "運転中", color: "#16a34a" },
  ],
  otherwise: { text: "不明", color: "#9333ea" },
  unknownColor: "#d97706",
};
const boolFields = {
  trueText: "運転",
  trueColor: "#16a34a",
  falseText: "停止",
  falseColor: "#64748b",
  unknownColor: "#d97706",
};
const fresh = () => parseProject(JSON.stringify(sample));
const form = (values: Record<string, string>) =>
  new Map(Object.entries(values)) as unknown as Pick<FormData, "get">;
const target = (project: Project) => project.screens[0].objects[0];
const label = (project: Project) => {
  const shape = target(project).shape;
  return isAreaShape(shape) ? shape.label : undefined;
};
function command(
  project: Project,
  data: Record<string, string>,
  selected: ScreenObject = target(project),
) {
  return shapeLabelDisplayCommand(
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
    },
  );
}
const boolData = (extra: Record<string, string> = {}) => ({
  displayMode: "bool",
  externalName: "PLC01.Run",
  ...boolFields,
  ...extra,
});
const stateData = (display: unknown = state, tag = "PLC01.Step") => ({
  displayMode: "state",
  externalName: tag,
  [STATE_DISPLAY_FIELD]: JSON.stringify(display),
});

describe("文字の状態表示のフォーム", () => {
  it("真偽・状態を 1 つの update（1 履歴）で label ごと置き、Undo・保存の往復で保つ", () => {
    let project = fresh();
    let history = emptyHistory();
    const original = structuredClone(label(project));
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
    step(boolData());
    expect(label(project)).toMatchObject({
      text: original!.text,
      binding: { externalName: "PLC01.Run" },
      boolDisplay: { true: { text: "運転" }, false: { text: "停止" } },
    });
    expect(shapeLabelDisplayMode(label(project))).toBe("bool");
    step(stateData());
    expect(label(project)).toMatchObject({
      binding: { externalName: "PLC01.Step" },
      stateDisplay: state,
    });
    expect(label(project)?.boolDisplay).toBeUndefined();
    expect(shapeLabelDisplayMode(label(project))).toBe("state");
    expect(history.past).toHaveLength(2);
    const reloaded = parseProject(serializeProject(project));
    expect(label(reloaded)).toEqual(label(project));
    const back = travelHistory(project, history, "undo", "edit");
    expect(label(back.project)).toMatchObject({ boolDisplay: {} });
    expect(label(back.project)?.stateDisplay).toBeUndefined();
    expect(back.history.past).toHaveLength(1);
  });

  it("タグを空にするか「使わない」で、タグと表示を同じ履歴で外す", () => {
    let project = fresh();
    project = applyCommand(project, command(project, stateData()));
    expect(label(project)?.binding).toBeDefined();
    for (const data of [
      { ...stateData(), externalName: "  " },
      { displayMode: "none", externalName: "PLC01.Step" },
    ]) {
      const cleared = applyCommand(project, command(project, data));
      const next = label(cleared)!;
      expect(next.binding).toBeUndefined();
      expect(next.stateDisplay).toBeUndefined();
      expect(next.boolDisplay).toBeUndefined();
      expect(next.text).toBe(label(project)!.text);
    }
  });

  it("文字のフォームの適用は表示を保ち、文言を空にすると一緒に消す", () => {
    let project = fresh();
    project = applyCommand(project, command(project, stateData()));
    const selected = target(project);
    const textCommand = (text: string) =>
      shapeLabelCommand(
        {
          data: form({
            labelText: text,
            labelFontSize: "16",
            labelFontWeight: "normal",
            labelAlign: "center",
            labelWrap: "none",
            labelColor: "#ffffff",
          }),
          objectId: selected.id,
          targetKey: `1:${project.screens[0].id}:false`,
        },
        {
          generation: 1,
          screenId: project.screens[0].id,
          definition: false,
          selected,
          background: "#ffffff",
        },
      );
    expect(label(applyCommand(project, textCommand("箱")))).toMatchObject({
      text: "箱",
      stateDisplay: state,
    });
    expect(label(applyCommand(project, textCommand("")))).toBeUndefined();
  });

  it("取得不能の色が真・偽の色と同じなら適用を止め、状態も同じ", () => {
    const project = fresh();
    expect(() =>
      command(project, boolData({ unknownColor: "#16A34A" })),
    ).toThrow("取得不能の色は真・偽の色と別の色");
    expect(() =>
      command(project, boolData({ unknownColor: "#64748b" })),
    ).toThrow("別の色");
    expect(() =>
      command(project, stateData({ ...state, unknownColor: "#9333EA" })),
    ).toThrow("別の色");
  });

  it("行の検査・タグの長さ・適用先の違い・文言なしを拒否する", () => {
    const project = fresh();
    expect(() =>
      command(
        project,
        stateData({ ...state, rows: [state.rows[0], state.rows[0]] }),
      ),
    ).toThrow();
    expect(() =>
      command(project, { ...boolData(), externalName: "x".repeat(1025) }),
    ).toThrow("1024");
    expect(() => command(project, { ...boolData(), displayMode: "x" })).toThrow(
      "表示を選択",
    );
    expect(() =>
      shapeLabelDisplayCommand(
        { data: form(boolData()), objectId: "other", targetKey: "x" },
        {
          generation: 1,
          screenId: project.screens[0].id,
          definition: false,
          selected: target(project),
        },
      ),
    ).toThrow("適用先が変更");
    const unlabeled = structuredClone(target(project));
    if (isAreaShape(unlabeled.shape)) delete unlabeled.shape.label;
    expect(() => command(project, boolData(), unlabeled)).toThrow("文言");
  });

  it("基準値は保存の表示から作り、表示が無ければ既定の真偽の表示と空の表", () => {
    const project = fresh();
    expect(shapeLabelDisplayValues(target(project))).toMatchObject({
      displayMode: "none",
      externalName: "",
      trueText: "運転",
    });
    const next = applyCommand(project, command(project, stateData()));
    expect(shapeLabelDisplayValues(target(next))).toMatchObject({
      displayMode: "state",
      externalName: "PLC01.Step",
    });
  });

  it("図形と同じタグ: 図形の binding の外部名を読む（無ければ空）", () => {
    let project = fresh();
    expect(shapeBindingName(target(project))).toBe("");
    project = applyCommand(project, {
      type: "update",
      screenId: project.screens[0].id,
      objectId: target(project).id,
      patch: {
        tagColor: {
          binding: { externalName: "PLC01.Step.Heat" },
          boolColor: {
            true: { color: "#16a34a" },
            false: { color: "#64748b" },
            unknownColor: "#d97706",
          },
        },
      },
    });
    expect(shapeBindingName(target(project))).toBe("PLC01.Step.Heat");
  });
});

describe("見本とコントラストの注記", () => {
  const rect = (project: Project) => {
    const object = target(project);
    return object;
  };
  it("行の文字色を塗りの上に置き、4.5 未満の組に印を付ける（保存は拒否しない）", () => {
    const project = fresh();
    const object = rect(project);
    if (!isAreaShape(object.shape)) throw new Error("area");
    object.shape.paint.fill = {
      enabled: true,
      paint: { type: "solid", color: "#ffffff", alpha: 1 },
    };
    const notes = labelContrastNotes(
      object,
      {
        state: { ...state, rows: [{ match: 0, text: "x", color: "#fefefe" }] },
      },
      "#ffffff",
    );
    const low = notes.find((n) => n.row === "行1");
    expect(low).toMatchObject({ low: true, fill: "塗り" });
    expect(low!.ratio).toBeLessThan(4.5);
    expect(notes.find((n) => n.row === "取得不能")!.ratio).toBeLessThan(4.5);
    // 4.5 未満でも適用の command は通る。
    expect(() =>
      command(
        project,
        stateData({
          ...state,
          rows: [{ match: 0, text: "x", color: "#fefefe" }],
        }),
      ),
    ).not.toThrow();
  });
  it("半透明の配置は Renderer と同じく、塗りと文字をそれぞれ背景へ 1 度だけ重ねて比べる", () => {
    // 白背景・#a5a5a5 の塗り・黒文字・不透明度 60%: 実画面の合成順では約 3.5（4.5 未満）。
    const object = rect(fresh());
    if (!isAreaShape(object.shape)) throw new Error("area");
    object.shape.paint.fill = {
      enabled: true,
      paint: { type: "solid", color: "#a5a5a5", alpha: 1 },
    };
    object.opacity = 0.6;
    const notes = labelContrastNotes(
      object,
      {
        state: { ...state, rows: [{ match: 0, text: "x", color: "#000000" }] },
      },
      "#ffffff",
    );
    const row = notes.find((n) => n.row === "行1")!;
    expect(row.ratio).toBeCloseTo(3.46, 1);
    expect(row.low).toBe(true);
  });
  it("#343 の真・偽・取得不能の塗りがあればそのすべての上に置く", () => {
    const project = applyCommand(fresh(), {
      type: "update",
      screenId: fresh().screens[0].id,
      objectId: target(fresh()).id,
      patch: {
        tagColor: {
          binding: { externalName: "PLC01.Run" },
          boolColor: {
            true: { color: "#16a34a" },
            false: { color: "#ffffff" },
            unknownColor: "#d97706",
          },
        },
      },
    });
    const display = readLabelDisplay(form(boolData()))!;
    const notes = labelContrastNotes(target(project), display, "#ffffff");
    expect(new Set(notes.map((n) => n.fill))).toEqual(
      new Set(["真", "偽", "取得不能"]),
    );
    // 偽の塗り（白）に真の文字色（#16a34a）は約3.3で注記、偽の文字色（#64748b）は4.76。
    expect(notes.find((n) => n.row === "真" && n.fill === "偽")?.low).toBe(
      true,
    );
    expect(notes.find((n) => n.row === "偽" && n.fill === "偽")?.low).toBe(
      false,
    );
  });
  it("欄が読めない間は見本の元が無い", () => {
    expect(readLabelDisplay(form({ displayMode: "none" }))).toBeUndefined();
    expect(
      readLabelDisplay(form({ displayMode: "bool", trueColor: "x" })),
    ).toBeUndefined();
  });
});
