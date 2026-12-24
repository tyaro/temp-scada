import type { SymbolCommand } from "../../editor/commands";
import type { ObjectPatch } from "../../editor";
import { newId } from "../../editor/model-helpers";
import type { Project, ScreenObject, SymbolDefinition } from "../../project";
import { isAreaShape } from "../../project";
import { textArgumentOf, textArgumentUsages } from "../../symbol-text";
import { normalizeTextNewlines } from "../../text-content";

// Symbol の配置ごとの文言（#345 A3）のフォーム。仕様: docs/design/graphics/symbol-text-argument.md

/** 表示元の欄の値。slot 名（英字か `_` で始まる）・機器情報（`@`）と重ならない印を付ける。 */
const PREFIX = "#";
export const NEW_TEXT_ARGUMENT = "#new";
export const textArgumentChoice = (argumentId: string) => PREFIX + argumentId;
export const isTextArgumentChoice = (value: string) => value.startsWith(PREFIX);

/** 文字が今指している宣言の、欄の値。無ければ空。 */
export function currentTextArgumentChoice(object: ScreenObject): string {
  const id = textArgumentOf(object.shape);
  return id === undefined ? "" : textArgumentChoice(id);
}

/** 選んだ値から、宣言を付ける・外す・作って付ける変更を作る。変わらなければ何も返さない。 */
export function textArgumentPatch(
  choice: string,
  name: string,
  object: ScreenObject,
): Pick<ObjectPatch, "textArgument"> {
  if (choice === NEW_TEXT_ARGUMENT)
    return { textArgument: { argumentId: newId(), create: name } };
  if (choice === currentTextArgumentChoice(object)) return {};
  return {
    textArgument: isTextArgumentChoice(choice)
      ? { argumentId: choice.slice(PREFIX.length) }
      : null,
  };
}

/** 新しい宣言の名前の初めの値。今の文言の 1 行目で、重なるときは番号を付ける。 */
export function suggestTextArgumentName(
  taken: readonly string[],
  text: string,
): string {
  const base =
    [
      ...normalizeTextNewlines(text)
        .split("\n")[0]
        .replace(/\p{Cc}/gu, " ")
        .trim(),
    ]
      .slice(0, 40)
      .join("")
      .trim() || "文言";
  if (!taken.includes(base)) return base;
  for (let number = 2; ; number++) {
    const suffix = ` ${number}`;
    const name =
      [...base]
        .slice(0, 40 - suffix.length)
        .join("")
        .trim() + suffix;
    if (!taken.includes(name)) return name;
  }
}

/** 宣言の一覧の、追加と名前の変更。 */
export function textArgumentFormCommand(
  input: {
    connected: boolean;
    targetKey: string | undefined;
    symbolId: string | undefined;
    argumentId: string | undefined;
    action: string | undefined;
    data: Pick<FormData, "get">;
  },
  context: {
    generation: number;
    definition: SymbolDefinition | undefined;
  },
): SymbolCommand {
  const { definition } = context;
  if (
    !input.connected ||
    !definition ||
    input.symbolId !== definition.id ||
    input.targetKey !== `${context.generation}:${definition.id}`
  )
    throw new Error("「配置ごとの文言」の編集対象が変わりました");
  const symbolId = definition.id;
  const name = String(input.data.get("argumentName") ?? "");
  if (input.action === "create")
    return { type: "add-text-argument", symbolId, argumentId: newId(), name };
  if (
    input.action !== "update" ||
    !definition.textArguments?.some(({ id }) => id === input.argumentId)
  )
    throw new Error("「配置ごとの文言」の宣言が見つかりません");
  return {
    type: "rename-text-argument",
    symbolId,
    argumentId: input.argumentId!,
    name,
  };
}
/** 追加できたときだけ空へ戻す。失敗したときは入力を残す。 */
export function acknowledgeTextArgumentForm(form: HTMLFormElement) {
  const input = form.querySelector<HTMLInputElement>(
    'input[name="argumentName"]',
  );
  if (!input) return;
  input.value =
    form.dataset.argumentAction === "create" ? "" : input.value.trim();
}

