import { expect, test } from "vitest";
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
