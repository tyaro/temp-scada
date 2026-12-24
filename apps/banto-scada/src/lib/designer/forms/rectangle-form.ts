import type { EditCommand } from "../../editor";
import type { RectangleForm, ScreenObject } from "../../project";
import { parseNumericProperty } from "../numeric-properties";
import type { ShapePaintContext, ShapePaintInput } from "./shape-paint";

/** 形を選んだときの初めの値。挿入の初期形（`polygon-presets.ts`）と同じ。 */
export const DEFAULT_CORNER_RATIO = 0.5;
export const DEFAULT_SIDE_LINE_INSET = 12;

export function rectangleFormValues(object: ScreenObject) {
  const form =
    object.shape.type === "rectangle" ? object.shape.form : undefined;
  const ratio = form?.type === "rounded" ? form.ratio : DEFAULT_CORNER_RATIO;
  return {
    rectangleForm: form?.type ?? "none",
    cornerRatio: String(Number((ratio * 100).toPrecision(15))),
    sideLineInset: String(
      form?.type === "sideLines" ? form.inset : DEFAULT_SIDE_LINE_INSET,
    ),
  };
}

function formFromData(data: ShapePaintInput["data"]): RectangleForm | null {
  switch (data.get("rectangleForm")) {
    case "none":
      return null;
    case "rounded": {
      const percent = parseNumericProperty(String(data.get("cornerRatio")));
      if (!(percent > 0 && percent <= 50))
        throw new Error("角の丸みは0より大きく50以下にしてください。");
      return { type: "rounded", ratio: percent / 100 };
    }
    case "sideLines": {
      const inset = parseNumericProperty(String(data.get("sideLineInset")));
      if (!(inset >= 1 && inset <= 1000))
        throw new Error("縦線の位置は1以上1000以下にしてください。");
      return { type: "sideLines", inset };
    }
    default:
      throw new Error("矩形の形を選択してください。");
  }
}

/** Parse the form without changing Project, history or the draft registry. */
export function rectangleFormCommand(
  { data, objectId, targetKey }: ShapePaintInput,
  { generation, screenId, definition, selected }: ShapePaintContext,
): EditCommand {
  if (
    !selected ||
    targetKey !== `${generation}:${screenId}:${definition}` ||
    selected.id !== objectId ||
    selected.shape.type !== "rectangle"
  )
    throw new Error(
      "矩形の形の適用先が変更されています。選択し直してください。",
    );
  return {
    type: "update",
    screenId,
    objectId: selected.id,
    patch: { rectangleForm: formFromData(data) },
  };
}
