import { describe, expect, it } from "vitest";
import {
  canCompare,
  PairingRequest,
  registeredText,
  requestErrorText,
  requestHoldsSave,
  requestLeftText,
  SAVE_HELD_TEXT,
  requestNumberShown,
  requestSecondsLeft,
  requestStage,
  requestStageText,
  serverStateText,
  unfinishedText,
  type RequestState,
} from "./pairing-request";
import type {
  PairingHost,
  PairingSnapshot,
  PairingView,
} from "./server-status";

const SERVICE_ID = "0190a0b0-0000-7000-8000-00000000abcd";
const TERMINAL_ID = "0190a0b0-0000-7000-8000-0000000012ef";

const view = (over: Partial<PairingView> = {}): PairingView => ({
  attempt: 1,
  phase: "comparing",
  number: "012345",
  serverName: "SRV-A",
  serviceShort: SERVICE_ID.slice(-8),
  serverState: "awaiting_approval",
  secondsLeft: 120,
  ...over,
});

describe("the stage and the number (段階 3 A4)", () => {
  it("does not show the number while the server cannot show it yet", () => {
    const waiting = view({ serverState: "awaiting_reveal" });
    expect(requestStage(waiting, 100)).toBe("revealing");
    expect(canCompare(waiting, 100)).toBe(false);
    expect(requestNumberShown(waiting, 100)).toBeNull();
    expect(requestStageText(waiting, "revealing")).toContain(
      "まだ見比べられません",
    );
  });

  it("shows the number only while both screens can be compared", () => {
    for (const serverState of ["awaiting_approval", "approved"] as const) {
      const v = view({ serverState });
      expect(requestStage(v, 100)).toBe("comparing");
      expect(requestNumberShown(v, 100)).toBe("012 345");
    }
    // Confirmed, timed out, ended: no number, no 一致.
    expect(requestNumberShown(view({ phase: "confirmed" }), 100)).toBeNull();
    expect(requestStage(view({ phase: "confirmed" }), 100)).toBe("confirmed");
    expect(requestNumberShown(view(), 0)).toBeNull();
    expect(requestStage(view(), 0)).toBe("expired");
    expect(requestStage(view({ phase: "registered" }), 0)).toBe("registered");
    expect(requestStage(view({ phase: "failed" }), 0)).toBe("failed");
    expect(canCompare(view({ number: "" }), 100)).toBe(false);
  });

  it("counts the seconds left on the screen's clock", () => {
    const shown = { view: view({ secondsLeft: 65 }), readAtMs: 1000 };
    expect(requestSecondsLeft(shown, 1000)).toBe(65);
    expect(requestSecondsLeft(shown, 3999)).toBe(63);
    expect(requestSecondsLeft(shown, 200_000)).toBe(0);
    expect(requestLeftText(65)).toBe("残り 1:05");
    expect(requestLeftText(120)).toBe("残り 2:00");
  });

  it("says the server's state small and the ends in Japanese", () => {
    expect(serverStateText("awaiting_reveal")).toBe("server: 番号の準備中");
    expect(serverStateText("approved")).toBe("server: 承認済み");
    expect(requestStageText(view({ phase: "confirmed" }), "confirmed")).toBe(
      "server の承認を待っています。",
    );
    expect(
      requestStageText(
        view({ phase: "registered", terminalId: TERMINAL_ID }),
        "registered",
      ),
    ).toBe(
      "登録しました（端末の id 000012ef）。アプリを起動し直すと接続します。",
    );
    expect(registeredText(undefined)).toBe(
      "登録しました。アプリを起動し直すと接続します。",
    );
    expect(unfinishedText(TERMINAL_ID)).toBe(
      "前回の登録は完了していません。server で端末 000012ef を失効してください。",
    );
  });

  it("tells every end and failure apart", () => {
    const text = (code: string, extra: object = {}, state?: any) =>
      requestErrorText({ code, message: "x", ...extra }, state);
    expect(text("pairing_refused")).toContain("拒否しました");
    expect(text("pairing_refused")).toContain("新しい番号");
    expect(text("pairing_expired")).toBe(
      "時間切れです（2 分）。申し込み直すと新しい番号になります。",
    );
    expect(text("pairing_expired", { terminalId: TERMINAL_ID })).toContain(
      "server で端末 000012ef を失効",
    );
    expect(text("pairing_mismatch")).toContain("間に別の機器");
    expect(text("pairing_unknown", {}, "superseded")).toContain("差し替わり");
    expect(text("pairing_unknown", {}, "cancelled")).toContain(
      "server の側でこの申し込みが中止",
    );
    expect(text("pairing_locked", { retryAfterSecs: 280 })).toContain(
      "あと約 280 秒",
    );
    expect(text("pairing_protocol")).toContain("手順と違います");
    expect(text("pairing_cleanup_pending")).toBe(
      "前回の登録の片付けが済んでいません。もう一度試すか、アプリを起動し直してください。",
    );
    expect(text("certificate_mismatch")).toContain("証明書");
    expect(text("unreachable")).toContain("server に届きません");
    expect(text("storage_failed", { terminalId: TERMINAL_ID })).toContain(
      "server で端末 000012ef を失効",
    );
    expect(text("already_registered")).toContain("登録済み");
    expect(text("from_the_future")).toBe(
      "申し込めませんでした（from_the_future）。",
    );
  });
});

