import {
  bindingReferences,
  usageLabel,
  type BindingUsage,
} from "./binding-references";
import { compatibleTag } from "./designer/tag-catalog";
import type { CatalogIndex, CellMatch } from "./equipment-binding-table";
import { isAreaShape, type Project, type Shape } from "./project";
import { deriveTemplateId } from "./screen-template";

// 画面の部品が直接読むタグと、Hub のタグ一覧との照合（#536 T3）。ひな形は行の値を埋めた
// 後のページで確かめるので、展開後の Project を渡す。機器の slot は機器の表が照合する。

/** 読む値の型。真偽の表示と塗りは bit、値と状態（整数）の表示は数値のタグを読む。 */
type Expected = "number" | "bool";

const shown = (item: { boolDisplay?: unknown }): Expected =>
  item.boolDisplay ? "bool" : "number";

/**
 * 部品が読むタグの名前ごとに、求める型を集める。表はセルを 1 度だけたどる（#671 レビュー）。
 * 塗りと文字に別のタグを持つ図形は `part`（`BindingUsage`）で分ける。
 */
function expectedTypes(
  shape: Shape,
): (name: string, part: BindingUsage["part"]) => ReadonlySet<Expected> {
  if (shape.type === "table") {
    const names = new Map<string, Set<Expected>>();
    for (const cell of shape.cells.flat()) {
      if (!cell.binding) continue;
      const types = names.get(cell.binding.externalName);
      if (types) types.add(shown(cell));
      else names.set(cell.binding.externalName, new Set([shown(cell)]));
    }
    return (name) => names.get(name) ?? new Set();
  }
  const own = new Set<Expected>([
    shape.type === "text"
      ? shown(shape)
      : shape.type === "level"
        ? "number"
        : "bool",
  ]);
  const label = new Set<Expected>(
    isAreaShape(shape) && shape.label ? [shown(shape.label)] : [],
  );
  return (_, part) => (part === "文字" ? label : own);
}

function match(
  externalName: string,
  expected: ReadonlySet<Expected>,
  index: CatalogIndex,
): CellMatch {
  const tags = index.get(externalName);
  if (!tags?.length) return "missing";
  const fits = (type: Expected) => tags.some((tag) => compatibleTag(tag, type));
  return [...expected].every(fits) ? "found" : "incompatible";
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
  const types = new Map(
    expanded.screens.map((screen) => [
      screen.id,
      new Map(
        screen.objects.map((object) => [
          object.id,
          expectedTypes(object.shape),
        ]),
      ),
    ]),
  );
  const references = bindingReferences(expanded);
  const result: TagCheck = {
    names: references.length,
    missing: [],
    incompatible: [],
  };
  for (const { externalName, usages } of references) {
    const bad: Record<TagProblem["match"], BindingUsage[]> = {
      missing: [],
      incompatible: [],
    };
    for (const usage of usages) {
      const expected = types.get(usage.screenId)!.get(usage.objectId)!;
      const found = match(
        externalName,
        expected(externalName, usage.part),
        index,
      );
      if (found !== "found") bad[found].push(usage);
    }
    for (const kind of ["missing", "incompatible"] as const)
      if (bad[kind].length)
        result[kind].push({ externalName, match: kind, usages: bad[kind] });
  }
  return result;
}

/**
 * タグ名・ページ名・部品の名前で絞り込む。名前が合えば全部の使用箇所、合わなければ
 * 合った使用箇所だけを残す（多いページの中から目的の行を選べるように）。
 */
export function searchProblems(
  problems: readonly TagProblem[],
  query: string,
): readonly TagProblem[] {
  const normalize = (value: string) =>
    value.normalize("NFKC").toLocaleLowerCase();
  const term = normalize(query.trim());
  if (!term) return problems;
  return problems.flatMap((problem) => {
    if (normalize(problem.externalName).includes(term)) return [problem];
    const usages = problem.usages.filter((usage) =>
      normalize(`${usage.screenName} / ${usageLabel(usage)}`).includes(term),
    );
    return usages.length ? [{ ...problem, usages }] : [];
  });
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
