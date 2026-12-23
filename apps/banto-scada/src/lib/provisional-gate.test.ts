import { describe, expect, it, vi } from "vitest";
import type { AlarmSnapshot } from "./alarm-mirror";
import { alarmBannerView } from "./alarm-banner";
import { alarmStatusLabel } from "./alarm-list/alarm-status";
import {
  alarmSourceRevertRefusalText,
  alarmSourceSwitchRefusalText,
  createGateRecheck,
  deliveredGatePort,
  followProvisionalGate,
  GATE_TEXTS,
  gateReasonText,
  gateRecheckAnswerText,
  gateRecheckText,
  heldEngineStatusText,
  provisionalGatePort,
  provisionalGateView,
  type ProvisionalGatePort,
} from "./provisional-gate";
import type {
  ProvisionalGate,
  ProvisionalGateStatus,
} from "./server-alarm-feed";

const status = (
  gate: ProvisionalGate,
  reason: string | null = null,
  switchPending = false,
): ProvisionalGateStatus => ({ gate, reason, switchPending });

const REASONS = [
  "unchecked",
  "unknown_hub",
  "hub_mismatch",
  "engine_hub_unknown",
  "alarm_unreachable",
  "alarm_key_invalid",
  "alarm_certificate_mismatch",
  "server_stopped",
  "something_new",
  null,
];

const GATES: ProvisionalGate[] = [
  "notConfigured",
  "running",
  "alarmServerJudging",
  "pendingUnverified",
  "alarmServer",
];

