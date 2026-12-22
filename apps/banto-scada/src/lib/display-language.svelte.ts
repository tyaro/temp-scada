import type { UiSettingsProvider } from "@banto/admin-core";
import { createUiPreference, type UiPreference } from "./banto/ui-preference";
import {
  appLanguage,
  isDisplayLocale,
  type DisplayLocale,
} from "./localization.svelte";
import * as m from "./paraglide/messages.js";

/**
 * Whose setting the operator's language is (project-localization §4): the
 * logged-in person's own choice, else this terminal's default, else Japanese.
 */

/** The desktop has one profile per PC account, so its scope is fixed. */
export const DESKTOP_TERMINAL = "desktop";
const KEY = "scada.terminal.locale";

/** The language store of ONE verified person. The host binds every call to
 * that login, so a call that outlives it is refused, not given to the next. */
export interface PersonalLanguage {
  /** `null`: the person follows the terminal. */
  load(): Promise<DisplayLocale | null>;
  save(locale: DisplayLocale | null): Promise<void>;
}

/** What the language switch changes now, for the operator bar. */
export const languageTarget = $state({
  /** A person is logged in and the own setting was read. */
  available: false,
  personal: false,
});

interface Person {
  store: PersonalLanguage;
  /** `undefined` until read, or when it could not be read. */
  value: DisplayLocale | null | undefined;
  unsaved: boolean;
  sending: boolean;
  warn: (message: string) => void;
}

let terminal: UiPreference<DisplayLocale> | undefined;
let person: Person | undefined;
const text = () => ({ locale: appLanguage.locale });

function apply(): void {
  const own = person?.value;
  languageTarget.available = own !== undefined;
  languageTarget.personal = !!own;
  if (own) appLanguage.locale = own;
  else if (terminal) appLanguage.locale = terminal.current;
}

/**
 * Restores the default language of this terminal and makes
 * {@link chooseLocale} save to it. `id` is the registered id of a browser
 * terminal: a value saved under another registration of the same browser is
 * not used, and the next save replaces it. Answers whether this terminal is
 * still the one in use after the read.
 */
export async function useTerminalLocale(
  provider: UiSettingsProvider,
  id: string,
  warn: (message: string) => void,
): Promise<boolean> {
  const preference = createUiPreference<DisplayLocale>({
    provider,
    key: KEY,
    parse(raw) {
      try {
        const saved: unknown = JSON.parse(raw);
        if (typeof saved !== "object" || saved === null) return undefined;
        const { terminal: owner, locale: value } = saved as Record<
          string,
          unknown
        >;
        return owner === id && isDisplayLocale(value) ? value : undefined;
      } catch {
        return undefined;
      }
    },
    serialize: (value) => JSON.stringify({ terminal: id, locale: value }),
    fallback: () => "ja",
    warn: (message) => {
      if (terminal === preference) warn(message);
    },
    // Read when shown, so the text follows the language on screen.
    get saveFailed() {
      return m.language_save_failed({}, text());
    },
    get loadFailed() {
      return m.language_load_failed({}, text());
    },
  });
  terminal = preference;
  await preference.load();
  if (terminal !== preference) return false;
  apply();
  return true;
}

/**
 * The logged-in person changed (`undefined`: nobody). The previous person's
 * language, unsent saves and late answers are dropped at once.
 */
export async function usePersonalLanguage(
  store: PersonalLanguage | undefined,
  warn: (message: string) => void,
): Promise<void> {
  const next: Person | undefined = store && {
    store,
    value: undefined,
    unsaved: false,
    sending: false,
    warn,
  };
  person = next;
  apply();
  if (!next) return;
  try {
    const value = await next.store.load();
    if (person !== next) return;
    next.value = value;
    apply();
  } catch {
    // Unread: the terminal's default stays, and nothing overwrites the value.
    if (person === next) warn(m.language_personal_load_failed({}, text()));
  }
}

/** Forgets the terminal and the person: the next choice stays in this page
 * (an embedded diagram). */
export function releaseLanguage(): void {
  terminal = undefined;
  person = undefined;
  apply();
}

/** One save at a time, the latest value last. */
async function savePerson(owner: Person): Promise<void> {
  owner.unsaved = true;
  if (owner.sending) return;
  owner.sending = true;
  while (owner.unsaved && person === owner) {
    owner.unsaved = false;
    try {
      await owner.store.save(owner.value ?? null);
    } catch {
      if (person === owner && !owner.unsaved)
        owner.warn(m.language_save_failed({}, text()));
    }
  }
  owner.sending = false;
}

/** The operator changed the language: shown at once, then saved to the
 * person's setting when it is the target, else to the terminal's. */
export function chooseLocale(locale: DisplayLocale): void {
  appLanguage.locale = locale;
  if (person?.value) {
    person.value = locale;
    void savePerson(person);
  } else void terminal?.update(locale);
}

/** Personal: keep the language on screen as the person's own. Otherwise
 * remove it and follow the terminal again. */
export function chooseLanguageTarget(personal: boolean): void {
  if (person?.value === undefined || !!person.value === personal) return;
  person.value = personal ? appLanguage.locale : null;
  apply();
  void savePerson(person);
}
