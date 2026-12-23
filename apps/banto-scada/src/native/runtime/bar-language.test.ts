import { expect, it } from "vitest";
import { tagEntryBadge } from "../../lib/tagout-list";
import type { TagoutSnapshot } from "../../lib/tagout";
import { reasonText } from "../../lib/operation";
import { automationBadge } from "../automation/automations";
import { pairingsWaitingText } from "../server/pairing-approval";
import {
  hubLinkText,
  serverBadge,
  serverReasonText,
  type TerminalServerStatus,
} from "../server/server-status";
import { readPhaseText, type ReadPhase } from "../sources";
import { writeBadge, type OperationKeyStatus } from "./operation-settings";
import {
  runtimeRecordingBadge,
  type RuntimeRecordingView,
} from "./recording-status";
import {
  alarmDefinitionNotice,
  projectFailureText,
  runtimeHubView,
} from "./runtime-state";

const japanese = /[ぁ-んァ-ヶ一-龠]/;
const server = (value: object) => value as unknown as TerminalServerStatus;
const embedded = (state: string) =>
  server({ state: "embedded", server: { hub: { state } } });
const shared = (writer?: string) =>
  server({ mode: "shared", state: "connected", server: { writer } });
const key = (
  state: string,
  keyEndpoint: string | null = "http://h",
  hubEndpoint = "http://h",
) =>
  ({
    status: { keyEndpoint, hubEndpoint, write: { state } },
  }) as unknown as { status: OperationKeyStatus };

it("gives every status of the top bar in English, with no Japanese left", () => {
  const phases: ReadPhase[] = [
    "preparing",
    "invalid",
    "live",
    "stopped",
    "unbound",
    "unauthorized",
    "connecting",
    "startFailed",
    "noTags",
  ];
  const recordings = [
    { state: "signedOut" },
    { state: "loading" },
    { state: "unavailable" },
    ...[
      "recording",
      "attention",
      "stopped",
      "interrupted",
      "unconfigured",
      "unknown",
    ].map((state) => ({
      state: "observed",
      inspectedAtMs: 0,
      summary: { state, label: "記録", detail: "記録", variant: "neutral" },
    })),
  ] as RuntimeRecordingView[];
  const tags = [
    { kind: "loading" },
    { kind: "failed", error: "unreachable" },
    ...[[], [{}]].map((list) => ({
      kind: "loaded",
      tracking: true,
      rereading: false,
      list: { tagout: { state: "ready" }, tags: list },
    })),
  ] as unknown as TagoutSnapshot[];
  const down = [
    "not_connected",
    "not_registered",
    "certificate_mismatch",
    "server_stopped",
    "something_new",
    "",
  ].map((reason) => server({ state: "disconnected", reason }));
  const shown: unknown[] = [
    ...phases.map((phase) => readPhaseText(phase, undefined, "en")),
    readPhaseText("reason", { lastError: "hub_unreachable" }, "en"),
    readPhaseText("reason", { lastError: "something_new" }, "en"),
    ...(
      [
        "none",
        "refused",
        "expired",
        { ok: true, status: { state: "connected", tagCount: 3 } },
        { ok: true, status: { state: "failed", cause: "timeout" } },
        { ok: false, error: "transport" },
        { ok: false, error: {} },
      ] as const
    ).map((outcome) => runtimeHubView(outcome, "en")),
    ...recordings.map((view) => runtimeRecordingBadge(view, "en")),
    ...tags.map((snapshot) => tagEntryBadge(snapshot, "en")),
    ...[
      undefined,
      { error: "record_failed" },
      { error: "x" },
      key("ready"),
      key("ready", null),
      key("ready", "http://other"),
      key("stopped"),
      key("key_invalid"),
    ].map((view) => writeBadge(view, undefined, "en")),
    ...["ready", "no_writer", undefined].map((writer) =>
      writeBadge(key("ready"), shared(writer), "en"),
    ),
    writeBadge(
      key("ready"),
      server({ mode: "shared", state: "disconnected" }),
      "en",
    ),
    serverBadge(null, true, "en"),
    serverBadge(null, false, "en"),
    ...[
      embedded("connected"),
      embedded("unreachable"),
      embedded("key_invalid"),
      shared("ready"),
      server({ state: "failed", reason: "already_running" }),
      ...down,
    ].map((status) => [
      serverBadge(status, false, "en"),
      serverReasonText(status, "en"),
      hubLinkText(status, "en"),
    ]),
    pairingsWaitingText(2, false, "en"),
    pairingsWaitingText(2, true, "en"),
    automationBadge({ kind: "failed", reason: "読めません" } as never, "en"),
    ...["notApplied", "otherProject", "differs", "x"].map((match) =>
      alarmDefinitionNotice(match, "en"),
    ),
    ...["unreadable", "invalidFormat", "x"].map((reason) =>
      projectFailureText(reason, "en"),
    ),
  ];
  for (const text of shown) expect(JSON.stringify(text)).not.toMatch(japanese);
});

it("stays Japanese without a language, as in Editor", () => {
  expect(readPhaseText("live")).toBe("受信中");
  expect(reasonText("hub_unreachable")).toBe("server から Hub に届きません");
  expect(serverBadge(null, false).label).toBe("server: 確認中");
  expect(writeBadge(undefined).label).toBe("書込み: 確認中");
  expect(runtimeRecordingBadge({ state: "loading" }).label).toBe(
    "記録: 確認中",
  );
});
