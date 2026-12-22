import type { PersonalLanguage } from "../../lib/display-language.svelte";
import { isDisplayLocale } from "../../lib/localization.svelte";
import type { Invoke } from "../auth/client";

/**
 * The desktop's store of one person's own language (#607 L4b-2). `operator`
 * is the person the window shows (`auth_resolve`'s `operatorKey`); the host
 * refuses it once another login is current.
 */
export function nativePersonalLanguage(
  invoke: Invoke,
  operator: string,
): PersonalLanguage {
  return {
    async load() {
      const value = await invoke("personal_language_get", { operator });
      return isDisplayLocale(value) ? value : null;
    },
    async save(locale) {
      await invoke("personal_language_set", { operator, locale });
    },
  };
}
