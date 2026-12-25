import { expect, it, vi } from "vitest";
import {
  CLOSE_EVENT,
  createCloseConfirmation,
  type ClosePrompt,
  type CloseView,
  TRAY_FAILURES,
} from "./close";

function setup(
  reply: (args: Record<string, unknown>) => Promise<unknown>,
  unsaved?: () => boolean,
) {
  let handler: ((event: { payload: ClosePrompt }) => void) | undefined;
  const unlisten = vi.fn();
  const calls: Record<string, unknown>[] = [];
  const invoke = (command: string, args: Record<string, unknown> = {}) => {
    expect(command).toBe("app_close_reply");
    calls.push(args);
    return reply(args);
  };
  const listen = (async (event: string, h: typeof handler) => {
    expect(event).toBe(CLOSE_EVENT);
    handler = h;
    return unlisten;
  }) as Parameters<typeof createCloseConfirmation>[1];
  const views: CloseView[] = [];
  const confirmation = createCloseConfirmation(
    invoke,
    listen,
    (view) => views.push(view),
    unsaved,
  );
  return {
    confirmation,
    calls,
    views,
    unlisten,
    emit: async (payload: ClosePrompt) => {
      await vi.waitFor(() => expect(handler).toBeDefined());
      handler!({ payload });
    },
  };
}

it("acknowledges a question at once and answers it once", async () => {
  const t = setup(async () => null);
  await t.emit({ id: 3, kind: "candidate" });
  expect(t.views).toEqual([{ kind: "candidate", id: 3 }]);
  expect(t.calls).toEqual([{ id: 3, reply: "shown" }]);
  await t.confirmation.answer("discard");
  expect(t.views.at(-1)).toEqual({ kind: "discarding", id: 3 });
  expect(t.calls.at(-1)).toEqual({ id: 3, reply: "discard" });
  // Nothing more to answer.
  await t.confirmation.answer("cancel");
  expect(t.calls).toHaveLength(2);
});

it("asks about unsaved changes and leaves the exit's next step to the host", async () => {
  const t = setup(
    async () => null,
    () => true,
  );
  await t.emit({ id: 5, kind: "unsaved" });
  expect(t.views).toEqual([{ kind: "unsaved", id: 5 }]);
  await t.confirmation.answer("exit");
  expect(t.calls).toEqual([{ id: 5, reply: "shown" }]);
  await t.confirmation.answer("discard");
  expect(t.calls.at(-1)).toEqual({ id: 5, reply: "discard" });
  expect(t.views.at(-1)).toBeUndefined();
});

it("reads the unsaved state when asked and shows nothing without changes", async () => {
  let unsaved = false;
  const t = setup(
    async () => null,
    () => unsaved,
  );
  await t.emit({ id: 5, kind: "unsaved" });
  expect(t.views).toEqual([undefined]);
  expect(t.calls).toEqual([{ id: 5, reply: "saved" }]);
  // Changed right before the next close.
  unsaved = true;
  await t.emit({ id: 6, kind: "unsaved" });
  expect(t.views.at(-1)).toEqual({ kind: "unsaved", id: 6 });
  expect(t.calls.at(-1)).toEqual({ id: 6, reply: "shown" });
});

it("takes back a question the host no longer waits for", async () => {
  const t = setup(
    async (args) => {
      if (args.id === 5) throw "stale_prompt";
      return null;
    },
    () => true,
  );
  await t.emit({ id: 5, kind: "unsaved" });
  await vi.waitFor(() => expect(t.views.at(-1)).toBeUndefined());
  // The refusal of an older one leaves a newer question.
  await t.emit({ id: 5, kind: "unsaved" });
  await t.emit({ id: 6, kind: "unsaved" });
  await Promise.resolve();
  await Promise.resolve();
  expect(t.views.at(-1)).toEqual({ kind: "unsaved", id: 6 });
});

it("closes the question on cancel", async () => {
  const t = setup(async () => null);
  await t.emit({ id: 1, kind: "candidate" });
  await t.confirmation.answer("cancel");
  expect(t.views.at(-1)).toBeUndefined();
  expect(t.calls.at(-1)).toEqual({ id: 1, reply: "cancel" });
});

it("shows the exit's wait without asking", async () => {
  const t = setup(async () => null);
  await t.emit({ id: 2, kind: "waiting" });
  expect(t.views).toEqual([{ kind: "waiting" }]);
  expect(t.calls).toEqual([]);
  await t.confirmation.answer("discard");
  expect(t.calls).toEqual([]);
});

