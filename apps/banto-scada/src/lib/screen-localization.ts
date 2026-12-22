import type { EquipmentSlot, SlotStateDisplay } from "./equipment";
import type { Project, Screen, ProjectTranslations } from "./project";

export function screenDisplayName(
  screen: Screen,
  defaultLocale: "ja" | "en",
  locale: "ja" | "en",
) {
  const translation = screen.nameTranslations?.[locale];
  return translation
    ? { label: translation, lang: locale }
    : { label: screen.name, lang: defaultLocale };
}

/** Store only the non-default name. The form treats a whitespace-only entry as clearing the translation. */
export function setScreenTranslation(
  project: Project,
  screen: Screen,
  value: string,
) {
  const translation = projectTranslation(project, value);
  if (translation) screen.nameTranslations = translation;
  else delete screen.nameTranslations;
}

export function projectTranslation(
  project: Project,
  value: string,
): ProjectTranslations | undefined {
  if (!/[^\s\u0085]/u.test(value)) {
    return;
  }
  const other = enableProjectTranslation(project);
  return { [other]: value };
}

export function displayRows(
  display?: SlotStateDisplay | EquipmentSlot["boolDisplay"],
) {
  if (!display) return [];
  return "rows" in display
    ? [...display.rows, display.otherwise]
    : [display.true, display.false];
}

export function registerStateTranslations(
  project: Project,
  display?: SlotStateDisplay | EquipmentSlot["boolDisplay"],
) {
  if (
    displayRows(display).some(
      (row) => row.textTranslations && Object.keys(row.textTranslations).length,
    )
  )
    enableProjectTranslation(project);
}

/** 訳を保存できる版と言語の一覧にする。返すのは既定でない側の言語。 */
export function enableProjectTranslation(project: Project) {
  const defaultLocale = project.localization?.defaultLocale ?? "ja";
  const other = defaultLocale === "ja" ? "en" : "ja";
  project.manifest.schemaVersion = project.manifest.minRuntimeVersion =
    "0.38.0";
  if (!project.localization?.locales.includes(other))
    project.localization = { defaultLocale, locales: [defaultLocale, other] };
  return other;
}
