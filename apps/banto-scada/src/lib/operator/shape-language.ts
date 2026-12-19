import { getContext, setContext } from "svelte";
import type { ProjectLocale, ProjectTranslations } from "../project";

type ShapeLanguage = (translations?: ProjectTranslations) => ProjectLocale;
const key = Symbol("operator shape language");

export function provideShapeLanguage(resolve: ShapeLanguage) {
  setContext(key, resolve);
}

export function getShapeLanguage() {
  return getContext<ShapeLanguage | undefined>(key);
}
