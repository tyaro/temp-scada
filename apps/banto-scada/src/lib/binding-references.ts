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
  /**
   * 面の図形が文字のタグ（`label.binding`、#598 S3）を持つときの、図形の中の使い先。
   * 塗りと文字が同じタグでも 2 件に分ける。文字のタグが無い図形には付けない。
   */
  part?: "塗り" | "文字";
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
function partSuffix(usage: BindingUsage): string {
  return usage.part ? ` · ${usage.part}` : "";
}
/** 参照の一覧・置換の差分の表示名。 */
export function usageLabel(usage: BindingUsage): string {
  return (usage.name ?? usageKindLabel(usage)) + partSuffix(usage);
}
/** 読み上げ名。名前があれば種類と順序を括弧で添える。 */
export function usageAccessibleLabel(usage: BindingUsage): string {
  return (
    (usage.name
      ? `${usage.name}（${usageKindLabel(usage)}）`
      : usageKindLabel(usage)) + partSuffix(usage)
  );
}
/** 一覧の行の key。同じ配置の塗りと文字（#598 S3）を別の行にする。 */
export function usageKey(usage: BindingUsage): string {
  return usage.part ? `${usage.objectId}:${usage.part}` : usage.objectId;
}
/** 使い先の配置の数（塗りと文字の 2 件は 1 配置）。 */
export function usageObjectCount(usages: BindingUsage[]): number {
  return new Set(usages.map((usage) => usage.objectId)).size;
}
/**
 * 配置が読むタグを使い先ごとに。表は同じタグを複数のセルで読むことがあるので配置ごとに 1 件、
 * 文字のタグを持つ面の図形は塗りと文字を別に出す（#598 S3）。
 */
function objectTagUsages(
  shape: Shape,
): { externalName: string; part?: BindingUsage["part"] }[] {
  if (isAreaShape(shape) && shape.label?.binding)
    return [
      ...(shape.binding
        ? [{ externalName: shape.binding.externalName, part: "塗り" as const }]
        : []),
      { externalName: shape.label.binding.externalName, part: "文字" as const },
    ];
  return [
    ...new Set(shapeTagBindings(shape).map((binding) => binding.externalName)),
  ].map((externalName) => ({ externalName }));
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
      for (const { externalName, part } of objectTagUsages(object.shape)) {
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
          ...(part ? { part } : {}),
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
