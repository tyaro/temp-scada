import { getContext, setContext } from "svelte";
import type { ProjectLocale, ProjectTranslations } from "../project";

type ShapeLanguage = (translations?: ProjectTranslations) => ProjectLocale;
const key = Symbol("operator shape language");

const displayKey = Symbol("operator display locale");

/** 運転表示の言語。Project の外の文（警報の名前など）を選ぶ部品が読む。 */
export function provideDisplayLocale(resolve: () => ProjectLocale) {
  setContext(displayKey, resolve);
}

/** 運転表示の外（編集の画面など）では undefined。 */
export function getDisplayLocale() {
  return getContext<(() => ProjectLocale) | undefined>(displayKey);
}

export function provideShapeLanguage(resolve: ShapeLanguage) {
  setContext(key, resolve);
}

export function getShapeLanguage() {
  return getContext<ShapeLanguage | undefined>(key);
}
