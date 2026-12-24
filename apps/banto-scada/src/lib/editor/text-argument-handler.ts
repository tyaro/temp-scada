import {
  isAreaShape,
  type Project,
  type ScreenObject,
  type SymbolDefinition,
  type SymbolTextArgument,
} from "../project";
import { projectTranslation } from "../screen-localization";
import {
  planSymbolSwap,
  planTextArgumentRemoval,
  samePlan,
  textArgumentOf,
  textArgumentUsages,
} from "../symbol-text";
import { normalizeTextNewlines } from "../text-content";
import type { ObjectPatch, SymbolCommand } from "./commands";
import { unhandledCommand } from "./unhandled-command";

// Symbol の配置ごとの文言（#345 A2）の編集。仕様: docs/design/graphics/symbol-text-argument.md

const LIMIT = 16;
const NAME_LIMIT = 40;

export type TextArgumentCommand = Extract<
  SymbolCommand,
  {
    type:
      | "add-text-argument"
      | "rename-text-argument"
      | "move-text-argument"
      | "remove-text-argument";
  }
>;
export function isTextArgumentCommand(
  command: SymbolCommand,
): command is TextArgumentCommand {
  return command.type.endsWith("-text-argument");
}

function argumentName(
  definition: SymbolDefinition,
  value: string,
  current?: SymbolTextArgument,
): string {
  const name = value.trim();
  if (!name) throw new Error("「配置ごとの文言」の名前を入力してください");
  if ([...name].length > NAME_LIMIT)
    throw new Error(
      `「配置ごとの文言」の名前は${NAME_LIMIT}文字以内にしてください`,
    );
  if (/\p{Cc}/u.test(name))
    throw new Error("「配置ごとの文言」の名前に改行や制御文字は使えません");
  if (
    definition.textArguments?.some(
      (item) => item !== current && item.name === name,
    )
  )
    throw new Error("同じ名前の「配置ごとの文言」があります");
  return name;
}

function addArgument(
  definition: SymbolDefinition,
  id: string,
  name: string,
): void {
  const list = definition.textArguments ?? [];
  if (list.length >= LIMIT)
    throw new Error(`「配置ごとの文言」は 1 つの定義に${LIMIT}件までです`);
  if (list.some((item) => item.id === id))
    throw new Error("「配置ごとの文言」の宣言の ID が重複しています");
  definition.textArguments = [
    ...list,
    { id, name: argumentName(definition, name) },
  ];
}

/** 値を 1 つ消す。最後の 1 つなら欄ごと外す。 */
export function deleteTextValue(object: ScreenObject, argumentId: string) {
  if (object.shape.type !== "symbol" || !object.shape.textValues) return;
  delete object.shape.textValues[argumentId];
  if (!Object.keys(object.shape.textValues).length)
    delete object.shape.textValues;
}

export function applyTextArgumentCommand(
  next: Project,
  definition: SymbolDefinition,
  command: TextArgumentCommand,
): void {
  if (command.type === "add-text-argument")
    return addArgument(definition, command.argumentId, command.name);
  const list = definition.textArguments ?? [];
  const index = list.findIndex((item) => item.id === command.argumentId);
  if (index < 0) throw new Error("「配置ごとの文言」の宣言が見つかりません");
  if (command.type === "rename-text-argument")
    list[index].name = argumentName(definition, command.name, list[index]);
  else if (command.type === "move-text-argument") {
    const target = index + (command.direction === "up" ? -1 : 1);
    if (target < 0 || target >= list.length) return;
    [list[index], list[target]] = [list[target], list[index]];
  } else if (command.type === "remove-text-argument") {
    if (textArgumentUsages(definition, command.argumentId).length)
      throw new Error(
        "定義の中の文字が使っている「配置ごとの文言」は削除できません。先に文字から外してください。",
      );
    const plan = planTextArgumentRemoval(
      next,
      definition.id,
      command.argumentId,
    )!;
    if (!samePlan(command.confirmed, plan))
      throw new Error(
        "確かめた後に「配置ごとの文言」が変わりました。消える文言を確かめ直してから削除してください。",
      );
    const ids = new Set(plan.values.map(({ objectId }) => objectId));
    for (const { objects } of next.screens)
      for (const object of objects)
        if (ids.has(object.id)) deleteTextValue(object, command.argumentId);
    list.splice(index, 1);
    if (!list.length) delete definition.textArguments;
  } else return unhandledCommand(command);
}

