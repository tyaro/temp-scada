import { describe, expect, it } from "vitest";
import {
  boolColorCommand,
  boolColorFormValues,
  BOOL_COLOR_TRUE,
  BOOL_COLOR_UNKNOWN,
  type BoolColorContext,
} from "./bool-color";
import { stateColorCommand } from "./state-color";
import { createProject } from "../../new-project";
import { applyCommand } from "../../editor";
import { parseProject, serializeProject, type Project } from "../../project";
import { boolColorLabelColor, defaultShapeLabel } from "../../shape-label";

function fixture(kind: "rectangle" | "line" = "rectangle") {
  const empty = createProject(),
    screenId = empty.screens[0].id;
  const project = applyCommand(empty, { type: "add", screenId, kind }, "edit");
  return { project, screenId, selected: project.screens[0].objects[0] };
}
function context(project: Project, screenId: string): BoolColorContext {
  return {
    generation: 1,
    screenId,
    definition: false,
    selected: project.screens[0].objects[0],
  };
}
function form(values: Record<string, string>) {
  const data = new FormData();
  for (const [name, value] of Object.entries(values)) data.set(name, value);
  return data;
}
const enabled = {
  boolDisplayMode: "enabled",
  externalName: "PLC01.Step.Heat",
  trueColor: "#16a34a",
  trueBlink: "color",
  trueBlinkColor: "#fde047",
  falseColor: "#334155",
  falseBlink: "none",
  falseBlinkColor: "#fde047",
  unknownColor: "#d97706",
};

describe("タグの色のフォーム（#343 B3）", () => {
  it("既定は真が緑・偽が今の塗り・取得不能が橙で、使用しない", () => {
    const { selected } = fixture();
    const values = boolColorFormValues(selected);
    expect(values.boolDisplayMode).toBe("disabled");
    expect(values.trueColor).toBe(BOOL_COLOR_TRUE);
    expect(values.unknownColor).toBe(BOOL_COLOR_UNKNOWN);
    if (
      selected.shape.type !== "rectangle" ||
      selected.shape.paint.fill.paint.type !== "solid"
    )
      throw new Error("fixture");
    expect(values.falseColor).toBe(
      selected.shape.paint.fill.paint.color.toLowerCase(),
    );
  });

  it("適用で 1 履歴、保存・再読込でタグと色を保ち、使用しないで両方を外す", () => {
    const { project, screenId } = fixture();
    const objectId = project.screens[0].objects[0].id;
    const command = boolColorCommand(
      { data: form(enabled), objectId, targetKey: `1:${screenId}:false` },
      context(project, screenId),
    );
    const applied = applyCommand(project, command, "edit");
    const shape = applied.screens[0].objects[0].shape;
    expect("binding" in shape && shape.binding).toEqual({
      externalName: "PLC01.Step.Heat",
    });
    expect("boolColor" in shape && shape.boolColor).toEqual({
      true: { color: "#16a34a", blink: true, blinkColor: "#fde047" },
      false: { color: "#334155" },
      unknownColor: "#d97706",
    });
    const reloaded = parseProject(serializeProject(applied));
    expect(reloaded.screens[0].objects[0].shape).toEqual(shape);
    // フォームの基準値は保存済みの値になる。
    expect(boolColorFormValues(applied.screens[0].objects[0])).toMatchObject({
      boolDisplayMode: "enabled",
      externalName: "PLC01.Step.Heat",
      trueBlink: "color",
      falseBlink: "none",
    });
    const removed = applyCommand(
      applied,
      boolColorCommand(
        {
          data: form({ ...enabled, boolDisplayMode: "disabled" }),
          objectId,
          targetKey: `1:${screenId}:false`,
        },
        context(applied, screenId),
      ),
      "edit",
    );
    const after = removed.screens[0].objects[0].shape;
    expect("binding" in after && after.binding).toBeFalsy();
    expect("boolColor" in after && after.boolColor).toBeFalsy();
  });

  it("線にも付けられる", () => {
    const { project, screenId } = fixture("line");
    const objectId = project.screens[0].objects[0].id;
    const applied = applyCommand(
      project,
      boolColorCommand(
        { data: form(enabled), objectId, targetKey: `1:${screenId}:false` },
        context(project, screenId),
      ),
      "edit",
    );
    const shape = applied.screens[0].objects[0].shape;
    expect(shape.type).toBe("polyline");
    // 偽の既定は今の線の色。
    expect(boolColorFormValues(project.screens[0].objects[0]).falseColor).toBe(
      (project.screens[0].objects[0].fill ?? "#000000").toLowerCase(),
    );
    expect("boolColor" in shape && shape.boolColor?.unknownColor).toBe(
      "#d97706",
    );
  });

  it("理由つきで拒否する", () => {
    const { project, screenId } = fixture();
    const objectId = project.screens[0].objects[0].id;
    const run = (
      values: Record<string, string>,
      targetKey = `1:${screenId}:false`,
    ) =>
      boolColorCommand(
        { data: form(values), objectId, targetKey },
        context(project, screenId),
      );
    expect(() => run({ ...enabled, externalName: " " })).toThrow(
      "タグ（外部名）を入力してください",
    );
    expect(() => run({ ...enabled, unknownColor: "#16A34A" })).toThrow(
      "取得不能の色は真・偽の色と別の色",
    );
    expect(() => run({ ...enabled, trueColor: "green" })).toThrow(
      "真の色は #RRGGBB",
    );
    expect(() => run(enabled, `1:${screenId}:true`)).toThrow(
      "選択し直してください",
    );
  });

  it("状態表示の色の追従とはどちらか一方", () => {
    const { project, screenId } = fixture();
    const objectId = project.screens[0].objects[0].id;
    const following = structuredClone(project);
    const shape = following.screens[0].objects[0].shape;
    if (shape.type !== "rectangle") throw new Error("fixture");
    shape.stateColor = { textId: "text-1" };
    expect(() =>
      boolColorCommand(
        { data: form(enabled), objectId, targetKey: `1:${screenId}:false` },
        context(following, screenId),
      ),
    ).toThrow("先に追従を解除");
    const withTag = applyCommand(
      project,
      boolColorCommand(
        { data: form(enabled), objectId, targetKey: `1:${screenId}:false` },
        context(project, screenId),
      ),
      "edit",
    );
    expect(() =>
      stateColorCommand(
        {
          data: form({ stateColorTextId: "text-1" }),
          objectId,
          targetKey: `1:${screenId}:false`,
        },
        {
          ...context(withTag, screenId),
          owner: withTag.screens[0],
        },
      ),
    ).toThrow();
  });

  it("塗りが単色でなければ拒否する", () => {
    const { project, screenId } = fixture();
    const objectId = project.screens[0].objects[0].id;
    const noFill = structuredClone(project);
    const shape = noFill.screens[0].objects[0].shape;
    if (shape.type !== "rectangle") throw new Error("fixture");
    shape.paint.fill.enabled = false;
    expect(() =>
      boolColorCommand(
        { data: form(enabled), objectId, targetKey: `1:${screenId}:false` },
        context(noFill, screenId),
      ),
    ).toThrow("有効な単色塗り");
  });
});

