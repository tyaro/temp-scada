import type { Project, Screen } from "./project";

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
  if (!/[^\s\u0085]/u.test(value)) {
    delete screen.nameTranslations;
    return;
  }
  const defaultLocale = project.localization?.defaultLocale ?? "ja";
  const other = defaultLocale === "ja" ? "en" : "ja";
  project.manifest.schemaVersion = project.manifest.minRuntimeVersion =
    "0.38.0";
  if (!project.localization?.locales.includes(other))
    project.localization = { defaultLocale, locales: [defaultLocale, other] };
  screen.nameTranslations = { [other]: value };
}
