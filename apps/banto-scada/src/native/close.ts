// The confirmation before the desktop window closes (product-owner design
// §6.1). The host holds the close and sends `scada:close`: a Candidate is
// asked ("candidate"), accepted work still running only shown while the
// exit waits ("waiting"). A confirmation is acknowledged with `shown` at
// once; a webview that does not acknowledge is taken as unresponsive and the
// exit proceeds without it.
//
// S9b-4b3: a terminal serving other terminals on the LAN is asked first
// ("lan_serving"): keep serving from the tray (`tray`), go on to the exit
// (`exit`, then the questions above) or stay (`cancel`). Unacknowledged,
// the host keeps serving from the tray.
//
// The Editor is asked at every close ("unsaved"): only it knows whether it
// holds changes that are in no file. With none it answers `saved` and shows
// nothing; otherwise exit without them (`discard`) or stay (`cancel`).
//
// #499: a `tray` the host could not carry out (no tray icon, or the window
// would not hide) fails with the reason; the window stays, and the reason is
// shown ("tray_failed") until dismissed.

export const CLOSE_EVENT = "scada:close";

type Question = "lan_serving" | "unsaved" | "candidate";

export interface ClosePrompt {
  id: number;
  kind: Question | "waiting";
}

/** What the window shows: a question, the exit's wait, or nothing. */
export type CloseView =
  | { kind: Question; id: number }
  | { kind: "waiting" }
  | { kind: "discarding"; id: number }
  | { kind: "tray_failed"; message: string }
  | undefined;

/** Why the window did not go to the tray, by the host's reason. */
export const TRAY_FAILURES: Record<string, string> = {
  tray_unavailable:
    "トレイのアイコンを作れなかったため、窓を隠さずに残しました。server は提供を続けています。",
  tray_hide_failed:
    "窓を隠せなかったため、トレイに移しませんでした。server は提供を続けています。",
};

type Invoke = (
  command: string,
  args?: Record<string, unknown>,
) => Promise<unknown>;
type Listen = <T>(
  event: string,
  handler: (event: { payload: T }) => void,
) => Promise<() => void>;

export type CloseReply = "discard" | "tray" | "exit" | "cancel";

/** The answers each question takes. */
const ANSWERS: Record<Question, readonly CloseReply[]> = {
  lan_serving: ["tray", "exit", "cancel"],
  unsaved: ["discard", "cancel"],
  candidate: ["discard", "cancel"],
};

export interface CloseConfirmation {
  /**
   * Answer the open question: to a Candidate or the unsaved changes discard
   * and exit, or stay; to
   * the LAN question keep serving from the tray, go on to the exit, or stay.
   */
  answer(reply: CloseReply): Promise<void>;
  /** Close the notice that the window did not go to the tray. */
  dismiss(): void;
  dispose(): void;
}

export function createCloseConfirmation(
  invoke: Invoke,
  listen: Listen,
  onchange: (view: CloseView) => void,
  /** Whether closing now would lose changes. */
  unsaved: () => boolean = () => false,
): CloseConfirmation {
  let view: CloseView;
  let disposed = false;
  let unlisten: (() => void) | undefined;
  const show = (next: CloseView) => {
    view = next;
    onchange(next);
  };
  void listen<ClosePrompt>(CLOSE_EVENT, ({ payload }) => {
    if (
      payload &&
      payload.kind !== "waiting" &&
      payload.kind in ANSWERS &&
      typeof payload.id === "number"
    ) {
      const { id, kind } = payload;
      const asks = kind !== "unsaved" || unsaved();
      show(asks ? { kind, id } : undefined);
      void invoke("app_close_reply", {
        id,
        reply: asks ? "shown" : "saved",
      }).catch((error) => {
        // Too late: the host no longer takes an answer to this question.
        if (
          error === "stale_prompt" &&
          view !== undefined &&
          "id" in view &&
          view.id === id
        )
          show(undefined);
      });
    } else if (payload?.kind === "waiting") show({ kind: "waiting" });
  }).then(
    (stop) => {
      if (disposed) stop();
      else unlisten = stop;
    },
    () => {},
  );
  return {
    async answer(reply) {
      const asked = view;
      if (
        (asked?.kind !== "candidate" &&
          asked?.kind !== "unsaved" &&
          asked?.kind !== "lan_serving") ||
        !ANSWERS[asked.kind].includes(reply)
      )
        return;
      // Past the unsaved changes the host may still ask about a Candidate.
      show(
        reply === "discard" && asked.kind === "candidate"
          ? { kind: "discarding", id: asked.id }
          : undefined,
      );
      try {
        await invoke("app_close_reply", { id: asked.id, reply });
      } catch (error) {
        const failure =
          reply === "tray" && typeof error === "string"
            ? TRAY_FAILURES[error]
            : undefined;
        // The window stayed: say why, unless a newer question is shown.
        if (failure !== undefined) {
          if (view === undefined)
            show({ kind: "tray_failed", message: failure });
          return;
        }
        // A newer question replaced it, or the exit already started: the
        // host's latest event decides what is shown. Only this answer's
        // own notice is dropped.
        if (view?.kind === "discarding" && view.id === asked.id)
          show(undefined);
      }
    },
    dismiss() {
      if (view?.kind === "tray_failed") show(undefined);
    },
    dispose() {
      disposed = true;
      unlisten?.();
    },
  };
}
