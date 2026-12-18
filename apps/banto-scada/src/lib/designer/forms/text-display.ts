import type { EditCommand } from "../../editor";
import type { Screen, ScreenObject, SymbolDefinition } from "../../project";
import { stateColorUsages } from "../../state-color";
import { parseBoolDisplay } from "./bool-display";
import { parseNumericFormat } from "./numeric-format";
import { STATE_DISPLAY_FIELD, parseStateDisplayDraft } from "./state-display";

// 画面直下のタグを結合した Text の「表示」（#598 D5）。値（書式）・真偽・状態の
// どれか 1 つを選び、`format`・`boolDisplay`・`stateDisplay` を排他に置く 1 つの
// update（1 履歴）にする。Symbol 定義の中の slot の Text は今の数値の書式のまま。

export type TextDisplayMode = "format" | "bool" | "state";
export const TEXT_DISPLAY_MODES: { value: TextDisplayMode; label: string }[] = [
  { value: "format", label: "値（書式）" },
  { value: "bool", label: "真偽で文言と色" },
  { value: "state", label: "状態で文言と色" },
];

export const ALARM_COLOR_DISPLAY_REASON =
  "警報の色を持つTextでは真偽・状態の表示を使えません。使うには、先に警報の色を「使わない」にして解除してください。";
export const FOLLOWED_DISPLAY_REASON =
  "状態色の追従先があるため、真偽の表示を外せません（別の表示に替えることもできません）。先に追従を解除してください。";

export interface TextDisplayInput {
  data: Pick<FormData, "get">;
  objectId?: string;
  targetKey?: string;
}
export interface TextDisplayContext {
  generation: number;
  screenId: string;
  definition: boolean;
  selected: ScreenObject | undefined;
  /** 選択の持ち主（状態色の追従先を数える）。 */
  owner?: Screen | SymbolDefinition;
}

/** 保存の値から今の表示の選択。 */
export function textDisplayMode(shape: ScreenObject["shape"]): TextDisplayMode {
  if (shape.type !== "text") return "format";
  if (shape.stateDisplay) return "state";
  if (shape.boolDisplay) return "bool";
  return "format";
}

export function textDisplayCommand(
  input: TextDisplayInput,
  context: TextDisplayContext,
): EditCommand {
  const selected = context.selected;
  if (
    input.targetKey !==
      `${context.generation}:${context.screenId}:${context.definition}` ||
    selected?.id !== input.objectId ||
    selected?.shape.type !== "text" ||
    context.definition ||
    !selected.shape.binding
  )
    throw new Error("表示の適用先が変更されています。選択し直してください。");
  const shape = selected.shape;
  const mode = String(input.data.get("displayMode") ?? "");
  if (mode !== "format" && mode !== "bool" && mode !== "state")
    throw new Error("表示を選択してください。");
  if (mode !== "format" && shape.alarmColor)
    throw new Error(ALARM_COLOR_DISPLAY_REASON);
  if (
    mode !== "bool" &&
    shape.boolDisplay &&
    context.owner &&
    stateColorUsages(context.owner, selected.id).length
  )
    throw new Error(FOLLOWED_DISPLAY_REASON);
  const patch = {
    format: mode === "format" ? parseNumericFormat(input.data) : null,
    boolDisplay:
      mode === "bool"
        ? parseBoolDisplay(
            {
              get: (key) =>
                key === "boolDisplayMode" ? "enabled" : input.data.get(key),
            },
            undefined,
            shape.boolDisplay,
          )
        : null,
    stateDisplay:
      mode === "state"
        ? parseStateDisplayDraft(
            String(input.data.get(STATE_DISPLAY_FIELD) ?? ""),
          )
        : null,
  };
  return {
    type: "update",
    screenId: context.screenId,
    objectId: selected.id,
    patch,
  };
}