describe("暫定 Engine の扱いの表示（#480 P6b-5b）", () => {
  it("確かめられないときは切替保留と理由を 2 段で出す", () => {
    expect(
      provisionalGateView(status("pendingUnverified", "unknown_hub")),
    ).toEqual({
      kind: "pending",
      heading: "切替保留・判定状態未確認",
      detail: "警報サーバーがこの Hub を知りません",
    });
    expect(provisionalGateView(status("pendingUnverified"))?.detail).toBe(
      "まだ警報サーバーに確かめていません",
    );
  });

  it("理由の符号ごとに日本語の文があり、知らない符号は符号のまま添える", () => {
    expect(gateReasonText("hub_mismatch")).toBe(
      "警報サーバーは別の設備（Hub）用です",
    );
    expect(gateReasonText("engine_hub_unknown")).toBe(
      "暫定 Engine の読む Hub を確かめられません",
    );
    expect(gateReasonText("alarm_unreachable")).toBe(
      "警報サーバーに届きません",
    );
    expect(gateReasonText("alarm_key_invalid")).toBe(
      "警報サーバーの読む鍵が無効です",
    );
    expect(gateReasonText("something_new")).toBe(
      "確かめられませんでした（something_new）",
    );
    expect(gateReasonText(null)).toBeNull();
  });

  it("警報サーバーが判定しているときは警報の元の切替へ案内する", () => {
    const view = provisionalGateView(status("alarmServerJudging"));
    expect(view?.kind).toBe("judging");
    expect(view?.heading).toBe("警報サーバーが判定しています");
    expect(view?.detail).toContain(
      "「警報の元」を「警報サーバー」に切り替えて",
    );
  });

  it("切替の保留（§7 ①〜③）も切替保留・判定状態未確認と出す", () => {
    const view = provisionalGateView(status("alarmServer", null, true));
    expect(view?.heading).toBe(GATE_TEXTS.ja.pending);
    expect(view?.detail).toContain("「確かめ直す」");
    expect(view?.detail).not.toContain("適用してください");
    // 監視先が別の Project のままのときに抜ける操作。
    expect(view?.detail).toContain("Editor 上端の「警報を適用」で切り替えて");
    // 影響と、似た名前のボタンとの違いも書く（#573 オーナー）。
    expect(view?.detail).toContain("「警報サーバーへ適用」とは別");
    expect(view?.detail).toContain("未確認の警報");
    expect(view?.detail).toContain("監視先と警報の記録が切り替わります");
    const peer = provisionalGateView(status("alarmServer", null, true), {
      shared: true,
    });
    expect(peer?.detail).toContain("サーバー端末で");
    expect(peer?.detail).not.toContain("確かめ直す");
    expect(peer?.detail).toContain("監視先の Project");
    expect(
      provisionalGateView(status("alarmServer", "alarm_unreachable", true))
        ?.detail,
    ).toBe("警報サーバーに届きません");
  });

  it("動かしている・設定が無い・切替が済んだときは何も出さない", () => {
    expect(provisionalGateView(status("running"))).toBeNull();
    expect(provisionalGateView(status("notConfigured"))).toBeNull();
    expect(provisionalGateView(status("alarmServer"))).toBeNull();
    // 警報の元の選択だけ: 判定を確かめたとは言わない（#552 オーナー）。
    expect(gateRecheckAnswerText(status("alarmServer"))).toBe(
      "確かめ直しました: 警報の元は警報サーバーです。",
    );
    expect(gateRecheckAnswerText(status("alarmServer"))).not.toContain(
      "判定しています",
    );
    expect(provisionalGateView(null)).toBeNull();
    expect(provisionalGateView(undefined)).toBeNull();
  });

  it("どの扱い・理由でも「判定停止」と書かない", () => {
    for (const gate of GATES)
      for (const reason of REASONS)
        for (const pending of [false, true]) {
          const s = status(gate, reason, pending);
          const view = provisionalGateView(s);
          const texts = [
            view?.heading,
            view?.detail,
            gateRecheckAnswerText(s),
            heldEngineStatusText(gate),
          ];
          for (const text of texts)
            expect(text ?? "").not.toContain("判定停止");
        }
  });

  it("止めている暫定 Engine の status を停止と書かずに出す", () => {
    const base: AlarmSnapshot = {
      monitored: null,
      applied: null,
      engine: null,
      status: "switchPending",
      pendingConditionChanges: false,
      pendingDisplayChanges: false,
      pendingUnknown: false,
      historyWriteFailure: null,
      rereadFailure: null,
    };
    expect(heldEngineStatusText("pendingUnverified")).toBe(
      GATE_TEXTS.ja.pending,
    );
    expect(heldEngineStatusText("alarmServerJudging")).toBe(
      GATE_TEXTS.ja.judging,
    );
    expect(heldEngineStatusText("notApplied")).toBeNull();
    expect(alarmStatusLabel(base, null, null, "p")).toBe(
      "警報: 切替保留・判定状態未確認",
    );
    const banner = alarmBannerView(base, "p");
    expect(banner.main).toBe("警報 切替保留・判定状態未確認");
    expect(banner.main).not.toContain("停止");
    expect(
      alarmBannerView({ ...base, status: "running" }, "p", "pending").main,
    ).toBe("警報 切替保留・判定状態未確認");
  });
});

describe("警報の元の切替・戻しの断り", () => {
  it("未確認が残る切替は件数つきで、件数が無ければ件数なしで断る", () => {
    expect(
      alarmSourceSwitchRefusalText({
        code: "provisional_unacked_remain",
        message: "x",
        unackedCount: 2,
      }),
    ).toBe(
      "暫定 Engine に未確認の警報が 2 件残っているため切り替えられません。確認してから、もう一度切り替えてください。",
    );
    const noCount = alarmSourceSwitchRefusalText({
      code: "provisional_unacked_remain",
      message: "x",
    });
    expect(noCount).toContain("未確認の警報が残っているか数えられない");
    expect(noCount).not.toMatch(/\d+ 件/);
    expect(alarmSourceSwitchRefusalText({ code: "storage_failed" })).toBeNull();
  });

  it("未適用と確かめられない戻しは保留のままと言う", () => {
    const text = alarmSourceRevertRefusalText({
      code: "provisional_revert_unconfirmed",
      message: "x",
    });
    expect(text).toContain("未適用だと確かめられなかった");
    expect(text).toContain("切替保留のまま");
    expect(alarmSourceRevertRefusalText({ code: "editorOnly" })).toBeNull();
  });
});

