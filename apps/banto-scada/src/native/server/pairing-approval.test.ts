import { describe, expect, it, vi } from "vitest";
import {
  canApprove,
  canRefuse,
  pairingErrorText,
  pairingNumberShown,
  pairingStateText,
  pairingsWaitingText,
  revocationText,
  secondsLeftAt,
  secondsLeftText,
  shownPairings,
  waitingCount,
  type PendingPairing,
} from "./pairing-approval";
import {
  createServerHost,
  createServerSettingsHost,
  type Invoke,
} from "./server-status";

const pairing = (over: Partial<PendingPairing> = {}): PendingPairing => ({
  pairingId: "0190a0b0-0000-7000-8000-0000000000p1",
  terminalName: "B 端末",
  peer: "192.0.2.10",
  number: "012345",
  state: "awaiting_approval",
  terminalConfirmed: false,
  secondsLeft: 120,
  nameRegistered: false,
  ...over,
});

describe("承認待ちの表示（段階 3 A3）", () => {
  it("番号は 3 桁ずつに分けて出し、前の 0 を残す", () => {
    expect(pairingNumberShown(pairing())).toBe("012 345");
  });

  it("明かし待ちは番号を出さず、承認できない", () => {
    const waiting = pairing({ state: "awaiting_reveal", number: "" });
    expect(pairingNumberShown(waiting)).toBeNull();
    expect(canApprove(waiting, 100)).toBe(false);
    expect(pairingStateText(waiting)).toContain("承認できません");
    // 状態が明かし待ちなら、番号の欄があっても出さない。
    expect(
      pairingNumberShown(pairing({ state: "awaiting_reveal" })),
    ).toBeNull();
  });

  it("残りの秒を読んだ時刻から数え、0 で時間切れにする", () => {
    const [p] = shownPairings([pairing({ secondsLeft: 65 })], 1_000);
    expect(secondsLeftAt(p, 1_000)).toBe(65);
    expect(secondsLeftAt(p, 1_999)).toBe(65);
    expect(secondsLeftAt(p, 6_000)).toBe(60);
    expect(secondsLeftAt(p, 500_000)).toBe(0);
    expect(secondsLeftText(65)).toBe("残り 1:05");
    expect(secondsLeftText(9)).toBe("残り 0:09");
    expect(secondsLeftText(0)).toBe("時間切れ");
  });

  it("時間切れ・承認済みでは承認を押せない。拒否は承認済みでも押せる", () => {
    expect(canApprove(pairing(), 1)).toBe(true);
    expect(canApprove(pairing(), 0)).toBe(false);
    expect(canApprove(pairing({ state: "approved" }), 50)).toBe(false);
    expect(canRefuse(pairing({ state: "approved" }), 50)).toBe(true);
    expect(canRefuse(pairing(), 0)).toBe(false);
  });

  it("状態の欄は端末の一致の有無を添える", () => {
    expect(pairingStateText(pairing())).toBe(
      "承認待ち（端末の一致の確認待ち）",
    );
    expect(
      pairingStateText(pairing({ state: "approved", terminalConfirmed: true })),
    ).toBe("承認済み（端末は一致を確認済み）");
  });

  it("上端の「承認待ち n 件」は承認待ちだけを数え、Runtime では Editor を案内する", () => {
    const list = [
      pairing(),
      pairing({ pairingId: "p2", state: "approved" }),
      pairing({ pairingId: "p3" }),
    ];
    expect(waitingCount(list)).toBe(2);
    expect(pairingsWaitingText(2, true)).toBe("承認待ち 2 件");
    expect(pairingsWaitingText(2, false)).toBe(
      "承認待ち 2 件（Editor で承認してください）",
    );
    expect(pairingsWaitingText(0, true)).toBeNull();
  });

  it("失効の答えの文は 3 通りで、照会できないときに未記録と断定しない（#527・#530 オーナー）", () => {
    expect(revocationText({ logged: true, settlesAtStart: false })).toBe(
      "失効しました。",
    );
    expect(revocationText({ logged: false, settlesAtStart: true })).toBe(
      "失効しました。監査記録は次の起動で照合します。",
    );
    expect(revocationText({ logged: false, settlesAtStart: false })).toBe(
      "失効しました。監査記録は確認できません。",
    );
  });

  it("誤りの文", () => {
    expect(pairingErrorText("approve", { code: "pairing_unknown" })).toContain(
      "この申し込みはもうありません",
    );
    expect(pairingErrorText("approve", { code: "pairing_expired" })).toContain(
      "時間切れ",
    );
    expect(pairingErrorText("approve", { code: "record_failed" })).toContain(
      "terminal-log.db",
    );
    expect(pairingErrorText("refuse", { code: "auth_unavailable" })).toContain(
      "運用のフェーズ",
    );
    expect(pairingErrorText("approve", "editorOnly")).toContain("Editor");
  });

  it("承認・拒否は画面の申し込みの pairingId を渡す", async () => {
    const invoke = vi.fn(async () => undefined) as unknown as Invoke;
    const settings = createServerSettingsHost(invoke);
    await settings.approvePairing("p1");
    await settings.refusePairing("p2");
    const host = createServerHost(invoke, async () => () => {});
    await host.pairings();
    expect((invoke as unknown as ReturnType<typeof vi.fn>).mock.calls).toEqual([
      ["server_pairing_approve", { pairingId: "p1" }],
      ["server_pairing_refuse", { pairingId: "p2" }],
      ["server_pairings"],
    ]);
  });
});
