import { getContext, setContext } from "svelte";
import {
  substituteTemplateText,
  templateRowLookup,
  type ScreenTemplate,
  type ScreenTemplateInstance,
} from "../screen-template";

// 入力欄の下に、表示中の行で置き換えた結果を出すための受け渡し（#536 T1c）。
// 欄は Inspector の深い所に散らばるので、App から context で渡す。

export interface TemplateRowContext {
  /** 編集中の画面のひな形。ひな形でない・Symbol 定義の編集中は undefined。 */
  readonly template: ScreenTemplate | undefined;
  /** 表示する行。「引数のまま」は undefined。 */
  readonly row: ScreenTemplateInstance | undefined;
  /** 欄の中身がイベントなしで入れ替わるときに変わる値（選択・Project の版）。 */
  readonly key: string;
}
const KEY = Symbol("template-row");
export const setTemplateRowContext = (value: TemplateRowContext) =>
  setContext(KEY, value);
export const getTemplateRowContext = () =>
  getContext<TemplateRowContext | undefined>(KEY);

/**
 * 欄の文字を行の値で置き換えた結果。`{`・`}` を含まない文字と、行を選んでいない
 * ときの正しい文字は `null`（出すものが無い）。書き間違いは行に関係なく示す。
 */
export function templateFieldResult(
  text: string,
  template: ScreenTemplate | undefined,
  row: ScreenTemplateInstance | undefined,
  locale?: string,
): { text: string } | { error: string } | null {
  if (!template || !/[{}]/u.test(text)) return null;
  const names = new Set(template.parameters.map(({ name }) => name));
  const lookup = row ? templateRowLookup(row) : () => "";
  try {
    const result = substituteTemplateText(
      text,
      (name) => (names.has(name) ? lookup(name, locale) : undefined),
      locale,
    );
    return row ? { text: result } : null;
  } catch (error) {
    return { error: (error as Error).message };
  }
}
