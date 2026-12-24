import {
  isAreaShape,
  type Project,
  type ScreenObject,
  type SymbolTextValue,
} from "./project";

// Symbol の配置ごとの文言（#345）。仕様: docs/design/graphics/symbol-text-argument.md

/** Text か図形の文字が指す宣言の id。 */
export function textArgumentOf(
  shape: ScreenObject["shape"],
): string | undefined {
  if (shape.type === "text") return shape.textArgument?.argumentId;
  return isAreaShape(shape) ? shape.label?.textArgument?.argumentId : undefined;
}

/** 宣言・参照・値の照合。Rust の `validate_symbol_texts` と同じ順と文言。 */
export function validateSymbolTexts(project: Project) {
  const declared = new Map<string, Set<string>>();
  for (const definition of project.symbols) {
    const ids = new Set<string>();
    const names = new Set<string>();
    for (const { id, name } of definition.textArguments ?? []) {
      if (ids.has(id))
        throw new Error("「配置ごとの文言」の宣言の ID が重複しています");
      ids.add(id);
      if (names.has(name))
        throw new Error("「配置ごとの文言」の宣言の名前が重複しています");
      names.add(name);
    }
    for (const object of definition.objects) {
      const id = textArgumentOf(object.shape);
      if (id !== undefined && !ids.has(id))
        throw new Error("文字が指す「配置ごとの文言」の宣言が見つかりません");
    }
    declared.set(definition.id, ids);
  }
  for (const screen of project.screens)
    for (const { shape } of screen.objects) {
      if (textArgumentOf(shape) !== undefined)
        throw new Error(
          "「配置ごとの文言」は共有定義の中の文字にだけ付けられます",
        );
      if (shape.type !== "symbol" || !shape.textValues) continue;
      const ids = declared.get(shape.symbolId);
      if (!Object.keys(shape.textValues).every((id) => ids?.has(id)))
        throw new Error("Symbol 配置の文言に、定義に無い宣言の値があります");
    }
}

/**
 * 配置の値を当てた、定義の中の配置。値が無ければ定義の文言のまま（同じ object を返す）。
 * 値の訳が無いときも定義の訳へは戻らないように、文言と訳を組で替える。
 */
export function withSymbolText(
  child: ScreenObject,
  values: Record<string, SymbolTextValue> | undefined,
): ScreenObject {
  const id = values && textArgumentOf(child.shape);
  if (!id || !Object.hasOwn(values, id)) return child;
  const { text, textTranslations } = values[id];
  const shape = child.shape;
  if (shape.type === "text")
    return {
      ...child,
      shape: { ...shape, text, textTranslations },
    } as ScreenObject;
  if (!isAreaShape(shape) || !shape.label) return child;
  // 空の値は文字だけを省き、図形は描く。
  return {
    ...child,
    shape: {
      ...shape,
      label: text ? { ...shape.label, text, textTranslations } : undefined,
    },
  } as ScreenObject;
}
