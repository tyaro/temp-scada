import type { Project } from "./project";
import { supportsStateColor } from "./state-color";

/**
 * 図形・線の `boolColor`（#343 B1）の意味検証。schema の後に呼ぶ。Rust の
 * scada-model の検査と同じ理由で拒否する。`binding` との両方あり・`stateColor`
 * との排他・blink の規則は schema が見る。
 */
export function validateBoolColors(project: Project) {
  for (const owner of [...project.screens, ...project.symbols]) {
    const inSymbol = project.symbols.includes(owner as never);
    for (const object of owner.objects) {
      const shape = object.shape;
      if (!("boolColor" in shape) || !shape.boolColor) continue;
      if (inSymbol)
        throw new Error("Symbol 定義内の図形にはタグの色を設定できません");
      if (!supportsStateColor(object))
        throw new Error("タグの色には有効な単色塗りが必要です");
      const { true: on, false: off, unknownColor } = shape.boolColor;
      const unknown = unknownColor.toLowerCase();
      if (
        unknown === on.color.toLowerCase() ||
        unknown === off.color.toLowerCase()
      )
        throw new Error("取得不能の色は真・偽の色と別の色にしてください");
    }
  }
}
