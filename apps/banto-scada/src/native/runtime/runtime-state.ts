import type { AssetStore } from "../../lib/image-assets";
import type { DisplayLocale } from "../../lib/localization.svelte";
import * as m from "../../lib/paraglide/messages.js";
import type { Project } from "../../lib/project";
import { readProjectFile } from "../../lib/project-package";
import { expandProject } from "../../lib/screen-template";
import { unframe, type RawInvoke } from "../project-file";

/**
 * The words and the startup reads of the Runtime window (Runtime mode design
 * §6, §7). Pure except `loadRuntimeProject`, which takes `invoke`.
 */

/** `runtime_alarm_status` (`AlarmDefinitionMatch`, design §6-3). */
export type AlarmDefinitionMatch =
  "notApplied" | "otherProject" | "differs" | "same";

/** The top bar's notice for the alarm definitions; none when they match. */
export function alarmDefinitionNotice(
  match: unknown,
  locale: DisplayLocale = "ja",
): string | null {
  const say = { locale };
  switch (match) {
    case "notApplied":
      return m.alarm_definitions_not_applied({}, say);
    case "otherProject":
      return m.alarm_definitions_other_project({}, say);
    case "differs":
      return m.alarm_definitions_differ({}, say);
    case "same":
      return null;
    default:
      return m.alarm_definitions_unknown({}, say);
  }
}

export interface HubStatus {
  state: string;
  tagCount?: number;
  cause?: string;
}

export interface RuntimeHubView {
  connected: boolean;
  /** Needs Editor to (re)connect once: no input field in Runtime. */
  needsEditor: boolean;
  tagCount: number;
  text: string;
}

/** What is known of the Hub: nothing yet (`none`), the answer of
 * `runtime_hub_connect`, or what it threw. `refused` and `expired` come from
 * the read: the Hub refuses the server's key, or this window's own. */
export type HubOutcome =
  | { ok: true; status: HubStatus }
  | { ok: false; error: unknown }
  | "none"
  | "refused"
  | "expired";

const notConnected = (text: string, needsEditor = false): RuntimeHubView => ({
  connected: false,
  needsEditor,
  tagCount: 0,
  text,
});

/** {@link HubOutcome} in words. */
export function runtimeHubView(
  outcome: HubOutcome,
  locale: DisplayLocale = "ja",
): RuntimeHubView {
  const say = { locale };
  if (outcome === "none") return notConnected(m.hub_not_connected_yet({}, say));
  if (outcome === "expired") return notConnected(m.hub_read_expired({}, say));
  // The same as at a start with a refused key.
  if (outcome === "refused")
    return notConnected(m.hub_reconnect_in_editor({}, say), true);
  if (outcome.ok) {
    const { status } = outcome;
    const connected = status.state === "connected";
    return {
      connected,
      needsEditor: false,
      tagCount: connected ? (status.tagCount ?? 0) : 0,
      text: connected
        ? m.hub_connected_title({ count: status.tagCount ?? 0 }, say)
        : m.hub_state(
            {
              state: `${status.state}${status.cause ? ` / ${status.cause}` : ""}`,
            },
            say,
          ),
    };
  }
  const { error } = outcome;
  if (
    typeof error === "object" &&
    error !== null &&
    (error as { reason?: unknown }).reason === "reconnectInEditor"
  )
    return runtimeHubView("refused", locale);
  return notConnected(
    m.hub_failed(
      {
        detail:
          typeof error === "string" ? m.hub_detail({ detail: error }, say) : "",
      },
      say,
    ),
  );
}

/** Whether the Hub refuses the key scada-server reads with, after one frame of
 * the read. The refusal holds through the server's retries until values can
 * be read again, which here means the Hub took the same key again: a key
 * Editor issues needs Runtime opened anew (one process per computer, and the
 * server keeps the key it was given at the start). */
export function hubKeyRefused(
  refused: boolean,
  state: { connection?: string; lastError?: string | null } | undefined,
): boolean {
  if (state?.connection === "live" || state?.connection === "unbound")
    return false;
  return refused || state?.lastError === "hub_key_invalid";
}

/** Why the startup Project is not shown, in words (design §6-1). */
export function projectFailureText(
  reason: unknown,
  locale: DisplayLocale = "ja",
): string {
  switch (reason) {
    case "unreadable":
      return m.bar_project_unreadable({}, { locale });
    case "invalidFormat":
      return m.bar_project_invalid({}, { locale });
    default:
      return m.bar_project_failed({}, { locale });
  }
}

export type RuntimeProject =
  | {
      status: "opened";
      fileName: string;
      projectDigest: string;
      project: Project;
      store: AssetStore;
    }
  | { status: "failed"; fileName: string; reason: string };

/** Reads the host's startup Project (`runtime_project`) the way Editor reads
 * an opened file (`readProjectFile`): JSON and the package format. */
export async function loadRuntimeProject(
  invoke: RawInvoke,
): Promise<RuntimeProject> {
  let header: any, body: Uint8Array;
  try {
    const answer = await invoke("runtime_project");
    ({ header, body } = unframe(
      answer instanceof ArrayBuffer
        ? new Uint8Array(answer)
        : new Uint8Array(answer as ArrayLike<number>),
    ));
  } catch {
    return { status: "failed", fileName: "", reason: "unavailable" };
  }
  const fileName = typeof header?.fileName === "string" ? header.fileName : "";
  if (header?.status !== "opened")
    return {
      status: "failed",
      fileName,
      reason: String(header?.reason ?? "unavailable"),
    };
  try {
    const { project, store } = await readProjectFile(
      new Blob([body as BlobPart]),
    );
    return {
      status: "opened",
      fileName,
      projectDigest: String(header.projectDigest ?? ""),
      // Runtime は編集しないので、画面のひな形（#536）を展開した Project だけを持つ。
      project: expandProject(project),
      store,
    };
  } catch {
    return { status: "failed", fileName, reason: "invalidFormat" };
  }
}
