import type { ScreenObject } from "./project";
import type { TrendDefinition } from "./trend-definitions";

/** 配置が指すトレンドの定義の id。 */
export function referencedTrendIds(
  objects: readonly ScreenObject[],
): Set<string> {
  return new Set(
    objects.flatMap(({ shape }) =>
      shape.type === "trend" ? [shape.trendId] : [],
    ),
  );
}

/**
 * 貼り付けるトレンドが貼付け先の定義を指せるか。定義は id で照合し、clipboard の定義は
 * 取り込まない（名前は文言にだけ使う）。指せなければ Error。
 */
export function assertTrendPasteTarget(
  trendId: string,
  copied: readonly TrendDefinition[],
  destination: readonly TrendDefinition[],
): void {
  if (destination.some(({ id }) => id === trendId)) return;
  const name = copied.find(({ id }) => id === trendId)?.name ?? trendId;
  throw new Error(
    `貼り付け先の Project に、トレンドの定義「${name}」がありません。定義は id で照合します。コピー元の Project か、その定義を引き継いだ Project へ貼り付けるか、トレンドを除いてコピーしてください。`,
  );
}
