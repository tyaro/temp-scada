import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Project } from "../lib/project";
import type { DisplayLocale } from "../lib/localization.svelte";
import * as m from "../lib/paraglide/messages.js";
import { reasonText } from "../lib/operation";
import type {
  ReadDelivery,
  ReadSource,
} from "../lib/designer/controllers/read-presentation.svelte";
import type {
  CatalogDelivery,
  CatalogSource,
} from "../lib/designer/controllers/catalog.svelte";

let readCommands = Promise.resolve();

function enqueueRead(command: () => Promise<unknown>): Promise<void> {
  const result = readCommands.then(command);
  readCommands = result.then(
    () => {},
    () => {},
  );
  return result.then(() => {});
}

interface ReadPacket {
  subscriptionId: string;
  update: unknown;
}

/** How a read subscription starts: the command and its arguments. Editor
 * sends the Project it shows (`hub_read_start`); Runtime sends none and the
 * host uses its startup Project (`runtime_read_start`, Runtime mode design §5). */
export type ReadStart = (
  project: Project,
  subscriptionId: string,
) => [command: string, args: Record<string, unknown>];

export const editorReadStart: ReadStart = (project, subscriptionId) => [
  "hub_read_start",
  { projectJson: JSON.stringify(project), subscriptionId },
];

export const runtimeReadStart: ReadStart = (_project, subscriptionId) => [
  "runtime_read_start",
  { subscriptionId },
];

/** The connection state and its reason code, as an accepted frame gives them. */
export interface StreamState {
  connection?: string;
  lastError?: string | null;
  /** The Project shows no tag: nothing is read, so no frame ever says `live`. */
  noTags?: boolean;
}

/** The parts of a frame that name the tags the Project shows. */
interface ReadUpdate {
  text?: StreamState & { readings?: Record<string, unknown> };
  slots?: { slots?: { externalName?: string | null }[] };
}

function streamState({ text, slots }: ReadUpdate): StreamState {
  return {
    connection: text?.connection,
    lastError: text?.lastError,
    noTags:
      !Object.keys(text?.readings ?? {}).length &&
      !slots?.slots?.some((slot) => slot.externalName),
  };
}

/** Nothing to read and nothing wrong: `connecting` in Runtime (its server
 * subscribes to no tag), `stopped` in Editor. */
const idle = (state: StreamState | undefined): boolean =>
  !!state?.noTags &&
  !state.lastError &&
  (state.connection === "connecting" || state.connection === "stopped");

/** Whether the read has lost the Hub, after one frame of it. The
 * first connection (`connecting`) is not a loss, and a loss holds through the
 * retries (`handshaking`) until values can be read again, or until a Project
 * without tags has no error left. */
export function hubReadLost(
  lost: boolean,
  state: StreamState | undefined,
): boolean {
  if (
    state?.connection === "live" ||
    state?.connection === "unbound" ||
    idle(state)
  )
    return false;
  return lost || state?.connection === "reconnecting";
}

/** What a read is doing. `reason`: no values, for the state's `lastError`. */
export type ReadPhase =
  | "preparing"
  | "invalid"
  | "live"
  | "stopped"
  | "unbound"
  | "unauthorized"
  | "connecting"
  | "startFailed"
  | "noTags"
  | "reason";

const PHASE_TEXTS = {
  preparing: m.read_preparing,
  invalid: m.read_invalid,
  live: m.read_live,
  stopped: m.read_stopped,
  unbound: m.read_unbound,
  unauthorized: m.read_unauthorized,
  connecting: m.read_connecting,
  startFailed: m.read_start_failed,
  noTags: m.read_no_tags,
} satisfies Record<Exclude<ReadPhase, "reason">, unknown>;

/** The phase in words. */
export function readPhaseText(
  phase: ReadPhase,
  state?: StreamState,
  locale: DisplayLocale = "ja",
): string {
  return phase === "reason"
    ? reasonText(state?.lastError ?? "", locale)
    : PHASE_TEXTS[phase]({}, { locale });
}

function acceptedPhase(runtime: boolean, state: StreamState): ReadPhase {
  const { connection, lastError } = state;
  // Runtime reads through scada-server (PR-R3): without values, say why
  // (server or its Hub not reached).
  if (runtime && lastError && connection !== "live" && connection !== "unbound")
    return "reason";
  if (runtime && idle(state)) return "noTags";
  switch (connection) {
    case "live":
    case "stopped":
    case "unbound":
    case "unauthorized":
      return connection;
    default:
      return "connecting";
  }
}

/** The read source over the host's `scada:read` events; `start` picks the
 * command that begins a subscription. `onStream` gets the phase, and
 * the state behind it when a frame gave it. */
export function nativeReadSource(
  start: ReadStart,
  onStream?: (phase: ReadPhase, state?: StreamState) => void,
): ReadSource {
  return {
    subscribe(project: Project, begin: () => ReadDelivery) {
      const subscriptionId = crypto.randomUUID();
      const delivery = begin();
      onStream?.("preparing");
      let active = true;
      let unlisten: (() => void) | undefined;
      void (async () => {
        try {
          const stop = await listen<ReadPacket>("scada:read", (event) => {
            if (active && event.payload.subscriptionId === subscriptionId) {
              const accepted = delivery.receive(event.payload.update);
              // A frame that was not accepted can have any shape: only an
              // accepted one is read.
              const state = accepted
                ? streamState(event.payload.update as ReadUpdate)
                : undefined;
              onStream?.(
                state
                  ? acceptedPhase(start === runtimeReadStart, state)
                  : "invalid",
                state,
              );
            }
          });
          if (!active) {
            stop();
            return;
          }
          unlisten = stop;
          const [command, args] = start(project, subscriptionId);
          await enqueueRead(() => invoke(command, args));
        } catch (error) {
          if (active) {
            delivery.fail();
            onStream?.(
              error === "unauthorized" ||
                (error instanceof Error && error.message === "unauthorized")
                ? "unauthorized"
                : "startFailed",
            );
          }
        }
      })();
      return () => {
        active = false;
        unlisten?.();
        delivery.close();
        void enqueueRead(() =>
          invoke("hub_read_stop", { subscriptionId }),
        ).catch(() => {});
      };
    },
  };
}

/** Editor's sources: reads with the shown Project, and the tag catalog. */
export function nativeSources(
  onStream?: (phase: ReadPhase, state?: StreamState) => void,
): {
  readSource: ReadSource;
  catalogSource: CatalogSource;
} {
  return {
    readSource: nativeReadSource(editorReadStart, onStream),
    catalogSource: {
      subscribe(project: Project, begin: () => CatalogDelivery) {
        const delivery = begin();
        let active = true;
        void invoke("hub_catalog", { projectJson: JSON.stringify(project) })
          .then((view) => {
            if (active) delivery.receive(view);
          })
          .catch(() => {
            if (active) delivery.fail();
          });
        return () => {
          active = false;
          delivery.close();
        };
      },
    },
  };
}
