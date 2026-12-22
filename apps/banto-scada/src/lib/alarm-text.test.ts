import { describe, expect, it } from "vitest";
import type { AlarmSnapshot } from "./alarm-mirror";
import { alarmTextOf, type AlarmTexts } from "./alarm-text";

const applied = (texts?: AlarmTexts): AlarmSnapshot["applied"] => ({
  projectId: "p",
  projectRevision: 1,
  appliedAtMs: 1,
  displays: {
    a: { name: "炉", message: "高温", severity: "high", limitLabel: null },
    silent: { name: "弁", message: "", severity: "low", limitLabel: null },
  },
  ...(texts ? { texts } : {}),
});

describe("alarmTextOf", () => {
  const texts: AlarmTexts = {
    a: { en: { name: "Furnace", message: "Too hot" } },
    silent: { en: { message: "Valve" } },
  };

  it("takes the translation of the language shown, with that language", () => {
    expect(alarmTextOf(applied(texts), "a", "en")).toEqual({
      name: "Furnace",
      message: "Too hot",
      nameLang: "en",
      messageLang: "en",
    });
  });

  it("shows the originals in another language, without one, and without a set", () => {
    const original = { name: "炉", message: "高温" };
    expect(alarmTextOf(applied(texts), "a", "ja")).toEqual(original);
    expect(alarmTextOf(applied(texts), "a", null)).toEqual(original);
    expect(alarmTextOf(applied(), "a", "en")).toEqual(original);
  });

  it("falls back for each text of its own", () => {
    expect(
      alarmTextOf(applied({ a: { en: { name: "Furnace" } } }), "a", "en"),
    ).toEqual({ name: "Furnace", message: "高温", nameLang: "en" });
  });

  it("keeps a message empty where the original is empty", () => {
    expect(alarmTextOf(applied(texts), "silent", "en")).toEqual({
      name: "弁",
      message: "",
    });
  });

  it("shows the id of an alarm it does not know", () => {
    const unknown = { name: "toString", message: "" };
    expect(alarmTextOf(applied(texts), "toString", "en")).toEqual(unknown);
    expect(alarmTextOf(null, "toString", "en")).toEqual(unknown);
  });
});
