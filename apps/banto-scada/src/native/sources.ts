import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Project } from "../lib/project";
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

/** The read source over the host's `scada:read` events; `start` picks the
 * command that begins a subscription. `onStream` gets the phase in words, and
 * the state behind it when a frame gave it. */
export function nativeReadSource(
  start: ReadStart,
  onStream?: (phase: string, state?: StreamState) => void,
): ReadSource {
  return {
    subscribe(project: Project, begin: () => ReadDelivery) {
      const subscriptionId = crypto.randomUUID();
      const delivery = begin();
      onStream?.("購読準備");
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
              const phase = state?.connection;
              const why = state?.lastError;
              onStream?.(
                !accepted
                  ? "表示データを検証できません"
                  : // Runtime reads through scada-server (PR-R3): without
                    // values, say why (server or its Hub not reached).
                    start === runtimeReadStart &&
                      why &&
                      phase !== "live" &&
                      phase !== "unbound"
                    ? reasonText(why)
                    : start === runtimeReadStart && idle(state)
                      ? "表示するタグなし"
                      : ({
                          live: "受信中",
                          stopped: "停止",
                          unbound: "タグ待ち",
                          unauthorized: "認証が必要",
                        }[phase ?? ""] ?? "接続中"),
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
                ? "認証が必要"
                : "購読開始失敗",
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
  onStream?: (phase: string, state?: StreamState) => void,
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
