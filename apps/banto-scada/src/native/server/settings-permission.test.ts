import { describe, expect, it } from "vitest";
import { alarmSettingErrorText } from "./alarm-server-setting";
import { pairingErrorText } from "./pairing-approval";
import {
  browserCaErrorText,
  lanErrorText,
  operationErrorText,
  revokeOutcomeUnknown,
} from "./server-status";
import {
  serverSettingsRefusedText,
  watchRefusals,
} from "./settings-permission";

const REASONS = [
  "unauthorized",
  "forbidden",
  "auth_unavailable",
  "auth_failed",
  "auth_phase_unavailable",
  "auth_changed",
];

describe("server の設定の権限", () => {
  it("断られた理由は、どの操作でも「変更していません」と出す", () => {
    for (const reason of REASONS) {
      const text = serverSettingsRefusedText(reason);
      expect(text).toContain("変更していません");
      expect(lanErrorText("set", reason)).toBe(text);
      expect(browserCaErrorText("regenerate", reason)).toBe(text);
      expect(pairingErrorText("approve", reason)).toBe(text);
      expect(operationErrorText("revoke", reason)).toBe(text);
      expect(alarmSettingErrorText(reason)).toBe(text);
      // 失効は始まっていないので、一覧で確かめ直さない。
      expect(revokeOutcomeUnknown(reason)).toBe(false);
    }
  });

  it("server 自身の誤りは権限の理由にしない", () => {
    expect(serverSettingsRefusedText({ code: "auth_unavailable" })).toBeNull();
    expect(serverSettingsRefusedText("editorOnly")).toBeNull();
    expect(serverSettingsRefusedText(undefined)).toBeNull();
  });

  it("権限で断られたときだけ、ログインの状態の読み直しを頼む", async () => {
    let asked = 0;
    const failing = (error: unknown) =>
      watchRefusals(
        async () => {
          throw error;
        },
        () => (asked += 1),
      );
    await expect(failing("forbidden")("x")).rejects.toBe("forbidden");
    expect(asked).toBe(1);
    const other = { code: "storage_failed", message: "" };
    await expect(failing(other)("x")).rejects.toBe(other);
    expect(asked).toBe(1);
  });
});
