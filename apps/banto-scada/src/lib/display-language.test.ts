import { beforeEach, expect, test, vi } from "vitest";
import type { UiSettingsProvider } from "@banto/admin-core";
import { appLanguage } from "./localization.svelte";
import {
  chooseLanguageTarget,
  chooseLocale,
  languageTarget,
  releaseLanguage,
  usePersonalLanguage,
  useTerminalLocale,
  type PersonalLanguage,
} from "./display-language.svelte";

function memory(initial?: string) {
  const state = { value: initial ?? null, fail: false };
  const provider = {
    get: vi.fn(async () => {
      if (state.fail) throw new Error("read");
      return { value: state.value, revision: "r" };
    }),
    set: vi.fn(async (_key: string, value: string) => {
      if (state.fail) throw new Error("write");
      state.value = value;
      return { revision: "r" };
    }),
  } as unknown as UiSettingsProvider;
  return { state, provider };
}
const settle = () => new Promise((resolve) => setTimeout(resolve));

beforeEach(() => {
  releaseLanguage();
  appLanguage.locale = "ja";
});

test("a choice is saved for the terminal and restored on the next start", async () => {
  const { state, provider } = memory();
  const warn = vi.fn();
  await useTerminalLocale(provider, "t1", warn);
  expect(appLanguage.locale).toBe("ja");
  chooseLocale("en");
  await settle();
  expect(JSON.parse(state.value!)).toEqual({ terminal: "t1", locale: "en" });

  appLanguage.locale = "ja";
  await useTerminalLocale(provider, "t1", warn);
  expect(appLanguage.locale).toBe("en");
  expect(warn).not.toHaveBeenCalled();
});

test("another registration of the same browser starts from the default", async () => {
  const { state, provider } = memory('{"terminal":"t1","locale":"en"}');
  appLanguage.locale = "en";
  await useTerminalLocale(provider, "t2", vi.fn());
  expect(appLanguage.locale).toBe("ja");
  chooseLocale("en");
  await settle();
  expect(JSON.parse(state.value!)).toEqual({ terminal: "t2", locale: "en" });
});

test.each(["", "en", "null", '{"terminal":"t1","locale":"fr"}'])(
  "a broken saved value %j falls back to Japanese without a notice",
  async (raw) => {
    const warn = vi.fn();
    await useTerminalLocale(memory(raw).provider, "t1", warn);
    expect(appLanguage.locale).toBe("ja");
    expect(warn).not.toHaveBeenCalled();
  },
);

test("a failed read or save is told in the language on screen and keeps it", async () => {
  const { state, provider } = memory();
  const warn = vi.fn();
  state.fail = true;
  await useTerminalLocale(provider, "t1", warn);
  expect(warn).toHaveBeenCalledTimes(1);
  expect(warn.mock.calls[0][0]).toContain("表示言語");
  chooseLocale("en");
  await settle();
  expect(appLanguage.locale).toBe("en");
  expect(warn.mock.calls[1][0]).toContain("display language");
});

test("a read that ends after the terminal changed is dropped", async () => {
  let answer!: (value: unknown) => void;
  const slow = {
    get: () => new Promise((resolve) => (answer = resolve)),
  } as unknown as UiSettingsProvider;
  const old = useTerminalLocale(slow, "t1", vi.fn());
  await settle();
  await useTerminalLocale(memory().provider, "t2", vi.fn());
  answer({ value: '{"terminal":"t1","locale":"en"}', revision: "r" });
  await old;
  expect(appLanguage.locale).toBe("ja");
});

test("a released terminal saves nothing", async () => {
  const { provider } = memory();
  await useTerminalLocale(provider, "t1", vi.fn());
  releaseLanguage();
  chooseLocale("en");
  await settle();
  expect(appLanguage.locale).toBe("en");
  expect(provider.set).not.toHaveBeenCalled();
});

function personal(value: "ja" | "en" | null = null) {
  const state = { value, fail: false };
  const store: PersonalLanguage = {
    load: vi.fn(async () => {
      if (state.fail) throw new Error("read");
      return state.value;
    }),
    save: vi.fn(async (locale) => {
      if (state.fail) throw new Error("write");
      state.value = locale;
    }),
  };
  return { state, store };
}

