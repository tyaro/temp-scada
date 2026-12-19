export type DisplayLocale = "ja" | "en";

export function isDisplayLocale(value: string): value is DisplayLocale {
  return value === "ja" || value === "en";
}

// Session language; persistence and user preference resolution follow in L4.
export const appLanguage = $state({ locale: "ja" as DisplayLocale });
