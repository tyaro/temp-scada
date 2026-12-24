import type { EquipmentInstance } from "../equipment";
import type { Project, Screen } from "../project";
import { screenEquipmentIds, type ScreenTemplate } from "../screen-template";

// ひな形の表の機器の列（#536 T2、docs/design/editor/screen-template.md）。

/**
 * 行ごとに機器を選ぶ列（ひな形に置いた機器の id）。画面で使う機器と、まだ置いて
 * いないが対応のある機器。全ページで共通の機器は入らない。
 */
export function templateEquipmentColumns(
  screen: Pick<Screen, "objects">,
  template: ScreenTemplate,
): string[] {
  const shared = new Set(template.sharedEquipment);
  return [
    ...new Set([
      ...screenEquipmentIds(screen),
      ...template.instances.flatMap((row) => Object.keys(row.equipment ?? {})),
    ]),
  ].filter((id) => !shared.has(id));
}

/**
 * 行のページに、その機器の部品が出るかを答える関数を作る（まだ置いていない機器は出る
 * ものとする）。画面の部品をたどるのは 1 回だけで、行ごとには機器を持つ部品だけを見る
 * （行と機器の多い表で、表のセルを何度もたどらない。#674 レビュー）。
 */
export function equipmentNeeds(screen: Pick<Screen, "objects">) {
  const owners = screen.objects.flatMap((object) => {
    const ids = screenEquipmentIds({ objects: [object] });
    return ids.length ? [{ objectId: object.id, ids }] : [];
  });
  const placed = new Set(owners.flatMap(({ ids }) => ids));
  return (
    row?: Pick<ScreenTemplate["instances"][number], "hiddenObjectIds">,
  ) => {
    const hidden = new Set(row?.hiddenObjectIds);
    if (!hidden.size) return () => true;
    const shown = new Set(
      owners.flatMap(({ objectId, ids }) => (hidden.has(objectId) ? [] : ids)),
    );
    return (from: string) => shown.has(from) || !placed.has(from);
  };
}

/** 同じ種別の機器（`from` の置き換え先に選べるもの）。 */
export function sameTypeEquipment(
  project: Pick<Project, "equipment">,
  from: string,
): EquipmentInstance[] {
  const items = project.equipment ?? [];
  const typeId = items.find((item) => item.id === from)?.typeId;
  return items.filter((item) => item.typeId === typeId);
}

type Field = { key: string; from: string };

/** 今の表が使っている機器。共通から行ごとへ替える機器は、もう共通でないと見る。 */
const sharedIds = (template: ScreenTemplate, fields: readonly Field[]) =>
  (template.sharedEquipment ?? []).filter(
    (id) => !fields.some(({ from }) => from === id),
  );
const rowIds = (template: ScreenTemplate) =>
  template.instances.flatMap((row) => Object.values(row.equipment ?? {}));

/** 選んだ機器の重なり・共通との衝突の説明。確定できるときは `null`。 */
export function templateEquipmentProblem(
  project: Pick<Project, "equipment">,
  template: ScreenTemplate,
  fields: readonly Field[],
  chosen: Readonly<Record<string, string>>,
): string | null {
  const shared = new Set(sharedIds(template, fields));
  const taken = new Set(rowIds(template));
  const seen = new Set<string>();
  for (const { key } of fields) {
    const id = chosen[key];
    if (!id) continue;
    const code = project.equipment?.find((item) => item.id === id)?.code;
    if (shared.has(id))
      return `機器「${code}」は全ページで共通の機器なので選べません`;
    if (taken.has(id)) return `機器「${code}」はほかの行で使っています`;
    if (seen.has(id)) return `機器「${code}」を 2 か所で選んでいます`;
    seen.add(id);
  }
  return null;
}

/**
 * 機器を選ぶ欄の候補。欄ごとに、まだどの行も使っていない同じ種別の機器を台帳の順に
 * 割り当てる（ひな形に置いた機器自身が空いていれば、それを先に使う）。無ければ空。
 * 決めるのは利用者で、これは欄の初めの値にだけ使う。
 */
export function suggestTemplateEquipment(
  project: Pick<Project, "equipment">,
  template: ScreenTemplate,
  fields: readonly Field[],
): Record<string, string> {
  const taken = new Set([...sharedIds(template, fields), ...rowIds(template)]);
  return Object.fromEntries(
    fields.map(({ key, from }) => {
      const free = sameTypeEquipment(project, from).filter(
        (item) => !taken.has(item.id),
      );
      const id = (free.find((item) => item.id === from) ?? free[0])?.id ?? "";
      if (id) taken.add(id);
      return [key, id];
    }),
  );
}