/** 配置のフォームに出す欄。使われていない宣言は、値が残っているときだけ出す。 */
export interface SymbolTextField {
  id: string;
  name: string;
  used: boolean;
  /** 値の無い配置に出る文言（重なり順で最初の文字のもの）。 */
  defaultText: string;
}
export function symbolTextFields(
  project: Project,
  object: ScreenObject,
): SymbolTextField[] {
  const { shape } = object;
  if (shape.type !== "symbol") return [];
  const definition = project.symbols.find(({ id }) => id === shape.symbolId);
  return (definition?.textArguments ?? []).flatMap(({ id, name }) => {
    const first = textArgumentUsages(definition!, id)[0]?.shape;
    if (!first && !(shape.textValues && Object.hasOwn(shape.textValues, id)))
      return [];
    const defaultText =
      first?.type === "text"
        ? first.text
        : first && isAreaShape(first)
          ? (first.label?.text ?? "")
          : "";
    return [{ id, name, used: !!first, defaultText }];
  });
}

/** 値の有無（`mode`）は、空の値と「値を入れない」を区別するために別の欄で持つ。 */
export function symbolTextFormValues(
  object: ScreenObject,
  fields: readonly SymbolTextField[],
): Record<string, string> {
  const values =
    object.shape.type === "symbol" ? object.shape.textValues : undefined;
  return Object.fromEntries(
    fields.flatMap(({ id }) => {
      const value =
        values && Object.hasOwn(values, id) ? values[id] : undefined;
      return [
        [`mode:${id}`, value ? "value" : "default"],
        [`text:${id}`, value?.text ?? ""],
        [
          `translation:${id}`,
          Object.values(value?.textTranslations ?? {})[0] ?? "",
        ],
      ];
    }),
  );
}

export function symbolTextCommand(
  input: {
    data: Pick<FormData, "get">;
    objectId: string | undefined;
    targetKey: string | undefined;
    symbolId: string | undefined;
  },
  context: {
    project: Project;
    generation: number;
    screenId: string;
    definition: boolean;
    selected: ScreenObject | undefined;
  },
): { type: "update"; screenId: string; objectId: string; patch: ObjectPatch } {
  const { selected } = context;
  if (
    !selected ||
    context.definition ||
    input.targetKey !== `${context.generation}:${context.screenId}` ||
    selected.id !== input.objectId ||
    selected.shape.type !== "symbol" ||
    selected.shape.symbolId !== input.symbolId
  )
    throw new Error(
      "配置ごとの文言の適用先が変更されています。選択し直してください。",
    );
  const fields = symbolTextFields(context.project, selected);
  const before = symbolTextFormValues(selected, fields);
  const textValues: NonNullable<ObjectPatch["textValues"]> = {};
  for (const { id, name } of fields) {
    const read = (key: string) => {
      const value = input.data.get(`${key}:${id}`);
      return typeof value === "string"
        ? normalizeTextNewlines(value)
        : undefined;
    };
    const [mode, text, translatedText] = [
      read("mode"),
      read("text"),
      read("translation"),
    ];
    if (mode === undefined || text === undefined) continue;
    if (
      mode === before[`mode:${id}`] &&
      text === before[`text:${id}`] &&
      (translatedText ?? "") === before[`translation:${id}`]
    )
      continue;
    if (mode !== "value") {
      if (translatedText?.trim())
        throw new Error(
          `「${name}」の訳を設定するには元の文言を入力してください`,
        );
      textValues[id] = null;
    } else
      textValues[id] = {
        text,
        ...(translatedText === undefined ? {} : { translatedText }),
      };
  }
  return {
    type: "update",
    screenId: context.screenId,
    objectId: selected.id,
    patch: { textValues },
  };
}
