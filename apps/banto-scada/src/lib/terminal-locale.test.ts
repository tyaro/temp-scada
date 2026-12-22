import { beforeEach, expect, test, vi } from "vitest";
import type { UiSettingsProvider } from "@banto/admin-core";
import { appLanguage } from "./localization.svelte";
import {
  chooseLocale,
  releaseTerminalLocale,
  useTerminalLocale,
} from "./terminal-locale";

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
  releaseTerminalLocale();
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
  releaseTerminalLocale();
  chooseLocale("en");
  await settle();
  expect(appLanguage.locale).toBe("en");
  expect(provider.set).not.toHaveBeenCalled();
});
