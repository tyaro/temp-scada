import type { PersonalLanguage } from "../../lib/display-language.svelte";
import { isDisplayLocale } from "../../lib/localization.svelte";
import type { Invoke } from "../auth/client";

/**
 * The desktop's store of one person's own language (#607 L4b-2). `operator`
 * is the person the window shows (`auth_resolve`'s `operatorKey`) and
 * `generation` that login (`loginGeneration`); the host refuses both once
 * another login is current, the same person's included.
 */
export function nativePersonalLanguage(
  invoke: Invoke,
  operator: string,
  generation: number,
): PersonalLanguage {
  return {
    async load() {
      const value = await invoke("personal_language_get", {
        operator,
        generation,
      });
      return isDisplayLocale(value) ? value : null;
    },
    async save(locale) {
      await invoke("personal_language_set", { operator, generation, locale });
    },
  };
}