/** A host whose answers the test resolves by hand, in any order. */
function heldHost() {
  const calls: [string, unknown][] = [];
  const pending: {
    command: string;
    resolve: (v: any) => void;
    reject: (e: any) => void;
  }[] = [];
  const hold = (command: string, arg?: unknown) => {
    calls.push([command, arg]);
    return new Promise<any>((resolve, reject) =>
      pending.push({ command, resolve, reject }),
    );
  };
  const host: PairingHost = {
    start: (url, name) => hold("start", { url, name }),
    state: () => hold("state") as Promise<PairingSnapshot>,
    confirm: (attempt) => hold("confirm", attempt),
    cancel: (attempt) => hold("cancel", attempt),
  };
  const take = (command: string) => {
    const i = pending.findIndex((p) => p.command === command);
    if (i < 0) throw new Error(`no pending ${command}`);
    return pending.splice(i, 1)[0];
  };
  return { host, calls, take };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

async function started(attempt = 1) {
  const h = heldHost();
  let state: RequestState | null = null;
  let registered = 0;
  const request = new PairingRequest(
    h.host,
    (s) => (state = s),
    () => (registered += 1),
  );
  const opening = request.open();
  h.take("state").resolve({});
  await opening;
  const starting = request.start(" https://192.0.2.7:8740 ", " 2 号機 ");
  expect(request.state.starting).toBe(true);
  h.take("start").resolve(view({ attempt }));
  await starting;
  return {
    ...h,
    request,
    state: () => state!,
    registered: () => registered,
  };
}

describe("the pairing request's operations (段階 3 A4)", () => {
  it("starts with the trimmed URL and name, and confirms and cancels the attempt shown", async () => {
    const t = await started(7);
    expect(t.calls[1]).toEqual([
      "start",
      { url: "https://192.0.2.7:8740", name: "2 号機" },
    ]);
    expect(t.state().shown?.view.attempt).toBe(7);
    const confirming = t.request.confirm();
    expect(t.calls.at(-1)).toEqual(["confirm", 7]);
    t.take("confirm").resolve(view({ attempt: 7, phase: "confirmed" }));
    await confirming;
    expect(t.state().shown?.view.phase).toBe("confirmed");
    const cancelling = t.request.cancel();
    expect(t.calls.at(-1)).toEqual(["cancel", 7]);
    t.take("cancel").resolve({ outcome: "cancelled" });
    await cancelling;
    expect(t.state().shown).toBeNull();
    expect(t.state().cancelled).toBe(true);
  });

  it("does not confirm before the numbers can be compared", async () => {
    const h = heldHost();
    const request = new PairingRequest(h.host, () => {});
    const starting = request.start("https://192.0.2.7:8740", "B");
    h.take("start").resolve(view({ serverState: "awaiting_reveal" }));
    await starting;
    await request.confirm();
    expect(h.calls.map(([c]) => c)).not.toContain("confirm");
  });

  it("checks the input before asking", async () => {
    const h = heldHost();
    const request = new PairingRequest(h.host, () => {});
    await request.start("", "B");
    expect(request.state.issue).toContain("URL");
    await request.start("https://192.0.2.7:8740", " ");
    expect(request.state.issue).toContain("名前");
    expect(h.calls).toEqual([]);
  });

  it("marks the shown pairing replaced when a read or an operation names another", async () => {
    const t = await started(1);
    const polling = t.request.poll();
    t.take("state").resolve({
      pairing: view({ attempt: 2, number: "999999" }),
    });
    await polling;
    expect(t.state().replaced).toBe(true);
    // The new number is not taken over.
    expect(t.state().shown?.view.number).toBe("012345");
    // Nothing more is sent for the replaced one.
    await t.request.confirm();
    expect(t.calls.map(([c]) => c)).not.toContain("confirm");

    const u = await started(3);
    const confirming = u.request.confirm();
    u.take("confirm").reject({ code: "pairing_unknown", message: "x" });
    await confirming;
    expect(u.state().replaced).toBe(true);
    expect(u.state().issue).toBeNull();
  });

  it("does not let an older read overwrite a later operation's answer", async () => {
    const t = await started(1);
    const polling = t.request.poll();
    const confirming = t.request.confirm();
    t.take("confirm").resolve(view({ phase: "confirmed" }));
    await confirming;
    // The read began before the confirmation and answers after it.
    t.take("state").resolve({ pairing: view() });
    await polling;
    expect(t.state().shown?.view.phase).toBe("confirmed");
    // No read starts while an operation is in flight.
    const cancelling = t.request.cancel();
    await t.request.poll();
    expect(t.calls.filter(([c]) => c === "state").length).toBe(2);
    t.take("cancel").resolve({ outcome: "cancelled" });
    await cancelling;
  });

  it("shows a cancel answered registered as registered, not cancelled (#532 P2)", async () => {
    const t = await started(6);
    const confirming = t.request.confirm();
    t.take("confirm").resolve(view({ attempt: 6, phase: "confirmed" }));
    await confirming;
    // A read already under way stored the registration before the cancel.
    const cancelling = t.request.cancel();
    t.take("cancel").resolve({
      outcome: "registered",
      ...view({ attempt: 6, phase: "registered", terminalId: TERMINAL_ID }),
    });
    await cancelling;
    expect(t.state().cancelled).toBe(false);
    expect(t.state().issue).toBeNull();
    expect(t.state().shown?.view.phase).toBe("registered");
    expect(t.state().shown?.view.terminalId).toBe(TERMINAL_ID);
    expect(t.state().shown?.view).not.toHaveProperty("outcome");
    expect(t.registered()).toBe(1);
  });

  it("reads the stored setting again when a closing window's cancel answers registered", async () => {
    const t = await started(8);
    const confirming = t.request.confirm();
    t.take("confirm").resolve(view({ attempt: 8, phase: "confirmed" }));
    await confirming;
    t.request.close();
    expect(t.calls.at(-1)).toEqual(["cancel", 8]);
    const opening = t.request.open();
    t.take("state").resolve({});
    await opening;
    t.take("cancel").resolve({
      outcome: "registered",
      ...view({ attempt: 8, phase: "registered", terminalId: TERMINAL_ID }),
    });
    await settle();
    // The setting is read again; the answer is not written on the screen.
    expect(t.registered()).toBe(1);
    expect(t.state().shown).toBeNull();
    expect(t.state().cancelled).toBe(false);
  });

  it("closing during a 中止 shares its answer and reads the stored setting when it answers registered (#532 owner)", async () => {
    const t = await started(9);
    const confirming = t.request.confirm();
    t.take("confirm").resolve(view({ attempt: 9, phase: "confirmed" }));
    await confirming;
    // A read is held; 中止 is pressed while it runs.
    const polling = t.request.poll();
    const cancelling = t.request.cancel();
    expect(t.calls.filter(([c]) => c === "cancel")).toHaveLength(1);
    // The window closes before 中止 answers: no second 中止 is sent.
    t.request.close();
    expect(t.calls.filter(([c]) => c === "cancel")).toHaveLength(1);
    const opening = t.request.open();
    // The held read (taken first) stores the registration after the reopened
    // window read its state; its answer is not written to the new window.
    t.take("state").resolve({
      pairing: view({
        attempt: 9,
        phase: "registered",
        terminalId: TERMINAL_ID,
      }),
    });
    await polling;
    t.take("state").resolve({}); // the reopened window's read
    await opening;
    // 中止 then answers registered.
    t.take("cancel").resolve({
      outcome: "registered",
      ...view({ attempt: 9, phase: "registered", terminalId: TERMINAL_ID }),
    });
    await cancelling;
    await settle();
    expect(t.registered()).toBe(1);
    expect(t.state().shown).toBeNull();
    expect(t.state().cancelled).toBe(false);
  });

  it("writes nothing back to a reopened window from before it closed, and cancels the open pairing", async () => {
    const t = await started(4);
    const confirming = t.request.confirm();
    t.request.close();
    expect(t.calls.at(-1)).toEqual(["cancel", 4]);
    const opening = t.request.open();
    t.take("state").resolve({});
    await opening;
    t.take("confirm").resolve(view({ attempt: 4, phase: "registered" }));
    await confirming;
    expect(t.state().shown).toBeNull();
    expect(t.state().acting).toBe(false);
    // Not written back, but the stored setting is read again (#532 owner).
    expect(t.registered()).toBe(1);

    // A start answered after the window closed is cancelled, not shown.
    const starting = t.request.start("https://192.0.2.7:8740", "B");
    t.request.close();
    t.take("start").resolve(view({ attempt: 5 }));
    await starting;
    expect(t.calls.at(-1)).toEqual(["cancel", 5]);
    expect(t.state().shown).toBeNull();
  });

  it("tells the registration once, and the unfinished one read on opening", async () => {
    const h = heldHost();
    let registered = 0;
    const request = new PairingRequest(
      h.host,
      () => {},
      () => (registered += 1),
    );
    const opening = request.open();
    h.take("state").resolve({
      unfinished: TERMINAL_ID,
      pairing: view({ attempt: 9 }),
    });
    await opening;
    expect(request.state.unfinished).toBe(TERMINAL_ID);
    // The pairing left from before opening is not shown.
    expect(request.state.shown).toBeNull();

    const starting = request.start("https://192.0.2.7:8740", "B");
    h.take("start").resolve(view({ attempt: 10, phase: "confirmed" }));
    await starting;
    for (let i = 0; i < 1; i++) {
      const polling = request.poll();
      h.take("state").resolve({
        pairing: view({
          attempt: 10,
          phase: "registered",
          terminalId: TERMINAL_ID,
        }),
      });
      await polling;
    }
    expect(registered).toBe(1);
    expect(request.state.shown?.view.phase).toBe("registered");
    // An ended pairing is not read again.
    await request.poll();
    await settle();
    expect(h.calls.filter(([c]) => c === "state").length).toBe(2);
  });

  it("holds a manual save of the setting while the pairing goes on (#532 Codex)", async () => {
    expect(requestHoldsSave(null)).toBe(false);
    const h = heldHost();
    const request = new PairingRequest(h.host, () => {});
    expect(requestHoldsSave(request.state)).toBe(false);
    const starting = request.start("https://192.0.2.7:8740", "B");
    expect(requestHoldsSave(request.state)).toBe(true);
    h.take("start").resolve(view({ attempt: 3 }));
    await starting;
    expect(requestHoldsSave(request.state)).toBe(true);
    const confirming = request.confirm();
    expect(requestHoldsSave(request.state)).toBe(true);
    h.take("confirm").resolve(view({ attempt: 3, phase: "confirmed" }));
    await confirming;
    // Confirmed: the host may store the key and setting at any read.
    expect(requestHoldsSave(request.state)).toBe(true);
    const polling = request.poll();
    h.take("state").resolve({
      pairing: view({
        attempt: 3,
        phase: "registered",
        terminalId: TERMINAL_ID,
      }),
    });
    await polling;
    // Registered: the window reads the stored setting again (it holds the save).
    expect(requestHoldsSave(request.state)).toBe(false);

    // Failed, cancelled and replaced ends hold nothing.
    const again = request.start("https://192.0.2.7:8740", "B");
    h.take("start").resolve(view({ attempt: 4 }));
    await again;
    const read = request.poll();
    h.take("state").resolve({ pairing: view({ attempt: 5 }) });
    await read;
    expect(request.state.replaced).toBe(true);
    expect(requestHoldsSave(request.state)).toBe(false);
    const third = request.start("https://192.0.2.7:8740", "B");
    h.take("start").resolve(view({ attempt: 6, phase: "failed" }));
    await third;
    expect(requestHoldsSave(request.state)).toBe(false);
    expect(SAVE_HELD_TEXT).toBe(
      "承認の申し込みの間は、接続先の変更と保存はできません。登録できるか、中止してからにしてください。",
    );
  });
});
