import { bindingReferences, type BindingUsage } from "./binding-references";
import { compatibleTag } from "./designer/tag-catalog";
import type { CatalogIndex, CellMatch } from "./equipment-binding-table";
import { isAreaShape, type Project, type Shape } from "./project";
import { deriveTemplateId } from "./screen-template";

// 画面の部品が直接読むタグと、Hub のタグ一覧との照合（#536 T3）。ひな形は行の値を埋めた
// 後のページで確かめるので、展開後の Project を渡す。機器の slot は機器の表が照合する。

/** 読む値の型。真偽の表示と塗りは bit、値と状態（整数）の表示は数値のタグを読む。 */
type Expected = "number" | "bool";

/** 使い先（`BindingUsage` の `part`）がこの名前のタグに求める型。 */
function expectedTypes(
  shape: Shape,
  externalName: string,
  part: BindingUsage["part"],
): Expected[] {
  const shown = (item: { boolDisplay?: unknown }): Expected =>
    item.boolDisplay ? "bool" : "number";
  if (shape.type === "table")
    return shape.cells.flatMap((row) =>
      row.flatMap((cell) =>
        cell.binding?.externalName === externalName ? [shown(cell)] : [],
      ),
    );
  if (shape.type === "text") return [shown(shape)];
  if (shape.type === "level") return ["number"];
  if (part === "文字" && isAreaShape(shape) && shape.label)
    return [shown(shape.label)];
  return ["bool"];
}

function match(
  externalName: string,
  expected: Expected[],
  index: CatalogIndex,
): CellMatch {
  const tags = index.get(externalName);
  if (!tags?.length) return "missing";
  const fits = (type: Expected) => tags.some((tag) => compatibleTag(tag, type));
  return expected.every(fits) ? "found" : "incompatible";
}

export interface TagProblem {
  externalName: string;
  match: "missing" | "incompatible";
  /** 展開後のページの使い先。 */
  usages: BindingUsage[];
}
export interface TagCheck {
  /** 照合した名前の数。 */
  names: number;
  missing: TagProblem[];
  incompatible: TagProblem[];
}

export function checkScreenTags(
  expanded: Project,
  index: CatalogIndex,
): TagCheck {
  const shapes = new Map(
    expanded.screens.map((screen) => [
      screen.id,
      new Map(screen.objects.map((object) => [object.id, object.shape])),
    ]),
  );
  const references = bindingReferences(expanded);
  const result: TagCheck = {
    names: references.length,
    missing: [],
    incompatible: [],
  };
  for (const { externalName, usages } of references)
    for (const kind of ["missing", "incompatible"] as const) {
      const bad = usages.filter(
        ({ screenId, objectId, part }) =>
          match(
            externalName,
            expectedTypes(
              shapes.get(screenId)!.get(objectId)!,
              externalName,
              part,
            ),
            index,
          ) === kind,
      );
      if (bad.length)
        result[kind].push({ externalName, match: kind, usages: bad });
    }
  return result;
}

/** 展開後のページの部品から、編集する画面と部品、表示する行を求める。 */
export function savedPlacement(
  saved: Project,
  screenId: string,
  objectId: string,
): { screenId: string; objectId: string; rowId: string | null } | null {
  for (const screen of saved.screens) {
    if (screen.id === screenId) return { screenId, objectId, rowId: null };
    if (!screen.template?.instances.some((row) => row.id === screenId))
      continue;
    const object = screen.objects.find(
      ({ id }) => deriveTemplateId(screenId, id) === objectId,
    );
    return object
      ? { screenId: screen.id, objectId: object.id, rowId: screenId }
      : null;
  }
  return null;
}
