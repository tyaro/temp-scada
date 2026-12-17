import { describe, expect, it } from "vitest";
import { alarmSettingErrorText } from "./alarm-server-setting";
import { pairingErrorText } from "./pairing-approval";
import { requestErrorText } from "./pairing-request";
import {
  browserCaErrorText,
  lanErrorText,
  operationErrorText,
  revokeOutcomeUnknown,
  settingErrorText,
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
  "recovery_server_answers",
  "recovery_unclear",
  "recovery_not_shared",
  "recovery_credentials",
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
      expect(settingErrorText(reason)).toBe(text);
      expect(requestErrorText(reason)).toBe(text);
      // 失効は始まっていないので、一覧で確かめ直さない。
      expect(revokeOutcomeUnknown(reason)).toBe(false);
    }
  });

  it("途中で権限を失った登録は、失効する端末を出す", () => {
    expect(
      requestErrorText({
        code: "pairing_not_permitted",
        terminalId: "0190a0b0-0000-7000-8000-0000000012ef",
      }),
    ).toContain("server で端末 000012ef を失効");
  });

  it("途中で元の接続が戻った登録は、失効する端末とふつうのログインを案内する", () => {
    const text = requestErrorText({
      code: "pairing_not_permitted",
      message: "recovery_server_answers",
      terminalId: "0190a0b0-0000-7000-8000-0000000012ef",
    });
    expect(text).toContain("元の接続が戻った");
    expect(text).toContain("server で端末 000012ef を失効");
    expect(text).toContain("管理者でログイン");
    expect(text).not.toContain("申し込み直して");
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