test("the person's own language wins, and logging out returns to the terminal's", async () => {
  const { state } = await terminalIn("ja");
  await usePersonalLanguage(personal("en").store, vi.fn());
  expect(appLanguage.locale).toBe("en");
  expect(languageTarget).toEqual({ available: true, personal: true });
  await usePersonalLanguage(undefined, vi.fn());
  expect(appLanguage.locale).toBe("ja");
  expect(languageTarget).toEqual({ available: false, personal: false });
  expect(JSON.parse(state.value!).locale).toBe("ja");
});

async function terminalIn(locale: "ja" | "en") {
  const store = memory(JSON.stringify({ terminal: "t1", locale }));
  await useTerminalLocale(store.provider, "t1", vi.fn());
  return store;
}

test("a choice goes to the shown target only", async () => {
  const { state: saved } = await terminalIn("ja");
  const { state, store } = personal();
  await usePersonalLanguage(store, vi.fn());
  expect(languageTarget).toEqual({ available: true, personal: false });
  chooseLocale("en");
  await settle();
  expect(JSON.parse(saved.value!).locale).toBe("en");
  expect(state.value).toBeNull();

  chooseLanguageTarget(true);
  await settle();
  expect(state.value).toBe("en");
  chooseLocale("ja");
  await settle();
  expect(state.value).toBe("ja");
  expect(JSON.parse(saved.value!).locale).toBe("en");

  chooseLanguageTarget(false);
  expect(appLanguage.locale).toBe("en");
  await settle();
  expect(state.value).toBeNull();
});

test("an unreadable personal setting keeps the terminal's and is not overwritten", async () => {
  await terminalIn("ja");
  const { state, store } = personal("en");
  state.fail = true;
  const warn = vi.fn();
  await usePersonalLanguage(store, warn);
  expect(appLanguage.locale).toBe("ja");
  expect(languageTarget.available).toBe(false);
  expect(warn).toHaveBeenCalledTimes(1);
  chooseLanguageTarget(true);
  chooseLocale("en");
  await settle();
  expect(store.save).not.toHaveBeenCalled();
});

test("a failed personal save is told and keeps the language on screen", async () => {
  await terminalIn("ja");
  const { state, store } = personal("ja");
  const warn = vi.fn();
  await usePersonalLanguage(store, warn);
  state.fail = true;
  chooseLocale("en");
  await settle();
  expect(appLanguage.locale).toBe("en");
  expect(warn).toHaveBeenCalledTimes(1);
});

test("the previous person's late answer and unsent save do not reach the next", async () => {
  await terminalIn("ja");
  let answer!: (value: "en") => void;
  const late: PersonalLanguage = {
    load: () => new Promise((resolve) => (answer = resolve)),
    save: vi.fn(),
  };
  const reading = usePersonalLanguage(late, vi.fn());
  await usePersonalLanguage(personal().store, vi.fn());
  answer("en");
  await reading;
  expect(appLanguage.locale).toBe("ja");
  expect(languageTarget.personal).toBe(false);

  let finish!: () => void;
  const first = personal("ja");
  const save = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
  await usePersonalLanguage({ ...first.store, save }, vi.fn());
  chooseLocale("en");
  chooseLocale("ja");
  const second = personal("en");
  await usePersonalLanguage(second.store, vi.fn());
  finish();
  await settle();
  expect(save).toHaveBeenCalledTimes(1);
  expect(second.store.save).not.toHaveBeenCalled();
  expect(appLanguage.locale).toBe("en");
});

test("fast choices are saved in order with the latest last", async () => {
  await terminalIn("ja");
  const { state, store } = personal("ja");
  await usePersonalLanguage(store, vi.fn());
  for (const locale of ["en", "ja", "en"] as const) chooseLocale(locale);
  await settle();
  expect(state.value).toBe("en");
  expect(store.save).toHaveBeenCalledTimes(2);
});
