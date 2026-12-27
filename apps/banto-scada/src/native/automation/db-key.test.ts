import { describe, expect, it } from "vitest";
import {
  dbKeyErrorText,
  dbKeyPort,
  dbKeyRegisteredText,
  dbKeyStatusText,
} from "./db-key";

const registered = { endpoint: "http://127.0.0.1:8722", hubId: "hub-1" };

describe("DB 操作専用キー", () => {
  it("host の命令を呼ぶ", async () => {
    const calls: unknown[] = [];
    const port = dbKeyPort(async (command, args) => {
      calls.push([command, args]);
    });
    await port.read();
    await port.register("bdb_x");
    await port.remove();
    expect(calls).toEqual([
      ["server_db_key", undefined],
      ["server_db_key_register", { secret: "bdb_x" }],
      ["server_db_key_delete", undefined],
    ]);
  });

  it("使えるか・別の Hub の鍵かを分けて言う", () => {
    const texts = [
      { registered: null, hubId: "hub-1", usable: false },
      { registered, hubId: "hub-1", usable: true },
      { registered, hubId: "hub-2", usable: false },
      { registered, hubId: null, usable: false },
    ].map(dbKeyStatusText);
    expect(new Set(texts).size).toBe(4);
    expect(texts[2]).toContain("今の Hub のものではありません");
  });

  it("使える DB Command が無ければ、許可を付けるよう言う", () => {
    expect(dbKeyRegisteredText(["batch_log"])).toContain("batch_log");
    expect(dbKeyRegisteredText([])).toContain("許可");
  });

  it("断られた理由を文にする", () => {
    expect(dbKeyErrorText("db_hub_not_local")).toContain("同じ PC");
    expect(dbKeyErrorText("forbidden")).toContain("管理者だけ");
    expect(
      dbKeyErrorText({ code: "db_key_refused" }, "前の鍵は残ります。"),
    ).toMatch(/受け付けません.*前の鍵は残ります。$/);
    expect(
      dbKeyErrorText("db_key_changed", "前の鍵は残ります。"),
    ).not.toContain("残ります");
    expect(dbKeyErrorText("something")).toContain("something");
  });
});
