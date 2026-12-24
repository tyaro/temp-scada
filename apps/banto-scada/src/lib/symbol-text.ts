import {
  isAreaShape,
  type Project,
  type ScreenObject,
  type SymbolDefinition,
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

/** ある配置に入れた、配置ごとの文言 1 つ。確かめる画面と、消す命令の照合に使う。 */
export interface TextValueEntry {
  objectId: string;
  argumentId: string;
  value: SymbolTextValue;
}

/** 宣言を使っている定義の中の文字（非表示・ロック中も含む。重なり順）。 */
export function textArgumentUsages(
  definition: SymbolDefinition,
  argumentId: string,
): ScreenObject[] {
  return definition.objects
    .filter(({ shape }) => textArgumentOf(shape) === argumentId)
    .sort((a, b) => a.order - b.order);
}

/** 宣言を消すと一緒に消える、全画面の配置の値。 */
export function textValuesOf(
  project: Project,
  symbolId: string,
  argumentId: string,
): TextValueEntry[] {
  return project.screens.flatMap(({ objects }) =>
    objects.flatMap(({ id, shape }) =>
      shape.type === "symbol" &&
      shape.symbolId === symbolId &&
      shape.textValues &&
      Object.hasOwn(shape.textValues, argumentId)
        ? [{ objectId: id, argumentId, value: shape.textValues[argumentId] }]
        : [],
    ),
  );
}

/** 別の定義へ差し替えるときの、値の行き先。名前が同じ宣言へ移し、無ければ捨てる。 */
export interface TextValueMove extends TextValueEntry {
  name: string;
  /** 移る先の宣言。無ければ捨てる。 */
  target?: string;
}
export function planSymbolSwap(
  project: Project,
  object: ScreenObject,
  symbolId: string,
): TextValueMove[] {
  const { shape } = object;
  if (shape.type !== "symbol" || shape.symbolId === symbolId) return [];
  const declared = (id: string) =>
    project.symbols.find((definition) => definition.id === id)?.textArguments ??
    [];
  const targets = new Map(declared(symbolId).map(({ id, name }) => [name, id]));
  // 並びは、今の定義の宣言の並び。
  return declared(shape.symbolId).flatMap(({ id, name }) =>
    shape.textValues && Object.hasOwn(shape.textValues, id)
      ? [
          {
            objectId: object.id,
            argumentId: id,
            value: shape.textValues[id],
            name,
            target: targets.get(name),
          },
        ]
      : [],
  );
}

/** 確かめた一覧に、消える値がすべて（同じ文言・訳で）入っているか。 */
export function coversTextValues(
  confirmed: readonly TextValueEntry[],
  lost: readonly TextValueEntry[],
): boolean {
  return lost.every((entry) =>
    confirmed.some(
      (item) =>
        item.objectId === entry.objectId &&
        item.argumentId === entry.argumentId &&
        item.value.text === entry.value.text &&
        item.value.textTranslations?.ja === entry.value.textTranslations?.ja &&
        item.value.textTranslations?.en === entry.value.textTranslations?.en,
    ),
  );
}

/** 文字から宣言を外す。文言はそのまま、全配置に共通の固定の文字になる。 */
export function detachTextArgument(object: ScreenObject) {
  if (object.shape.type === "text") delete object.shape.textArgument;
  else if (isAreaShape(object.shape)) delete object.shape.label?.textArgument;
}
