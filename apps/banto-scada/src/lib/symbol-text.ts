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

/** 宣言を使っている定義の中の文字（非表示・ロック中も含む。重なり順）。 */
export function textArgumentUsages(
  definition: SymbolDefinition,
  argumentId: string,
): ScreenObject[] {
  return definition.objects
    .filter(({ shape }) => textArgumentOf(shape) === argumentId)
    .sort((a, b) => a.order - b.order);
}

/** 配置に入れた文言を、宣言の並びで 1 行ずつにしたもの（一覧と検索で使う）。 */
export interface PlacedSymbolText {
  name: string;
  /** 空は「文字を出さない」。 */
  text: string;
  /** 定義の中の文字が使っているか。使っていなければ、図面には出ていない。 */
  used: boolean;
}
/** 定義ごとに 1 回だけ作り、その定義の配置に順に当てる（使われている宣言は、先に 1 度だけ調べる）。 */
export function placedSymbolTexts(
  definition: SymbolDefinition | undefined,
): (object: ScreenObject) => PlacedSymbolText[] {
  const list = definition?.textArguments ?? [];
  if (!list.length) return () => [];
  const used = new Set(
    definition!.objects.map(({ shape }) => textArgumentOf(shape)),
  );
  return ({ shape }) => {
    const values = shape.type === "symbol" ? shape.textValues : undefined;
    if (!values) return [];
    return list.flatMap(({ id, name }) =>
      Object.hasOwn(values, id)
        ? [
            {
              name,
              text: values[id].text.replace(/\n/g, " "),
              used: used.has(id),
            },
          ]
        : [],
    );
  };
}

/**
 * 宣言の削除で消えるもの。確かめる画面はこれを示し、命令にそのまま渡す。命令は今の Project
 * から作り直したものと丸ごと比べるので、確かめた後に何かが変わっていれば実行しない。
 * 宣言の id は定義の中だけで一意（定義を複製しても同じ id）なので、定義と名前も持つ。
 */
export interface TextArgumentRemoval {
  symbolId: string;
  argumentId: string;
  name: string;
  values: { objectId: string; value: SymbolTextValue }[];
}
export function planTextArgumentRemoval(
  project: Project,
  symbolId: string,
  argumentId: string,
): TextArgumentRemoval | undefined {
  const argument = argumentsOf(project, symbolId).find(
    ({ id }) => id === argumentId,
  );
  if (!argument) return;
  return {
    symbolId,
    argumentId,
    name: argument.name,
    values: project.screens.flatMap(({ objects }) =>
      objects.flatMap(({ id, shape }) =>
        shape.type === "symbol" &&
        shape.symbolId === symbolId &&
        shape.textValues &&
        Object.hasOwn(shape.textValues, argumentId)
          ? [{ objectId: id, value: shape.textValues[argumentId] }]
          : [],
      ),
    ),
  };
}

/** 配置を別の定義へ差し替えるときの、値の行き先。使い方は `TextArgumentRemoval` と同じ。 */
export interface SymbolSwapPlan {
  objectId: string;
  from: string;
  to: string;
  /** 今の定義の宣言の並び。名前が同じ宣言へ移し、`target` が無ければ捨てる。 */
  values: {
    argumentId: string;
    name: string;
    target?: string;
    value: SymbolTextValue;
  }[];
}
export function planSymbolSwap(
  project: Project,
  object: ScreenObject,
  to: string,
): SymbolSwapPlan | undefined {
  const { shape } = object;
  if (shape.type !== "symbol") return;
  const targets = new Map(
    argumentsOf(project, to).map(({ id, name }) => [name, id]),
  );
  return {
    objectId: object.id,
    from: shape.symbolId,
    to,
    values: argumentsOf(project, shape.symbolId).flatMap(({ id, name }) =>
      shape.textValues && Object.hasOwn(shape.textValues, id)
        ? [
            {
              argumentId: id,
              name,
              target: targets.get(name),
              value: shape.textValues[id],
            },
          ]
        : [],
    ),
  };
}
const argumentsOf = (project: Project, symbolId: string) =>
  project.symbols.find(({ id }) => id === symbolId)?.textArguments ?? [];

/** 確かめた計画が、今作り直した計画と同じか。 */
export function samePlan<T extends TextArgumentRemoval | SymbolSwapPlan>(
  confirmed: T,
  current: T,
): boolean {
  return planKey(confirmed) === planKey(current);
}
const planKey = (plan: TextArgumentRemoval | SymbolSwapPlan) =>
  JSON.stringify([
    "from" in plan
      ? [plan.objectId, plan.from, plan.to]
      : [plan.symbolId, plan.argumentId, plan.name],
    plan.values.map((item) => [
      "objectId" in item
        ? item.objectId
        : [item.argumentId, item.name, item.target ?? null],
      item.value.text,
      item.value.textTranslations?.ja ?? null,
      item.value.textTranslations?.en ?? null,
    ]),
  ]);

/** 文字から宣言を外す。文言はそのまま、全配置に共通の固定の文字になる。 */
export function detachTextArgument(object: ScreenObject) {
  if (object.shape.type === "text") delete object.shape.textArgument;
  else if (isAreaShape(object.shape)) delete object.shape.label?.textArgument;
}
