import type { Project } from "./project";
import { placedSymbolTexts, type PlacedSymbolText } from "./symbol-text";
/** 使用先の一覧に共通の、配置の場所（機器の使用先も使う）。 */
export interface PlacementUsage {
  name?: string;
  visible?: boolean;
  screenId: string;
  screenName: string;
  objectId: string;
  order: number;
  x: number;
  y: number;
}
export interface SymbolUsage extends PlacementUsage {
  symbolId: string;
  /** 配置ごとの文言（#345）。入れていなければ空。 */
  texts: PlacedSymbolText[];
}
/** 保存しない参照一覧。画面順と配置の重なり順で、完全一致の定義 ID を探す。 */
export function symbolUsages(
  project: Project,
  symbolId: string,
): SymbolUsage[] {
  const definition = project.symbols.find(({ id }) => id === symbolId);
  return project.screens.flatMap((screen) =>
    [...screen.objects]
      .sort((a, b) => a.order - b.order)
      .filter(
        (object) =>
          object.shape.type === "symbol" && object.shape.symbolId === symbolId,
      )
      .map((object) => ({
        ...(object.name ? { name: object.name } : {}),
        ...(object.visible === false ? { visible: false } : {}),
        symbolId,
        screenId: screen.id,
        screenName: screen.name,
        objectId: object.id,
        order: object.order,
        x: object.x,
        y: object.y,
        texts: placedSymbolTexts(definition, object),
      })),
  );
}