function fakePort(initial: ProvisionalGateStatus | null) {
  let handler: ((s: ProvisionalGateStatus) => void) | null = null;
  let resolveRecheck: ((s: ProvisionalGateStatus) => void) | null = null;
  const port: ProvisionalGatePort = {
    current: vi.fn(async () => initial),
    subscribe: vi.fn(async (change) => {
      handler = change;
      return () => (handler = null);
    }),
    recheck: vi.fn(
      () =>
        new Promise<ProvisionalGateStatus>((resolve) => {
          resolveRecheck = resolve;
        }),
    ),
  };
  return {
    port,
    fire: (s: ProvisionalGateStatus) => handler?.(s),
    answer: (s: ProvisionalGateStatus) => resolveRecheck?.(s),
    listening: () => handler !== null,
  };
}

describe("gate の見張りと確かめ直し", () => {
  it("口は snapshot の gate を読み、event と確かめ直しの命令を使う", async () => {
    const invoke = vi.fn(async (command: string) =>
      command === "server_alarm_snapshot"
        ? { gate: status("running") }
        : status("pendingUnverified", "unchecked"),
    );
    const listen = vi.fn(async () => () => {});
    const port = provisionalGatePort(invoke, listen);
    expect(await port.current()).toEqual(status("running"));
    await port.recheck?.();
    expect(invoke).toHaveBeenLastCalledWith("server_alarm_gate_recheck");
    await port.subscribe(() => {});
    expect(listen).toHaveBeenCalledWith(
      "server_alarm_gate",
      expect.any(Function),
    );
    const old = provisionalGatePort(async () => ({}), listen);
    expect(await old.current()).toBeNull();
  });

  it("購読してから今の値を読み、先に届いた知らせを読んだ値で上書きしない", async () => {
    const fake = fakePort(status("running"));
    const seen: (ProvisionalGateStatus | null)[] = [];
    const stop = followProvisionalGate(fake.port, (s) => seen.push(s));
    await vi.waitFor(() => expect(seen).toEqual([status("running")]));
    fake.fire(status("pendingUnverified", "alarm_unreachable"));
    expect(seen.at(-1)).toEqual(
      status("pendingUnverified", "alarm_unreachable"),
    );
    stop();
    expect(fake.listening()).toBe(false);

    const early = fakePort(status("running"));
    early.port.current = vi.fn(async () => {
      early.fire(status("alarmServerJudging"));
      return status("running");
    });
    const seen2: (ProvisionalGateStatus | null)[] = [];
    followProvisionalGate(early.port, (s) => seen2.push(s));
    await vi.waitFor(() => expect(early.port.current).toHaveBeenCalled());
    await Promise.resolve();
    expect(seen2).toEqual([status("alarmServerJudging")]);
  });

  it("確かめ直しは押している間は重ねず、答えを取り込んで文を出す", async () => {
    const fake = fakePort(null);
    const adopt = vi.fn();
    const shown = vi.fn();
    const recheck = createGateRecheck({ port: () => fake.port, adopt, shown });
    const first = recheck.run();
    void recheck.run();
    expect(fake.port.recheck).toHaveBeenCalledTimes(1);
    expect(shown).toHaveBeenLastCalledWith({
      busy: true,
      answer: null,
    });
    fake.answer(status("running"));
    await first;
    expect(adopt).toHaveBeenCalledWith(status("running"));
    expect(shown.mock.calls.at(-1)?.[0]).toMatchObject({ busy: false });
    expect(gateRecheckText(shown.mock.calls.at(-1)?.[0].answer)).toContain(
      "暫定 Engine で判定",
    );
  });

  it("押した後に知らせが届いたら答えは取り込まず、閉じた後の答えは出さない", async () => {
    const fake = fakePort(null);
    const adopt = vi.fn();
    const shown = vi.fn();
    const recheck = createGateRecheck({ port: () => fake.port, adopt, shown });
    const run = recheck.run();
    recheck.heard(status("pendingUnverified", "unknown_hub"));
    fake.answer(status("running"));
    await run;
    expect(adopt).not.toHaveBeenCalled();
    // 古い答えは文にも使わず、届いた最新の扱いから作る（#552 オーナー）。
    const text = gateRecheckText(shown.mock.calls.at(-1)?.[0].answer);
    expect(text).not.toContain("暫定 Engine で判定");
    expect(text).toContain("切替保留・判定状態未確認");

    const late = recheck.run();
    recheck.reset();
    shown.mockClear();
    fake.answer(status("pendingUnverified"));
    await late;
    expect(shown).not.toHaveBeenCalled();
    expect(adopt).not.toHaveBeenCalled();
  });

  it("確かめ直しが済んだ後に別の扱いが届いたら、前の結果の文を消す", async () => {
    const fake = fakePort(null);
    const shown = vi.fn();
    const recheck = createGateRecheck({
      port: () => fake.port,
      adopt: vi.fn(),
      shown,
    });
    const run = recheck.run();
    fake.answer(status("running"));
    await run;
    expect(gateRecheckText(shown.mock.calls.at(-1)?.[0].answer)).toContain(
      "暫定 Engine で判定",
    );
    // 応答の後に、切替保留の知らせ（#552 オーナー）。
    recheck.heard(status("pendingUnverified", "unknown_hub"));
    expect(shown.mock.calls.at(-1)?.[0]).toEqual({
      busy: false,
      answer: null,
    });
  });

  it("確かめ直せなかったときは誤りの文を出す", async () => {
    const shown = vi.fn();
    const port: ProvisionalGatePort = {
      current: async () => null,
      subscribe: async () => () => {},
      recheck: async () => {
        throw "server_stopped";
      },
    };
    const recheck = createGateRecheck({
      port: () => port,
      adopt: () => {},
      shown,
    });
    await recheck.run();
    expect(shown.mock.calls.at(-1)?.[0]).toEqual({
      busy: false,
      answer: { error: "server_stopped" },
    });
    expect(gateRecheckText(shown.mock.calls.at(-1)?.[0].answer)).toBe(
      "確かめ直せませんでした（server_stopped）。",
    );
  });
});

