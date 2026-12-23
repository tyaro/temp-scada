import { expect, test } from "vitest";
import en from "../../messages/en.json";
import ja from "../../messages/ja.json";
import * as m from "./paraglide/messages.js";
import { isDisplayLocale } from "./localization.svelte";

test("Japanese is the message fallback and English can be selected explicitly", () => {
  expect(m.operator_title()).toBe("運転表示");
  expect(m.operator_title({}, { locale: "en" })).toBe("Operator view");
  expect(m.ui_overlay_close({}, { locale: "ja" })).toBe("閉じる");
  expect(m.ui_overlay_close({}, { locale: "en" })).toBe("Close");
  expect(isDisplayLocale("ja")).toBe(true);
  expect(isDisplayLocale("en")).toBe(true);
  expect(isDisplayLocale("fr")).toBe(false);
});

test("English popup search names begin with their visible labels", () => {
  const en = { locale: "en" } as const;
  for (const [label, name] of [
    [m.popup_screen_search({}, en), m.popup_screen_search_label({}, en)],
    [m.popup_equipment_search({}, en), m.popup_equipment_search_label({}, en)],
  ]) {
    expect(name.startsWith(label)).toBe(true);
  }
});

test("both languages have the same messages with the same inputs", () => {
  const inputs = (text: string) =>
    [...text.matchAll(/\{(\w+)\}/g)].map((found) => found[1]).sort();
  expect(Object.keys(en)).toEqual(Object.keys(ja));
  for (const [key, text] of Object.entries(en)) {
    if (key === "$schema") continue;
    expect(text, key).not.toMatch(/[ぁ-んァ-ヶ一-龠]/);
    // English leaves the reason, which exists in Japanese only, to the window.
    if (/^(tags|auto)_unknown_title$/.test(key)) continue;
    expect(inputs(text), key).toEqual(inputs(ja[key as keyof typeof ja]));
  }
});
