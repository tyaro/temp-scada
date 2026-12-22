export type DisplayLocale = "ja" | "en";
export function isDisplayLocale(value: unknown): value is DisplayLocale {
  return value === "ja" || value === "en";
}
/**
 * The language the operator screens draw in. It changes the display only.
 * `terminal-locale.ts` restores and saves the terminal's own choice; an
 * embedded diagram takes the language of its host page and saves nothing.
 */
export const appLanguage = $state({ locale: "ja" as DisplayLocale });
