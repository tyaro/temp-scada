import { isAreaShape, type Project, type Shape } from "./project";
import { shapeTagBindings } from "./shape-bindings";
export interface BindingUsage {
  name?: string;
  visible?: boolean;
  screenId: string;
  screenName: string;
  objectId: string;
  order: number;
  /** 配置の種類の表示名（Text・液位・表・矩形・楕円・多角形・線）。 */
  kind: string;
  /** Text の文字、または面の図形の文字（検索に使う）。 */
  text: string;
}
const KIND: Partial<Record<Shape["type"], string>> = {
  text: "Text",
  level: "液位",
  table: "表",
  rectangle: "矩形",
  ellipse: "楕円",
  polygon: "多角形",
  polyline: "線",
};
/**
 * 名前の無い配置の表示名。種類と順序で、面の図形は文字も添えて同じ画面の配置を見分ける
 * （#343 B3。Text の文字は今までどおり添えない）。
 */
export function usageKindLabel(usage: BindingUsage): string {
  const base = `${usage.kind} ${usage.order}`;
  return usage.kind !== "Text" && usage.text
    ? `${base}「${usage.text}」`
    : base;
}
/** 参照の一覧・置換の差分の表示名。 */
export function usageLabel(usage: BindingUsage): string {
  return usage.name ?? usageKindLabel(usage);
}
/** 読み上げ名。名前があれば種類と順序を括弧で添える。 */
export function usageAccessibleLabel(usage: BindingUsage): string {
  return usage.name
    ? `${usage.name}（${usageKindLabel(usage)}）`
    : usageKindLabel(usage);
}
export interface BindingReference {
  externalName: string;
  usages: BindingUsage[];
}
/** Project から算出する参照索引。ID や名前を変換せず、同じ外部名だけを集約する。 */
export function bindingReferences(project: Project): BindingReference[] {
  const groups = new Map<string, BindingReference>();
  for (const screen of project.screens) {
    for (const object of [...screen.objects].sort(
      (a, b) => a.order - b.order,
    )) {
      // 表は同じタグを複数のセルで読むことがある。配置ごとに1件にする。
      const names = new Set(
        shapeTagBindings(object.shape).map((binding) => binding.externalName),
      );
      for (const externalName of names) {
        let group = groups.get(externalName);
        if (!group) {
          group = { externalName, usages: [] };
          groups.set(externalName, group);
        }
        group.usages.push({
          ...(object.name ? { name: object.name } : {}),
          ...(object.visible === false ? { visible: false } : {}),
          screenId: screen.id,
          screenName: screen.name,
          objectId: object.id,
          order: object.order,
          kind: KIND[object.shape.type] ?? object.shape.type,
          text:
            object.shape.type === "text"
              ? object.shape.text
              : isAreaShape(object.shape)
                ? (object.shape.label?.text ?? "")
                : "",
        });
      }
    }
  }
  return [...groups.values()];
}
export function searchReferences(
  references: BindingReference[],
  query: string,
): BindingReference[] {
  const normalize = (value: string) =>
    value.normalize("NFKC").toLocaleLowerCase();
  const term = normalize(query.trim());
  if (!term) return references;
  return references.filter(
    (reference) =>
      normalize(reference.externalName).includes(term) ||
      reference.usages.some(
        (usage) =>
          normalize(usage.screenName).includes(term) ||
          normalize(usage.text).includes(term) ||
          normalize(usage.name ?? "").includes(term),
      ),
  );
}