describe("タグの色を持つ図形の文字の既定の色", () => {
  it("真・偽・取得不能・点滅の消灯側の最小のコントラスト比が大きい方を選ぶ", () => {
    // 濃い色ばかりなら白。
    expect(
      boolColorLabelColor(
        {
          true: { color: "#14532d" },
          false: { color: "#1e293b" },
          unknownColor: "#7c2d12",
        },
        1,
        "#0b1220",
      ),
    ).toBe("#ffffff");
    // 明るい色ばかりなら暗い色。
    expect(
      boolColorLabelColor(
        {
          true: { color: "#bbf7d0" },
          false: { color: "#f1f5f9" },
          unknownColor: "#fde68a",
        },
        1,
        "#ffffff",
      ),
    ).toBe("#0f172a");
    // 点滅の 2 つめの色も比べる: 明るい 2 つめの色が混ざると、白の最小の比が下がる。
    const dark = {
      true: { color: "#14532d" },
      false: { color: "#1e293b" },
      unknownColor: "#7c2d12",
    };
    expect(
      boolColorLabelColor(
        {
          ...dark,
          true: { color: "#14532d", blink: true, blinkColor: "#ffffff" },
        },
        1,
        "#0b1220",
      ),
    ).toBe("#0f172a");
  });

  it("配置の不透明度は塗りと文字の両方に掛けて比べる（描画と同じ順）", () => {
    const gray = {
      true: { color: "#777777" },
      false: { color: "#777777" },
      unknownColor: "#787878",
    };
    // 塗りだけを薄くして比べると暗い文字だが、文字も同じだけ薄くなる実際の見え方では白の方が読める。
    expect(boolColorLabelColor(gray, 0.5, "#ffffff")).toBe("#0f172a");
    expect(boolColorLabelColor(gray, 1, "#ffffff", 0.5)).toBe("#ffffff");
  });

  it("label が無い図形の既定の label はタグの色に合わせる", () => {
    const { project } = fixture();
    const object = structuredClone(project.screens[0].objects[0]);
    if (object.shape.type !== "rectangle") throw new Error("fixture");
    object.shape.binding = { externalName: "PLC01.Step.Heat" };
    object.shape.boolColor = {
      true: { color: "#bbf7d0" },
      false: { color: "#f1f5f9" },
      unknownColor: "#fde68a",
    };
    expect(defaultShapeLabel(object, "#ffffff").color).toBe("#0f172a");
  });
});