describe("共有の端末の届いた扱い（#480 P6b-5c）", () => {
  it("口は snapshot の status.provisionalGate と届いた知らせを読み、確かめ直しは無い", async () => {
    const pending = status("pendingUnverified", "alarm_unreachable", true);
    const invoke = vi.fn(async () => ({
      gate: status("notConfigured"),
      status: { alarmSource: "provisional", provisionalGate: pending },
    }));
    let handler: ((event: { payload: unknown }) => void) | null = null;
    const listen = vi.fn(
      async (_name: string, h: (event: { payload: unknown }) => void) => {
        handler = h;
        return () => {};
      },
    );
    const port = deliveredGatePort(invoke, listen as never);
    expect(port.recheck).toBeUndefined();
    expect(await port.current()).toEqual(pending);
    const seen: (ProvisionalGateStatus | null)[] = [];
    await port.subscribe((s) => seen.push(s));
    expect(listen).toHaveBeenCalledWith(
      "server_alarm_delivered_gate",
      expect.any(Function),
    );
    handler!({ payload: null });
    handler!({ payload: status("running") });
    expect(seen).toEqual([null, status("running")]);
    // 古い server（項目が無い）・状態がまだ無い。
    const old = deliveredGatePort(
      async () => ({ status: { alarmSource: "provisional" } }),
      listen as never,
    );
    expect(await old.current()).toBeNull();
    const none = deliveredGatePort(
      async () => ({ status: null }),
      listen as never,
    );
    expect(await none.current()).toBeNull();
  });

  it("共有の端末で警報サーバーが判定しているときは、切替を server の PC へ案内する", () => {
    expect(
      provisionalGateView(status("alarmServerJudging"), { shared: true }),
    ).toEqual({
      kind: "judging",
      heading: GATE_TEXTS.ja.judging,
      detail: GATE_TEXTS.ja.sharedJudgingGuidance,
    });
    expect(
      provisionalGateView(status("pendingUnverified", "unknown_hub"), {
        shared: true,
      })?.heading,
    ).toBe(GATE_TEXTS.ja.pending);
  });

  it("確かめ直しの無い口では押しても何もしない", async () => {
    const shown = vi.fn();
    const recheck = createGateRecheck({
      port: () => ({
        current: async () => null,
        subscribe: async () => () => {},
      }),
      adopt: vi.fn(),
      shown,
    });
    await recheck.run();
    expect(shown).not.toHaveBeenCalled();
  });
});
