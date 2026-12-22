import { beforeEach, expect, test, vi } from "vitest";
import type { UiSettingsProvider } from "@banto/admin-core";
import { appLanguage } from "./localization.svelte";
import {
  chooseLocale,
  releaseTerminalLocale,
  useTerminalLocale,
} from "./terminal-locale";

const KEY = "scada.terminal.locale.";
function memory(initial?: Record<string, string>) {
  const saved = new Map(Object.entries(initial ?? {}));
  const state = { saved, fail: false };
  const provider = {
    get: vi.fn(async (key: string) => {
      if (state.fail) throw new Error("read");
      return { value: saved.get(key) ?? null, revision: "r" };
    }),
    set: vi.fn(async (key: string, value: string) => {
      if (state.fail) throw new Error("write");
      saved.set(key, value);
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
  expect(state.saved.get(KEY + "t1")).toBe("en");

  appLanguage.locale = "ja";
  await useTerminalLocale(provider, "t1", warn);
  expect(appLanguage.locale).toBe("en");
  expect(warn).not.toHaveBeenCalled();
});

test("another registration of the same browser starts from the default", async () => {
  const { state, provider } = memory({ [KEY + "t1"]: "en" });
  appLanguage.locale = "en";
  await useTerminalLocale(provider, "t2", vi.fn());
  expect(appLanguage.locale).toBe("ja");
  chooseLocale("en");
  await settle();
  expect(state.saved.get(KEY + "t2")).toBe("en");
});

test.each(["", "fr", "null", "{}"])(
  "a broken saved value %j falls back to Japanese without a notice",
  async (raw) => {
    const warn = vi.fn();
    await useTerminalLocale(memory({ [KEY + "t1"]: raw }).provider, "t1", warn);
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
  answer({ value: "en", revision: "r" });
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

test("a late save of the earlier registration does not replace the new one's", async () => {
  const { state, provider } = memory();
  const write = provider.set;
  let release!: () => void;
  const held = new Promise<void>((resolve) => (release = resolve));
  let first = true;
  provider.set = async (key, value) => {
    if (first) {
      first = false;
      await held;
    }
    return write(key, value);
  };
  await useTerminalLocale(provider, "t1", vi.fn());
  chooseLocale("en");
  chooseLocale("ja");
  await useTerminalLocale(provider, "t2", vi.fn());
  chooseLocale("en");
  await settle();
  expect(state.saved.get(KEY + "t2")).toBe("en");
  // The two saves t1 still had, the held one and the one waiting behind it.
  release();
  await settle();
  expect(state.saved.get(KEY + "t1")).toBe("ja");

  releaseTerminalLocale();
  appLanguage.locale = "ja";
  await useTerminalLocale(provider, "t2", vi.fn());
  expect(appLanguage.locale).toBe("en");
});
