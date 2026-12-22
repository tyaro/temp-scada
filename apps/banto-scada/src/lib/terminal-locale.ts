import type { UiSettingsProvider } from "@banto/admin-core";
import { createUiPreference, type UiPreference } from "./banto/ui-preference";
import {
  appLanguage,
  isDisplayLocale,
  type DisplayLocale,
} from "./localization.svelte";
import * as m from "./paraglide/messages.js";

/** The desktop has one profile per PC account, so its scope is fixed. */
export const DESKTOP_TERMINAL = "desktop";
const KEY = "scada.terminal.locale.";

let active: UiPreference<DisplayLocale> | undefined;

/**
 * Restores the default language of this terminal (project-localization §4)
 * and makes {@link chooseLocale} save to it. `terminal` is the registered id
 * of a browser terminal. It is part of the key, so another registration of the
 * same browser neither reads this value nor loses its own to a late save.
 */
export async function useTerminalLocale(
  provider: UiSettingsProvider,
  terminal: string,
  warn: (message: string) => void,
): Promise<void> {
  const locale = () => ({ locale: appLanguage.locale });
  const preference = createUiPreference<DisplayLocale>({
    provider,
    key: KEY + terminal,
    parse: (raw) => (isDisplayLocale(raw) ? raw : undefined),
    serialize: (value) => value,
    fallback: () => "ja",
    warn: (message) => {
      if (active === preference) warn(message);
    },
    // Read when shown, so the text follows the language on screen.
    get saveFailed() {
      return m.language_save_failed({}, locale());
    },
    get loadFailed() {
      return m.language_load_failed({}, locale());
    },
  });
  active = preference;
  await preference.load();
  if (active === preference) appLanguage.locale = preference.current;
}

/** Stops saving: the next choice stays in this page (an embedded diagram). */
export function releaseTerminalLocale(): void {
  active = undefined;
}

/** The operator changed the language: shown at once, then saved if bound. */
export function chooseLocale(locale: DisplayLocale): void {
  appLanguage.locale = locale;
  void active?.update(locale);
}
