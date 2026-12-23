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

/** 同じ種別の機器（`from` の置き換え先に選べるもの）。 */
export function sameTypeEquipment(
  project: Pick<Project, "equipment">,
  from: string,
): EquipmentInstance[] {
  const items = project.equipment ?? [];
  const typeId = items.find((item) => item.id === from)?.typeId;
  return items.filter((item) => item.typeId === typeId);
}

/**
 * 機器を選ぶ欄の候補。欄ごとに、まだどの行も使っていない同じ種別の機器を台帳の順に
 * 割り当てる（ひな形に置いた機器自身が空いていれば、それを先に使う）。無ければ空。
 * 決めるのは利用者で、これは欄の初めの値にだけ使う。
 */
export function suggestTemplateEquipment(
  project: Pick<Project, "equipment">,
  template: ScreenTemplate,
  fields: readonly { key: string; from: string }[],
): Record<string, string> {
  const taken = new Set([
    // 共通から行ごとへ替える機器は、もう共通ではないものとして選べる。
    ...(template.sharedEquipment ?? []).filter(
      (id) => !fields.some(({ from }) => from === id),
    ),
    ...template.instances.flatMap((row) => Object.values(row.equipment ?? {})),
  ]);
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