/** 「配置ごとの文言」は固定の文言だけに付く。値を読む文字に替える前に断る。 */
export function assertFixedText(object: ScreenObject) {
  if (textArgumentOf(object.shape) !== undefined)
    throw new Error(
      "「配置ごとの文言」を付けた文字には、slot・機器情報・タグを割り当てられません",
    );
}

/** 文字に宣言を付ける。表示元を外す変更と同じ確定で送れるよう、ほかの項目の後に当てる。 */
export function attachTextArgument(
  definition: SymbolDefinition | undefined,
  object: ScreenObject,
  argument: NonNullable<ObjectPatch["textArgument"]>,
) {
  const { shape } = object;
  const owner =
    shape.type === "text"
      ? shape
      : isAreaShape(shape)
        ? shape.label
        : undefined;
  if (!definition || !owner)
    throw new Error("「配置ごとの文言」は共有定義の中の文字にだけ付けられます");
  if (
    owner.binding ||
    ("slotBinding" in owner && owner.slotBinding) ||
    ("equipmentProperty" in owner && owner.equipmentProperty)
  )
    throw new Error(
      "slot・機器情報・タグを表示する文字には「配置ごとの文言」を付けられません",
    );
  if (argument.create !== undefined)
    addArgument(definition, argument.argumentId, argument.create);
  else if (
    !definition.textArguments?.some(({ id }) => id === argument.argumentId)
  )
    throw new Error("「配置ごとの文言」の宣言が見つかりません");
  owner.textArgument = { argumentId: argument.argumentId };
}

/** 配置の値を入れる・既定に戻す。 */
export function applyTextValues(
  next: Project,
  object: ScreenObject,
  values: NonNullable<ObjectPatch["textValues"]>,
) {
  const { shape } = object;
  if (shape.type !== "symbol")
    throw new Error("配置ごとの文言は画面の Symbol 配置にだけ入れられます");
  const declared = next.symbols.find(
    ({ id }) => id === shape.symbolId,
  )?.textArguments;
  for (const [id, value] of Object.entries(values)) {
    if (!declared?.some((item) => item.id === id))
      throw new Error("「配置ごとの文言」の宣言が見つかりません");
    if (value === null) {
      deleteTextValue(object, id);
      continue;
    }
    const text = normalizeTextNewlines(value.text);
    if ([...text].length > 1000)
      throw new Error("文言は1000文字以内にしてください");
    const translated =
      value.translatedText === undefined
        ? undefined
        : normalizeTextNewlines(value.translatedText);
    // 空の値は「文字を出さない」なので、訳を持たない。
    if (!text && translated?.trim())
      throw new Error("文言を空にするときは、訳も空にしてください");
    const textTranslations = !text
      ? undefined
      : translated === undefined
        ? shape.textValues?.[id]?.textTranslations
        : projectTranslation(next, translated);
    (shape.textValues ??= {})[id] = {
      text,
      ...(textTranslations ? { textTranslations } : {}),
    };
  }
}

/** 参照先を別の定義へ替える。名前が同じ宣言へ値を移し、消える値は確かめた計画だけで捨てる。 */
export function swapSymbol(
  next: Project,
  object: ScreenObject,
  symbolId: string,
  confirmed?: ObjectPatch["symbolSwap"],
) {
  if (object.shape.type !== "symbol") return;
  const plan = planSymbolSwap(next, object, symbolId)!;
  if (confirmed && !samePlan(confirmed, plan))
    throw new Error(
      "確かめた後に Symbol 定義か「配置ごとの文言」が変わりました。差し替えを確かめ直してください。",
    );
  if (object.shape.symbolId === symbolId) return;
  const lost = plan.values.filter(({ target }) => target === undefined);
  if (lost.length && !confirmed)
    throw new Error(
      `差し替え先に同じ名前の「配置ごとの文言」が無いので、${lost.map(({ name }) => `「${name}」`).join("")}に入れた文言が消えます。消える文言を確かめてから差し替えてください。`,
    );
  object.shape.symbolId = symbolId;
  const moved = plan.values.flatMap(({ target, value }) =>
    target === undefined ? [] : [[target, value] as const],
  );
  if (moved.length) object.shape.textValues = Object.fromEntries(moved);
  else delete object.shape.textValues;
}