it("drops the discarding notice when the host refuses a stale answer", async () => {
  const t = setup(async (args) => {
    if (args.reply === "discard") throw "stale_prompt";
    return null;
  });
  await t.emit({ id: 4, kind: "candidate" });
  await t.confirmation.answer("discard");
  expect(t.views.at(-1)).toBeUndefined();
});

it("keeps a newer discard's notice when an older answer is refused", async () => {
  let refuse: (reason: unknown) => void = () => {};
  const t = setup((args) =>
    args.id === 1 && args.reply === "discard"
      ? new Promise((_, reject) => (refuse = reject))
      : Promise.resolve(null),
  );
  await t.emit({ id: 1, kind: "candidate" });
  const older = t.confirmation.answer("discard");
  await t.emit({ id: 2, kind: "candidate" });
  await t.confirmation.answer("discard");
  refuse("stale_prompt");
  await older;
  expect(t.views.at(-1)).toEqual({ kind: "discarding", id: 2 });
});

it("ignores a payload that is not a close prompt", async () => {
  const t = setup(async () => null);
  await t.emit({ subscriptionId: "read" } as unknown as ClosePrompt);
  await t.emit({ kind: "candidate" } as unknown as ClosePrompt);
  expect(t.views).toEqual([]);
  expect(t.calls).toEqual([]);
});

it("stops listening when disposed", async () => {
  const t = setup(async () => null);
  await t.emit({ id: 5, kind: "candidate" });
  t.confirmation.dispose();
  expect(t.unlisten).toHaveBeenCalledOnce();
});

it("asks the LAN question first and answers it with its own replies", async () => {
  const t = setup(async () => null);
  await t.emit({ id: 8, kind: "lan_serving" });
  expect(t.views).toEqual([{ kind: "lan_serving", id: 8 }]);
  expect(t.calls).toEqual([{ id: 8, reply: "shown" }]);
  // A Candidate's answer does not fit the LAN question.
  await t.confirmation.answer("discard");
  expect(t.calls).toHaveLength(1);
  await t.confirmation.answer("tray");
  expect(t.views.at(-1)).toBeUndefined();
  expect(t.calls.at(-1)).toEqual({ id: 8, reply: "tray" });
});

it("goes on to the Candidate after exit on the LAN question", async () => {
  const t = setup(async () => null);
  await t.emit({ id: 9, kind: "lan_serving" });
  await t.confirmation.answer("exit");
  expect(t.calls.at(-1)).toEqual({ id: 9, reply: "exit" });
  expect(t.views.at(-1)).toBeUndefined();
  await t.emit({ id: 10, kind: "candidate" });
  expect(t.views.at(-1)).toEqual({ kind: "candidate", id: 10 });
  // The LAN answers do not fit a Candidate.
  await t.confirmation.answer("tray");
  expect(t.calls.at(-1)).toEqual({ id: 10, reply: "shown" });
});

it("shows why the window did not go to the tray and keeps it (#499)", async () => {
  for (const reason of ["tray_unavailable", "tray_hide_failed"]) {
    const t = setup(async (args) => {
      if (args.reply === "tray") throw reason;
      return null;
    });
    await t.emit({ id: 11, kind: "lan_serving" });
    await t.confirmation.answer("tray");
    expect(t.views.at(-1)).toEqual({
      kind: "tray_failed",
      message: TRAY_FAILURES[reason],
    });
    // Nothing more to answer; the notice is only closed.
    await t.confirmation.answer("exit");
    expect(t.calls).toHaveLength(2);
    t.confirmation.dismiss();
    expect(t.views.at(-1)).toBeUndefined();
  }
});

it("does not cover a newer question with the tray failure", async () => {
  let refuse: (reason: unknown) => void = () => {};
  const t = setup((args) =>
    args.reply === "tray"
      ? new Promise((_, reject) => (refuse = reject))
      : Promise.resolve(null),
  );
  await t.emit({ id: 12, kind: "lan_serving" });
  const tray = t.confirmation.answer("tray");
  await t.emit({ id: 13, kind: "lan_serving" });
  refuse("tray_unavailable");
  await tray;
  expect(t.views.at(-1)).toEqual({ kind: "lan_serving", id: 13 });
});
