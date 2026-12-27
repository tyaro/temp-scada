import { describe, expect, it } from "vitest";
import {
  batchTry,
  groupProblemText,
  notTriedText,
  readFailedText,
  trialValueText,
  tryErrorText,
} from "./batch-trial";

describe("バッチ記録の確かめ", () => {
  it("見せたファイルの処理を 1 つ確かめる", async () => {
    const calls: unknown[] = [];
    await batchTry(async (command, args) => {
      calls.push([command, args]);
    })(7, "digest", "id");
    expect(calls).toEqual([
      [
        "server_automation_batch_try",
        { fileId: 7, projectDigest: "digest", automationId: "id" },
      ],
    ]);
  });

  it("理由を文にし、知らない理由はそのまま添える", () => {
    expect(groupProblemText("read_not_one_request")).toContain("1 回の要求");
    expect(groupProblemText("other")).toContain("other");
    expect(readFailedText("hub_settings_changed")).toContain("設定が変わり");
    expect(readFailedText("other")).toContain("other");
    expect(
      notTriedText({ kind: "refused", reason: "projectChanged" }),
    ).toContain("読み直す");
    expect(notTriedText({ kind: "refused", reason: "notRead" })).toContain(
      "保存先",
    );
    const types = { kind: "types", message: "T が無い", hubId: "h" } as const;
    expect(notTriedText({ kind: "rejected", error: types })).toContain(
      "T が無い",
    );
    expect(tryErrorText("forbidden")).toContain("管理者だけ");
    expect(tryErrorText({ code: "not_embedded" })).toContain("この端末");
    expect(tryErrorText({ code: "other" })).toContain("other");
  });

  it("読めない値と、0・空の文字列を分ける", () => {
    expect(
      [undefined, 0, false, true, "", 1.5].map((value) =>
        trialValueText(value),
      ),
    ).toEqual(["読めていません", "0", "OFF（0）", "ON（1）", "「」", "1.5"]);
  });
});
