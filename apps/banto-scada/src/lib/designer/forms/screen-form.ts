import type { EditCommand } from "../../editor";
import type { LineHopStyle } from "../../project";

/** 「交差のまたぎ」の選択肢。空はまたがない。 */
function lineHopsValue(value: unknown): LineHopStyle | false {
  return value === "arc" || value === "cut" ? value : false;
}

export interface ScreenFormContext {
  screenId: string;
  definitionId?: string;
}
export function screenFormCommand(
  data: Pick<FormData, "get">,
  context: ScreenFormContext,
): EditCommand {
  return {
    ...(context.definitionId
      ? { type: "update-symbol" as const, symbolId: context.definitionId }
      : {
          type: "update-screen" as const,
          screenId: context.screenId,
          ...(typeof data.get("translatedName") === "string"
            ? { translatedName: String(data.get("translatedName")) }
            : {}),
          background: String(data.get("background")),
          lineHops: lineHopsValue(data.get("lineHops")),
        }),
    name: String(data.get("name")),
    width: Number(data.get("width")),
    height: Number(data.get("height")),
  };
}
