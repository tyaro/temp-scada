import { expect, test, type Page } from "@playwright/test";
import sample from "../examples/read-presentation.project.json" with { type: "json" };
import fixtures from "../examples/read-display-cases.json" with { type: "json" };
import rawCases from "../examples/history-query-cases.json" with { type: "json" };
import { japaneseIn } from "./helpers/japanese";

/**
 * The Runtime window (Runtime mode design §6, §9 O0b) against a mock host
 * with the wire shapes of `runtime.rs` / `main.rs` / `app_mode.rs`.
 */
interface RuntimeHostOptions {
  project?: "opened" | "unreadable" | "invalidBody" | "noScreen" | "noTags";
  hub?: "connected" | "reconnectInEditor";
  alarm?: "notApplied" | "otherProject" | "differs" | "same";
  /** `failOnce`: the first `runtime_read_start` fails, later ones succeed. */
  readStart?: "ok" | "failOnce";
  /** `setup`: initial setup with no administrator account yet. */
  auth?: "operational" | "setup" | "transitioning";
  /** The account logged in at the start; `auth_login` takes any name then. */
  person?: string;
  /**
   * `auth_resolve`'s `mayOperate` (the host's `may_operate`, the tag dialog's
   * gate in operation; tagout-operator-identity §7). Defaults to `true`.
   */
  mayOperate?: boolean;
  /** What `recording_status` answers: no applied plan, or recording. */
  recording?: "unconfigured" | "running";
  /** `blocked`: listening to `alarm_changed` fails until the test sets `alarmListenBlocked = false`. */
  alarmListen?: "ok" | "blocked";
  /**
   * What `operation_view` answers (operation stage 3, O3c-1): the product's
   * `hub_unsupported`, or writable in the initializing phase. Either way the
   * Project gets the `write` definitions of `operationProject`.
   */
  operation?: "hubUnsupported" | "ready";
  /** The pump Symbol's `current` and `running` Texts get `press: "write"` (#312 W1b). */
  pressWrite?: boolean;
  /** The pump Symbol gets a `running` switch (#312 W2b). */
  switchShape?: boolean;
  /** The screen gets a table whose cell writes the pump's `current` (#312 W3b). */
  tableCell?: boolean;
  /** The screen gets a selectable table with a batch action on the pump's `running`. */
  batchTable?: boolean;
  /** The screen gets the list of the operation history (eventList S4b). */
  operationList?: boolean;
  /** What `server_status` answers (S9b-2b); an embedded local server by default. */
  server?: Record<string, unknown>;
  /**
   * The read frame's `hub` (§7.1 の 7) of the values `runtime_read_start`
   * delivers when `operation` is set ([`READ_HUB`] by default). `null`
   * delivers nothing: the read stays pending and no confirmation opens.
   */
  readHub?: { instanceId: string; hubId: string; generation: number } | null;
  /** #480 P6b-5b: the provisional Engine's gate (`server_alarm_snapshot.gate`). */
  gate?: Record<string, unknown>;
  /** #480 P6b-5b: the server's alarm source this terminal heard. */
  alarmSource?: "provisional" | "alarmServer";
  /**
   * #480 P6b-5c: the server PC's gate the server delivered
   * (`server_alarm_snapshot.status.provisionalGate`).
   */
  deliveredGate?: Record<string, unknown>;
}

/** The server and Hub the values are read from (the embedded server's start). */
const READ_HUB = {
  instanceId: "0190a0b0-0000-7000-8000-000000000002",
  hubId: "0b1f9c1e-5d5a-4d57-8f0e-3b1a2c4d5e6f",
  generation: 1,
};

const SERVER_EMBEDDED = {
  mode: "local",
  state: "embedded",
  server: {
    serviceId: "0190a0b0-0000-7000-8000-000000000001",
    instanceId: "0190a0b0-0000-7000-8000-000000000002",
    version: "0.37.0",
    uptimeMs: 62 * 60_000,
    phase: "commissioning",
    listen: [],
  },
  lan: {
    enabled: true,
    address: "0.0.0.0",
    port: 8740,
    url: "https://0.0.0.0:8740",
    certificateFingerprint: Array(32).fill("AB").join(":"),
  },
};

async function mockRuntimeHost(page: Page, options: RuntimeHostOptions = {}) {
  await page.addInitScript(
    ({ options, projectJson, historyResult, readUpdate }) => {
      const callbacks = new Map<number, (event: unknown) => void>();
      const listeners = new Map<number, { event: string; handler: number }>();
      let nextId = 0;
      const host = {
        calls: [] as string[],
        writes: [] as Record<string, unknown>[],
        batches: [] as Record<string, unknown>[],
        latest: null as null | Record<string, unknown>,
        /** Overrides what `operation_view` answers in `blocked` when set. */
        operationBlocked: undefined as undefined | null | string,
        /** Milliseconds `operation_view` takes to answer. */
        viewDelayMs: 0,
        /** A row's own `blocked` in `operation_view` (`condition_not_met`, #311 F4a). */
        slotBlocked: {} as Record<string, string | null>,
        person: options.person as string | undefined,
        authSeq: 1,
        /** Each person's own display language (#607 L4b-2). */
        languages: {} as Record<string, string | null>,
        /** A row's tag in `operation_view` (`tagged_out` before the confirmation, #315 T2b). */
        slotTaggedOut: {} as Record<string, Record<string, unknown>>,
        /** `tagUnknownCause` of `operation_view` (#315 T2b 3a). */
        viewTagUnknownCause: null as null | string,
        /** `operation_write` rejects without an answer (a lost IPC answer). */
        writeLost: false,
        /** Milliseconds `operation_write` takes to answer (a held answer). */
        writeDelayMs: 0,
        /** The outcome `operation_write` answers (`ok` unless set). */
        writeOutcome: "ok" as string,
        writeReason: null as null | string,
        /** The tag `operation_write` adds to a `tagged_out` (#315 T2b). */
        writeTaggedOut: null as null | Record<string, unknown>,
        /** The write key and the write state (`operation_key_status`, O2c-4a). */
        keyStatus: {
          keyEndpoint: null as null | string,
          hubEndpoint: "http://127.0.0.1:8722" as null | string,
          write: {
            state: "ready" as string,
            changedAtMs: null as null | number,
          },
          minIntervalMs: 0,
          retention: { days: 365, count: 100_000 },
        },
        /** What `operation_record_size` answers (O4a). */
        recordSize: {
          rowCount: 2,
          oldestRequestedAtMs: Date.UTC(2026, 0, 2) as null | number,
        },
        /** How many times `operation_record_size` was asked. */
        recordSizeCalls: 0,
        /** Secrets `operation_key_register` received. */
        keySecrets: [] as string[],
        /** When set, the three key changes reject with this reason. */
        keyRefusal: null as null | string,
        /** The requests `operation_history` received (O4b). */
        histories: [] as Record<string, unknown>[],
        /** Milliseconds `operation_key_status` takes to answer. */
        keyStatusDelayMs: 0,
        /** The server's tags (`tagout_list`, #315 T3b). */
        tags: [] as Record<string, any>[],
        /** When set, the tag-out commands reject with this code. */
        tagoutError: null as null | string,
        /** The state `tagout_list` answers (#315 T4a). */
        tagoutState: { state: "ready" } as Record<string, unknown>,
        /** 一覧の応答を止める（#494 オーナー）。解くまで tagout_list は答えない。 */
        tagoutHold: null as Promise<void> | null,
        /** 掛け外しの応答を止める（#502 オーナー）。解くまで tagout_place・tagout_remove は答えない。 */
        tagoutChangeHold: null as Promise<void> | null,
        /** The rows `tagout_history` answers, newest first (#315 T4c). */
        tagHistory: [] as Record<string, unknown>[],
        /** Overrides what `server_status` answers when set. */
        server: null as null | Record<string, unknown>,
        /** When set, `operation_history` answers these rows (newest first); a write adds one. */
        operationRows: null as null | Record<string, any>[],
        /** When set, `operation_history` rejects with this. */
        operationHistoryError: null as null | string,
        /** When set, `tagout_history` rejects with this code. */
        tagHistoryError: null as null | string,
        /** The limits `tagout_history` received. */
        tagHistoryLimits: [] as number[],
        /** `server_automations` (S10b A3-2); `null` is a shared terminal's. */
        automations: null as null | Record<string, any>,
        /** When set, the automations' commands reject with this. */
        automationError: null as unknown,
        /** The same, of `server_automations` alone. */
        automationStatusError: null as unknown,
        /** Holds the answers of `server_automations` until it is resolved. */
        automationHold: null as null | Promise<void>,
        /** The rows `server_automation_runs` answers, newest first. */
        automationRuns: [] as Record<string, unknown>[],
        /** What `server_automation_batch` answers, by run. */
        automationBatches: {} as Record<string, unknown>,
        /** What `server_automation_batches` answers. */
        automationQueued: { held: [], first: [] } as Record<string, any[]>,
        /** What the lists of the database answer, by command; a function is
         * asked with the arguments. */
        datasets: {} as Record<string, unknown>,
        datasetCalls: [] as unknown[],
        /** The changes of the automations received. */
        automationChanges: [] as unknown[],
        seq: 1,
        starts: [] as Record<string, unknown>[],
        acks: [] as unknown[],
        alarmListenBlocked: options.alarmListen === "blocked",
        alarm: {
          monitored: { projectId: options.projectId },
          applied: {
            projectId: options.projectId,
            projectRevision: 1,
            appliedAtMs: 1,
            displays: {
              "cond-a": {
                name: "T-01 温度 H",
                message: "温度 高",
                severity: "high",
                limitLabel: null,
              },
            },
          },
          engine: {
            session: { id: "session-1", generation: 1 },
            seq: 10,
            unavailable: null,
            conditions: {
              "cond-a": {
                active: true,
                occurrence: "occ-1",
                recurrence: 0,
                acked: false,
                timer: null,
                unavailable: null,
                reportedUnavailable: null,
                orderKey: { generation: 1, seq: 1 },
                occurredAtMs: Date.UTC(2026, 10, 17, 0, 0, 1),
                observation: null,
              },
            },
          },
          status: "running",
          pendingConditionChanges: false,
          pendingDisplayChanges: false,
          pendingUnknown: false,
          historyWriteFailure: null,
          rereadFailure: null,
          buzzer: "quiet",
        } as any,
        /** While true, `alarm_snapshot` answers only when `releaseSnapshots()` is called. */
        holdSnapshots: false,
        unblockListenOnAck: false,
        heldSnapshots: [] as (() => void)[],
        releaseSnapshots() {
          const held = host.heldSnapshots.splice(0);
          for (const release of held) release();
        },
        gate: (options.gate ?? null) as unknown,
        deliveredGate: (options.deliveredGate ?? null) as unknown,
        recheckAnswer: null as unknown,
        emit(event: string, payload: unknown) {
          for (const listener of listeners.values())
            if (listener.event === event)
              callbacks.get(listener.handler)?.({ event, id: 1, payload });
        },
      };
      Object.assign(window, { __runtimeHost: host });
      Object.assign(window, {
        __TAURI_EVENT_PLUGIN_INTERNALS__: {
          unregisterListener(_event: string, eventId: number) {
            listeners.delete(eventId);
          },
        },
      });
      const encoder = new TextEncoder();
      function frame(header: unknown, body: Uint8Array): ArrayBuffer {
        const json = encoder.encode(JSON.stringify(header));
        const out = new Uint8Array(4 + json.length + body.length);
        new DataView(out.buffer).setUint32(0, json.length, true);
        out.set(json, 4);
        out.set(body, 4 + json.length);
        return out.buffer;
      }
      Object.defineProperty(window, "__TAURI_INTERNALS__", {
        value: {
          metadata: {
            currentWindow: { label: "main" },
            currentWebview: { windowLabel: "main", label: "main" },
          },
          transformCallback(callback: (event: unknown) => void) {
            const id = ++nextId;
            callbacks.set(id, callback);
            return id;
          },
          async invoke(command: string, args?: Record<string, any>) {
            host.calls.push(command);
            switch (command) {
              case "plugin:event|listen": {
                if (args!.event === "alarm_changed" && host.alarmListenBlocked)
                  throw "listenFailed";
                const id = ++nextId;
                listeners.set(id, {
                  event: args!.event,
                  handler: args!.handler,
                });
                return id;
              }
              case "plugin:event|unlisten":
              case "plugin:window|set_title":
                return null;
              case "app_mode":
                return "runtime";
              case "runtime_project": {
                const kind = options.project ?? "opened";
                if (kind === "unreadable")
                  return frame(
                    {
                      status: "failed",
                      fileName: "plant.json",
                      reason: "unreadable",
                      detail: "os error 2",
                    },
                    new Uint8Array(),
                  );
                return frame(
                  {
                    status: "opened",
                    fileName: "plant.json",
                    projectDigest: "00",
                  },
                  encoder.encode(kind === "invalidBody" ? "{}" : projectJson),
                );
              }
              case "operation_view": {
                if (host.viewDelayMs)
                  await new Promise((done) =>
                    setTimeout(done, host.viewDelayMs),
                  );
                const ready = options.operation === "ready";
                return {
                  projectId: options.projectId,
                  projectDigest: "00",
                  blocked:
                    host.operationBlocked !== undefined
                      ? host.operationBlocked
                      : ready
                        ? null
                        : "hub_unsupported",
                  ...(host.viewTagUnknownCause
                    ? { tagUnknownCause: host.viewTagUnknownCause }
                    : {}),
                  phase: ready ? "initializing" : "operational",
                  slots: ["running", "current"].map((slot) => ({
                    slot,
                    latest: slot === "running" ? host.latest : null,
                    blocked: host.slotBlocked[slot] ?? null,
                    ...(host.slotTaggedOut[slot]
                      ? { taggedOut: host.slotTaggedOut[slot] }
                      : {}),
                  })),
                };
              }
              case "operation_history": {
                // Two pages: the first says where the second starts.
                const request = args!.request as Record<string, unknown>;
                host.histories.push(request);
                if (host.operationHistoryError)
                  throw host.operationHistoryError;
                const row = (seq: number, patch: Record<string, unknown>) => ({
                  seq,
                  id: `row-${seq}`,
                  state: "finished",
                  outcome: "ok",
                  reason: null,
                  requestedAtMs: Date.UTC(2026, 10, 20, 0, 0, seq),
                  finishedAtMs: Date.UTC(2026, 10, 20, 0, 0, seq) + 250,
                  tag: "Line1.P101.Run",
                  value: true,
                  auditId: 900 + seq,
                  user: "未ログイン",
                  equipmentId: "0199f700-0000-7000-8000-000000000002",
                  equipmentCode: "P-101",
                  slot: "running",
                  input: null,
                  repeatCount: 1,
                  ...patch,
                });
                if (host.operationRows) {
                  const limit = (request.limit as number) ?? 500;
                  const rows = host.operationRows.map((patch) =>
                    row(patch.seq, patch),
                  );
                  return {
                    projectId: options.projectId,
                    rows: rows.slice(0, limit),
                    nextBeforeSeq:
                      rows.length > limit ? rows[limit - 1].seq : null,
                  };
                }
                return request.beforeSeq === undefined
                  ? {
                      projectId: options.projectId,
                      rows: [
                        row(12, {}),
                        row(11, {
                          outcome: "refused",
                          reason: "phase_unavailable",
                          auditId: null,
                          repeatCount: 3,
                        }),
                      ],
                      nextBeforeSeq: 11,
                    }
                  : {
                      projectId: options.projectId,
                      rows: [
                        row(4, {
                          state: "unrecorded",
                          outcome: null,
                          finishedAtMs: null,
                          auditId: null,
                        }),
                      ],
                      nextBeforeSeq: null,
                    };
              }
              case "operation_key_status": {
                // The answer is the state when asked, however late it arrives.
                const answer = structuredClone(host.keyStatus);
                if (host.keyStatusDelayMs)
                  await new Promise((done) =>
                    setTimeout(done, host.keyStatusDelayMs),
                  );
                return answer;
              }
              case "operation_record_size":
                host.recordSizeCalls++;
                return structuredClone(host.recordSize);
              case "operation_key_register":
              case "operation_key_delete":
              case "operation_write_resume":
              case "operation_min_interval_set":
              case "operation_retention_set": {
                if (host.keyRefusal) throw host.keyRefusal;
                const status = host.keyStatus;
                if (command === "operation_min_interval_set") {
                  status.minIntervalMs = args!.minIntervalMs as number;
                  return structuredClone(status);
                }
                if (command === "operation_retention_set") {
                  status.retention = {
                    days: args!.retentionDays as number,
                    count: args!.retentionCount as number,
                  };
                  return structuredClone(status);
                }
                if (command === "operation_key_register") {
                  host.keySecrets.push(args!.secret as string);
                  status.keyEndpoint = status.hubEndpoint;
                  status.write = { state: "ready", changedAtMs: 1 };
                } else if (command === "operation_key_delete") {
                  status.keyEndpoint = null;
                } else if (status.write.state === "stopped") {
                  status.write = { state: "ready", changedAtMs: 2 };
                }
                return structuredClone(status);
              }
              case "operation_write": {
                host.writes.push(structuredClone(args!.request));
                if (host.writeLost) throw new Error("the answer was lost");
                // 結果は受けた時点の設定で返す（遅い応答の間に次の要求の設定を替えられる）。
                const outcome = host.writeOutcome,
                  reason = host.writeReason;
                if (host.writeDelayMs)
                  await new Promise((done) =>
                    setTimeout(done, host.writeDelayMs),
                  );
                host.operationRows?.unshift({
                  seq: (host.operationRows[0]?.seq ?? 0) + 1,
                });
                host.latest = {
                  id: `record-${host.writes.length}`,
                  state: "finished",
                  outcome,
                  reason,
                  requestedAtMs: Date.UTC(2026, 10, 19, 1, 2, 3),
                  finishedAtMs: Date.UTC(2026, 10, 19, 1, 2, 4),
                  tag: "Plant.Run",
                  value: true,
                  auditId: 42,
                };
                return {
                  outcome,
                  reason,
                  tag: "Plant.Run",
                  value: true,
                  auditId: 42,
                  recordId: host.latest.id,
                  unrecorded: false,
                  ...(host.writeTaggedOut
                    ? { taggedOut: host.writeTaggedOut }
                    : {}),
                };
              }
              case "operation_write_batch": {
                host.batches.push(JSON.parse(JSON.stringify(args!.request)));
                return {
                  reason: null,
                  stoppedAt: null,
                  rows: (args!.request.rows as { row: number }[]).map(
                    ({ row }) => ({
                      row,
                      outcome: "ok",
                      reason: null,
                      tag: "Plant.Run",
                      value: true,
                      auditId: 43,
                      recordId: `batch-${row}`,
                      unrecorded: false,
                    }),
                  ),
                };
              }
              case "runtime_hub_connect":
                if (options.hub === "reconnectInEditor")
                  throw {
                    reason: "reconnectInEditor",
                    status: { state: "notConfigured" },
                  };
                return { state: "connected", tagCount: 3 };
              case "runtime_read_start":
                host.starts.push(args!);
                if (
                  options.readStart === "failOnce" &&
                  host.starts.length === 1
                )
                  throw "hub_unavailable";
                // The values read through the server, with its start, Hub
                // and generation (§7.1 の 7): a confirmation binds to them.
                if (readUpdate)
                  setTimeout(() =>
                    host.emit("scada:read", {
                      subscriptionId: (args as any).subscriptionId,
                      update: structuredClone(readUpdate),
                    }),
                  );
                return null;
              case "hub_read_stop":
                return null;
              case "runtime_alarm_status":
                return options.alarm ?? "same";
              // The alarm commands Runtime may use (Runtime mode design §5).
              case "alarm_snapshot":
                if (host.holdSnapshots)
                  return new Promise((resolve) =>
                    host.heldSnapshots.push(() =>
                      resolve(structuredClone(host.alarm)),
                    ),
                  );
                return structuredClone(host.alarm);
              case "alarm_ack": {
                host.acks.push(structuredClone(args!.items));
                if (host.unblockListenOnAck) host.alarmListenBlocked = false;
                for (const item of args!.items)
                  host.alarm.engine.conditions[item.conditionId].acked = true;
                host.alarm.engine.seq += 10;
                return args!.items.map((item: any) => ({
                  conditionId: item.conditionId,
                  result: { kind: "accepted" },
                }));
              }
              case "alarm_history":
                return [];
              case "alarm_settings_get":
                return {
                  retention: { kind: "days", days: 365, count: 1_000_000 },
                  reread: {
                    intervalSec: 10,
                    timeoutSec: 5,
                    failureLimitSec: 30,
                    reconnectFailures: 3,
                  },
                  sound: { kind: "default" },
                  soundFallback: null,
                  warnings: [],
                  retentionStatus: null,
                };
              case "runtime_history_context":
                return {
                  version: 3,
                  kind: "historyContext",
                  contextId: "applied:1",
                  historianNamespace: "historian:test",
                  projectId: options.projectId,
                  projectRevision: 1,
                  series: [
                    {
                      seriesId: "number",
                      label: "温度",
                      liveUnavailable: "recorderStopped",
                    },
                  ],
                };
              case "history_query": {
                const result = structuredClone(historyResult);
                result.query = structuredClone(args!.query);
                result.series = args!.query.seriesIds.map((id: string) =>
                  result.series.find((row: any) => row.seriesId === id),
                );
                return result;
              }
              case "history_cancel":
                return null;
              case "runtime_recording_context":
                return {
                  version: 1,
                  kind: "recordingManagementContext",
                  contextId: "host:test",
                  projectId: options.projectId,
                  projectRevision: 1,
                  deploymentId: "deployment:test",
                  storeId: "store:test",
                  historianNamespace: "historian:test",
                };
              case "recording_status": {
                const running = options.recording === "running";
                const plan = {
                  version: 1,
                  kind: "recordingPlan",
                  planId: "plan-a",
                  revision: 1,
                  enabled: true,
                  group: {
                    groupId: "group",
                    hubRef: "hub",
                    periodMs: 1000,
                    members: [
                      {
                        memberId: "member-0",
                        externalName: "Plant.Number",
                        valueType: "number",
                      },
                    ],
                  },
                };
                return {
                  version: 1,
                  kind: "recordingInspectionResponse",
                  request: args!.request,
                  database: running
                    ? {
                        state: "available",
                        snapshotCommit: 6,
                        currentMappingRevision: 1,
                        currentRetentionAppliedRevision: 1,
                        applied: {
                          appliedRevision: 1,
                          commitVersion: 4,
                          desired: plan,
                          mappingRevision: 1,
                          retentionAppliedRevision: 1,
                        },
                        latestActivation: {
                          activationId: "activation:1",
                          appliedRevision: 1,
                          commitVersion: 5,
                          sessionId: "session:1",
                          state: "active",
                          committedThrough: 0,
                          endCommitVersion: null,
                        },
                        activeSessionId: "session:1",
                        activeRetentionJobId: null,
                        retentionFence: { cutoffMs: null, commitVersion: 0 },
                      }
                    : {
                        state: "available",
                        snapshotCommit: 0,
                        currentMappingRevision: null,
                        currentRetentionAppliedRevision: null,
                        applied: null,
                        latestActivation: null,
                        activeSessionId: null,
                        activeRetentionJobId: null,
                        retentionFence: { cutoffMs: null, commitVersion: 0 },
                      },
                  host: running
                    ? {
                        state: "observed",
                        observedAtMs: 1000,
                        runRef: "run:1",
                        sessionId: "session:1",
                        phase: "running",
                        stopRequested: false,
                        issue: "none",
                        cleanup: "unknown",
                        sourceShutdown: "unknown",
                        planRecoveryRequired: false,
                        retentionRearmRequired: false,
                        retentionJobPending: false,
                      }
                    : { state: "unknown" },
                  sdk: { state: "unknown" },
                };
              }
              case "auth_phase":
                return options.auth === "setup"
                  ? {
                      phase: "initializing",
                      authDisabled: true,
                      hasAdmin: false,
                    }
                  : options.auth === "transitioning"
                    ? {
                        phase: "transitioning",
                        authDisabled: true,
                        hasAdmin: true,
                      }
                    : {
                        phase: "operational",
                        authDisabled: true,
                        hasAdmin: true,
                      };
              case "server_datasets":
              case "server_dataset":
              case "server_dataset_page":
              case "server_dataset_export":
              case "server_dataset_export_rows":
              case "server_dataset_export_cancel": {
                host.datasetCalls.push([command, args]);
                const answer = host.datasets[command];
                return structuredClone(
                  (typeof answer === "function"
                    ? await answer(args)
                    : answer) ?? null,
                );
              }
              case "server_automations":
              case "server_automation_runs":
              case "server_automation_batch":
              case "server_automation_batches":
              case "server_automation_batch_resend":
              case "server_automation_batch_drop":
              case "server_automation_batches_move":
              case "server_automation_batch_sending_resume":
              case "server_automation_stop":
              case "server_automation_resume":
              case "server_automation_cleanup_retry": {
                if (!host.automations)
                  throw { code: "not_embedded", message: "" };
                if (host.automationError) throw host.automationError;
                if (command === "server_automations") {
                  if (host.automationStatusError)
                    throw host.automationStatusError;
                  const now = structuredClone(host.automations);
                  if (host.automationHold) await host.automationHold;
                  return now;
                }
                if (command === "server_automation_runs")
                  return structuredClone(host.automationRuns);
                if (command === "server_automation_batch")
                  return structuredClone(
                    host.automationBatches[args!.runId as string] ?? null,
                  );
                if (command === "server_automation_batches")
                  return structuredClone(host.automationQueued);
                host.automationChanges.push([command, args]);
                if (command === "server_automation_batches_move")
                  return { moved: 2, held: 0 };
                if (command.startsWith("server_automation_batch_")) {
                  if (command.endsWith("sending_resume"))
                    host.automations.batches.sending = { kind: "allowed" };
                  else {
                    host.automationQueued.held =
                      host.automationQueued.held.filter(
                        (row) => row.batch.runId !== args!.runId,
                      );
                    host.automations.batches.lines[0].held -= 1;
                  }
                  return null;
                }
                const id = args!.automationId;
                const stopped = host.automations.stopped as any[];
                if (command === "server_automation_stop") {
                  const row = {
                    automationId: id,
                    automationName: host.automations.applied.automations.find(
                      (a: any) => a.id === id,
                    ).name,
                    stopId: "stop-new",
                    stoppedAtMs: Date.now(),
                    starts: 0,
                    stoppedBy: "chief",
                  };
                  stopped.push(row);
                  return row;
                }
                if (command === "server_automation_resume") {
                  host.automations.stopped = stopped.filter(
                    (row) => row.automationId !== id,
                  );
                  return stopped.length !== host.automations.stopped.length;
                }
                host.automations.openExecutions = [];
                return null;
              }
              case "tagout_list":
                if (host.tagoutHold) await host.tagoutHold;
                if (host.tagoutError)
                  throw { code: host.tagoutError, message: "" };
                return { tagout: host.tagoutState, tags: [...host.tags] };
              case "tagout_history":
                host.tagHistoryLimits.push(args!.limit);
                if (host.tagHistoryError)
                  throw { code: host.tagHistoryError, message: "" };
                return [...host.tagHistory];
              case "tagout_place": {
                if (host.tagoutChangeHold) await host.tagoutChangeHold;
                // The dialog sends the user it opened for; the host refuses
                // another (#594 owner).
                if (args!.operator !== "none")
                  throw { code: "alarm_session_expired", message: "" };
                if (host.tagoutError)
                  throw { code: host.tagoutError, message: "" };
                const request = args!.request;
                const tag = {
                  id: `tag-${host.tags.length + 1}`,
                  projectId: request.projectId,
                  equipmentId: request.equipmentId,
                  equipmentCode: "P-101",
                  placedBy: "未ログイン",
                  placedAtMs: Date.now(),
                  placedFrom: { name: "server の端末" },
                  reason: request.reason,
                  targets: [],
                };
                host.tags.push(tag);
                host.emit("tagout_changed", null);
                return tag;
              }
              case "tagout_remove": {
                if (host.tagoutChangeHold) await host.tagoutChangeHold;
                // The dialog sends the user it opened for; the host refuses
                // another (#594 owner).
                if (args!.operator !== "none")
                  throw { code: "alarm_session_expired", message: "" };
                if (host.tagoutError)
                  throw { code: host.tagoutError, message: "" };
                const index = host.tags.findIndex(
                  (t) => t.id === args!.request.tagId,
                );
                if (index < 0) throw { code: "tag_changed", message: "" };
                const [removed] = host.tags.splice(index, 1);
                host.emit("tagout_changed", null);
                return removed;
              }
              case "server_status":
                return host.server ?? options.server;
              case "server_alarm_source":
                if (!options.alarmSource)
                  throw Error(`Unexpected native command: ${command}`);
                return options.alarmSource;
              case "server_alarm_snapshot":
                // Only the gates are read here (the feed stays provisional).
                if (!host.gate && !host.deliveredGate)
                  throw Error(`Unexpected native command: ${command}`);
                return {
                  source: options.alarmSource ?? null,
                  status: host.deliveredGate
                    ? {
                        alarmSource: options.alarmSource ?? "provisional",
                        provisionalGate: host.deliveredGate,
                      }
                    : null,
                  connected: false,
                  current: false,
                  awaiting: null,
                  error: null,
                  mirror: null,
                  buzzer: "quiet",
                  buzzerSound: null,
                  gate: host.gate ?? {
                    gate: "notConfigured",
                    switchPending: false,
                    reason: null,
                  },
                };
              case "server_alarm_gate_recheck":
                if (host.recheckAnswer) host.gate = host.recheckAnswer;
                host.emit("server_alarm_gate", host.gate);
                return host.gate;
              case "server_pairings":
                return [];
              case "server_terminals":
                return [
                  {
                    id: "0190a0b0-0000-7000-8000-0000000000bb",
                    name: "B 端末",
                    registeredAtMs: Date.now(),
                    revokedAtMs: null,
                    connections: 1,
                  },
                ];
              case "personal_language_get":
              case "personal_language_set":
                if (
                  args?.operator !== "local:" + host.person ||
                  args?.generation !== host.authSeq
                )
                  throw { code: "alarm_session_expired" };
                if (command === "personal_language_set")
                  host.languages[host.person!] = args.locale as string | null;
                return host.languages[host.person!] ?? null;
              case "auth_login":
                host.person = args?.username as string;
                return {
                  success: true,
                  error: null,
                  superseded: false,
                  seq: ++host.authSeq,
                };
              case "auth_logout":
                host.person = undefined;
                return { seq: ++host.authSeq };
              case "auth_resolve":
                if (options.person)
                  return {
                    identity: host.person
                      ? {
                          id: host.person,
                          name: host.person,
                          role: "viewer",
                          operatorKey: "local:" + host.person,
                          loginGeneration: host.authSeq,
                        }
                      : null,
                    kind: host.person ? "account" : null,
                    checked: host.authSeq,
                    current: host.authSeq,
                    stale: false,
                  };
                return {
                  identity: {
                    id: "local",
                    name: "ローカル",
                    role: options.auth ? "admin" : "viewer",
                    mayOperate: options.mayOperate ?? true,
                    // The auth-disabled local user is recorded as nobody
                    // (tagout-operator-identity §7).
                    operatorKey: "none",
                  },
                  kind: "local",
                  checked: 1,
                  current: 1,
                  stale: false,
                };
            }
            throw Error(`Unexpected native command: ${command}`);
          },
        },
      });
    },
    {
      options: {
        ...options,
        server: options.server ?? SERVER_EMBEDDED,
        projectId: sample.manifest.projectId,
      },
      projectJson: JSON.stringify(
        options.project === "noTags"
          ? {
              ...sample,
              equipment: [],
              equipmentTypes: [],
              screens: [
                {
                  ...sample.screens[0],
                  objects: sample.screens[0].objects.filter(
                    (o) => o.shape.type === "text" && !("binding" in o.shape),
                  ),
                },
              ],
            }
          : options.project === "noScreen"
            ? {
                ...sample,
                screens: [
                  {
                    ...sample.screens[0],
                    objects: sample.screens[0].objects.filter(
                      (o) =>
                        o.shape.type !== "navButton" &&
                        o.shape.type !== "screenView",
                    ),
                  },
                ],
                operatorFrame: { headerScreenId: sample.screens[0].id },
              }
            : options.operation
              ? operationProject(
                  options.pressWrite,
                  options.switchShape,
                  options.tableCell,
                  options.batchTable,
                  options.operationList,
                )
              : sample,
      ),
      historyResult: rawCases[0].expected as any,
      readUpdate:
        options.operation && options.readHub !== null
          ? {
              ...fixtures.find((item) => item.name === "good")!.update,
              hub: options.readHub ?? READ_HUB,
            }
          : null,
    },
  );
}

/** The sample with `write` on the motor type's slots (operation stage 3 §3). */
function operationProject(
  pressWrite = false,
  switchShape = false,
  tableCell = false,
  batchTable = false,
  operationList = false,
) {
  const project = structuredClone(sample) as any;
  if (operationList) {
    project.manifest.schemaVersion = project.manifest.minRuntimeVersion =
      "0.38.0";
    project.screens[0].objects.push({
      id: "0199f6ab-0000-7000-8000-0000000008d1",
      order: 995,
      x: 20,
      y: 540,
      width: 920,
      height: 240,
      rotation: 0,
      shape: {
        type: "eventList",
        source: "operationHistory",
        columns: [
          "time",
          "user",
          "terminal",
          "equipment",
          "operation",
          "value",
          "outcome",
          "reason",
          "repeat",
        ],
        style: { fontSize: 14 },
      },
    });
  }
  if (batchTable)
    project.screens[0].objects.push({
      id: "0199f6ab-0000-7000-8000-0000000008c2",
      order: 981,
      x: 30,
      y: 680,
      width: 300,
      height: 80,
      rotation: 0,
      fill: "#e5e7eb",
      shape: {
        type: "table",
        columns: [1, 2],
        rows: [1],
        cells: [
          [
            { text: "" },
            {
              text: "",
              equipmentSlot: {
                equipmentId: "0199f700-0000-7000-8000-000000000002",
                slotName: "running",
              },
            },
          ],
        ],
        style: { fontSize: 14, fontWeight: "normal", align: "center" },
        select: { column: 0 },
        actions: [{ label: "運転にする", slotName: "running", buttonIndex: 0 }],
      },
    });
  if (tableCell)
    project.screens[0].objects.push({
      id: "0199f6ab-0000-7000-8000-0000000008c1",
      order: 980,
      x: 30,
      y: 620,
      width: 240,
      height: 40,
      rotation: 0,
      fill: "#e5e7eb",
      shape: {
        type: "table",
        columns: [1, 1],
        rows: [1],
        cells: [
          [
            { text: "P-101 電流" },
            {
              text: "",
              equipmentSlot: {
                equipmentId: "0199f700-0000-7000-8000-000000000002",
                slotName: "current",
              },
              format: { decimals: 1 },
              press: "write",
            },
          ],
        ],
        style: { fontSize: 14, fontWeight: "normal", align: "center" },
      },
    });
  if (switchShape)
    project.symbols[0].objects.push({
      id: "0199f6ab-0000-7000-8000-0000000008b1",
      order: 20,
      x: 10,
      y: 60,
      width: 140,
      height: 32,
      rotation: 0,
      fill: "#e5e7eb",
      shape: {
        type: "switch",
        slotBinding: { slotName: "running" },
        direction: "row",
        style: { fontSize: 12, fontWeight: "normal" },
      },
    });
  if (pressWrite)
    for (const symbol of project.symbols)
      for (const child of symbol.objects)
        if (child.shape.slotBinding) child.shape.press = "write";
  for (const type of project.equipmentTypes)
    for (const slot of type.slots)
      if (slot.name === "running")
        slot.write = {
          label: "運転指令",
          buttons: [
            { label: "運転", value: true },
            { label: "停止", value: false },
          ],
        };
      else if (slot.name === "current")
        slot.write = { label: "電流 設定", input: { min: 0, max: 100 } };
  project.screens[0].objects.push({
    id: "0199f6ab-0000-7000-8000-0000000008a1",
    order: 990,
    x: 700,
    y: 800,
    width: 140,
    height: 40,
    rotation: 0,
    shape: {
      type: "navButton",
      target: { kind: "operationList" },
      label: "操作履歴へ",
      fontSize: 16,
      fill: "#334155",
      textColor: "#f8fafc",
    },
  });
  if (pressWrite) {
    // 画面を替えた後の遅い応答の試験（#312 W1b）のための行き来のボタン。
    const nav = (id: string, target: unknown, label: string) => ({
      id,
      order: 991,
      x: 860,
      y: 800,
      width: 140,
      height: 40,
      rotation: 0,
      shape: {
        type: "navButton",
        target,
        label,
        fontSize: 16,
        fill: "#334155",
        textColor: "#f8fafc",
      },
    });
    project.screens[0].objects.push(
      nav(
        "0199f6ab-0000-7000-8000-0000000008a2",
        { kind: "screen", screenId: project.screens[1].id },
        "次の画面へ",
      ),
    );
    project.screens[1].objects.push(
      nav("0199f6ab-0000-7000-8000-0000000008a3", { kind: "back" }, "戻る"),
    );
  }
  return project;
}

const calls = (page: Page) =>
  page.evaluate(() => (window as any).__runtimeHost.calls as string[]);

test("shows only the operator view and the top bar, reading through runtime_read_start", async ({
  page,
}) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  const view = page.getByRole("region", { name: "運転表示" });
  await expect(view).toBeVisible();
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  const bar = await page.locator(".runtime-bar").boundingBox();
  const box = await view.boundingBox();
  expect(box!.y).toBeGreaterThanOrEqual(bar!.y + bar!.height - 1);
  await expect(page.locator("[data-hub-status]")).toContainText(
    "Hub 接続中（3 件）",
  );
  await expect(page.getByRole("menubar")).toHaveCount(0);
  await expect(page.getByRole("tablist")).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "運転表示を終了（Esc）" }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "表示プレビュー", exact: true }),
  ).toHaveCount(0);
  await expect(page.locator("[data-runtime-alarm]")).toHaveCount(0);
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__runtimeHost.starts.length),
    )
    .toBeGreaterThan(0);
  const start = await page.evaluate(
    () => (window as any).__runtimeHost.starts[0],
  );
  expect(Object.keys(start)).toEqual(["subscriptionId"]);
  const used = await calls(page);
  expect(used).not.toContain("hub_read_start");
  expect(used).not.toContain("hub_catalog");
  expect(used).not.toContain("hub_connect");
});

test("shows the server of this terminal and its status window, read only (S9b-2b)", async ({
  page,
}) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  const entry = page.locator("[data-server-entry]");
  await expect(entry).toHaveText("server: この端末");
  await entry.click();
  const win = page.locator("[data-server-status-window]");
  await expect(win.locator("[data-server-mode]")).toHaveText(
    "この端末で動かす（ローカル）",
  );
  await expect(win.locator("[data-server-service-id]")).toHaveText(
    SERVER_EMBEDDED.server.serviceId,
  );
  await expect(win.locator("[data-server-instance-id]")).toHaveText(
    SERVER_EMBEDDED.server.instanceId,
  );
  await expect(win.locator("[data-server-listen]")).toHaveText(
    "なし（この端末の中だけ）",
  );
  // Runtime cannot change the connection setting.
  await expect(win.locator("[data-server-setting]")).toHaveCount(0);
  // The LAN listener is shown without its operations (S9b-4b2).
  const lan = win.locator("[data-server-lan]");
  await expect(lan.locator("[data-server-lan-listen]")).toHaveText(
    "https://0.0.0.0:8740",
  );
  await expect(lan.locator("[data-server-lan-fingerprint]")).toHaveText(
    SERVER_EMBEDDED.lan.certificateFingerprint,
  );
  await expect(lan.locator("[data-server-lan-form]")).toHaveCount(0);
  await expect(lan.locator("[data-server-lan-regenerate]")).toHaveCount(0);
  // The firewall guide (段階 2 D3) is the Editor's: no rule is read here.
  await expect(lan.locator("[data-server-firewall]")).toHaveCount(0);
  // It lists the registered terminals without the Editor's operations
  // (S9b-3b2).
  await expect(
    win.locator("[data-server-terminals] [data-server-terminal-state]"),
  ).toHaveText("接続中");
  await expect(win.locator("[data-server-revoke]")).toHaveCount(0);
  await expect(win.locator("[data-server-enrollment]")).toHaveCount(0);
  expect(
    await page.evaluate(() =>
      (window as any).__runtimeHost.calls.filter((c: string) =>
        c.startsWith("server_connection"),
      ),
    ),
  ).toEqual([]);
  await page.keyboard.press("Escape");
  await expect(win).toHaveCount(0);
  await expect(entry).toBeFocused();
});

test("a shared terminal that cannot connect shows not connected and why (S9b-2b)", async ({
  page,
}) => {
  await mockRuntimeHost(page, {
    server: {
      mode: "shared",
      state: "disconnected",
      reason: "invalid_setting",
      message:
        "https://scada-a.local:8740: only http to this computer is supported until the TLS route (S9b-4)",
      target: {
        url: "https://scada-a.local:8740",
        serviceId: "0190a0b0-0000-7000-8000-000000000009",
      },
    },
  });
  await page.goto("/runtime.html");
  const entry = page.locator("[data-server-entry]");
  await expect(entry).toHaveText("server: 未接続");
  await entry.click();
  const win = page.locator("[data-server-status-window]");
  await expect(win.locator("[data-server-target]")).toHaveText(
    "https://scada-a.local:8740",
  );
  await expect(win.locator("[data-server-reason]")).toContainText("承認の登録");
  await expect(win.locator("[data-server-service-id]")).toHaveCount(0);
});

test("Editor keys do not reach an Editor screen", async ({ page }) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  const view = page.getByRole("region", { name: "運転表示" });
  await expect(view).toBeVisible();
  for (const key of [
    "Control+o",
    "Control+n",
    "Control+s",
    "Control+z",
    "Control+Shift+P",
    "F2",
    "Delete",
    "Escape",
  ])
    await page.keyboard.press(key);
  await expect(view).toBeVisible();
  await expect(page.getByRole("menubar")).toHaveCount(0);
  expect(new URL(page.url()).pathname).toBe("/runtime.html");
  const used = await calls(page);
  for (const command of ["project_open", "project_save", "hub_connect"])
    expect(used).not.toContain(command);
});

test("a Project that cannot be read shows only its file name and reason", async ({
  page,
}) => {
  await mockRuntimeHost(page, { project: "unreadable" });
  await page.goto("/runtime.html");
  await expect(page.locator("[data-runtime-file]")).toHaveText("plant.json");
  await expect(page.locator("[data-runtime-reason]")).toHaveText(
    "ファイルを読めません",
  );
  await expect(page.getByRole("region", { name: "運転表示" })).toHaveCount(0);
  await expect(page.locator("[data-hub-status]")).toHaveCount(0);
  expect(await calls(page)).not.toContain("runtime_hub_connect");
});

test("a Project body of another format shows the format reason", async ({
  page,
}) => {
  await mockRuntimeHost(page, { project: "invalidBody" });
  await page.goto("/runtime.html");
  await expect(page.locator("[data-runtime-reason]")).toHaveText(
    "Project の形式が違います",
  );
  await expect(page.getByRole("region", { name: "運転表示" })).toHaveCount(0);
});

test("without a saved Hub it asks to connect in Editor and has no endpoint field", async ({
  page,
}) => {
  await mockRuntimeHost(page, { hub: "reconnectInEditor" });
  await page.goto("/runtime.html");
  await expect(page.locator("[data-runtime-hub-message]")).toContainText(
    "この窓を閉じ、Editor で Hub に接続してから Runtime を開き直してください",
  );
  await expect(page.locator("#hub-endpoint")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "再接続" })).toHaveCount(0);
  await expect(page.getByRole("region", { name: "運転表示" })).toBeVisible();
  // The values come through scada-server (PR-R3): the read starts anyway.
  await expect.poll(() => calls(page)).toContain("runtime_read_start");
});

test("a shared terminal reads through its server without a Hub connection and says why there are no values (PR-R3)", async ({
  page,
}) => {
  await mockRuntimeHost(page, {
    server: {
      mode: "shared",
      state: "connected",
      target: {
        url: "https://192.168.0.10:8740",
        serviceId: SERVER_EMBEDDED.server.serviceId,
      },
      terminalId: "t-b",
      server: SERVER_EMBEDDED.server,
    },
  });
  await page.goto("/runtime.html");
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__runtimeHost.starts.length),
    )
    .toBe(1);
  expect(await calls(page)).not.toContain("runtime_hub_connect");
  await expect(page.locator("[data-hub-status]")).toHaveCount(0);
  const subscriptionId = await page.evaluate(
    () => (window as any).__runtimeHost.starts[0].subscriptionId,
  );
  // The server does not reach its Hub: no values, and the reason.
  const update = structuredClone(
    fixtures.find((item) => item.name === "good")!.update,
  ) as any;
  update.sequence = 1;
  update.sdkGeneration = null;
  for (const view of [update.text, update.slots]) {
    view.connection = "reconnecting";
    view.lastError = "hub_unreachable";
    view.metadataReady = false;
  }
  for (const name of Object.keys(update.text.readings))
    update.text.readings[name] = { state: "disconnected" };
  update.text.provenance = {};
  for (const slot of update.slots.slots) {
    slot.provenance = null;
    if (slot.externalName) slot.reading = { state: "disconnected" };
  }
  await page.evaluate(
    ({ subscriptionId, update }) =>
      (window as any).__runtimeHost.emit("scada:read", {
        subscriptionId,
        update,
      }),
    { subscriptionId, update },
  );
  await expect(page.locator("[data-runtime-stream]")).toHaveText(
    "読取: server から Hub に届きません",
  );
});

for (const [alarm, text] of [
  ["notApplied", "警報の定義が適用されていません（Editor で適用してください）"],
  ["otherProject", "この端末の警報は、別の Project の定義で動いています"],
  ["differs", "警報の定義が、この Project と違います"],
] as const)
  test(`shows the alarm-definition notice: ${alarm}`, async ({ page }) => {
    await mockRuntimeHost(page, { alarm });
    await page.goto("/runtime.html");
    await expect(page.locator("[data-runtime-alarm]")).toHaveText(text);
  });

test("the local definition notice follows the selected alarm source", async ({
  page,
}) => {
  await mockRuntimeHost(page, {
    alarm: "notApplied",
    alarmSource: "provisional",
    gate: { gate: "notConfigured", switchPending: false, reason: null },
  });
  await page.goto("/runtime.html");
  const notice = page.locator("[data-runtime-alarm]");
  const select = (source: string) =>
    page.evaluate(
      (value) =>
        (window as any).__runtimeHost.emit("server_alarm_source", value),
      source,
    );
  await expect(notice).toContainText("適用されていません");
  await select("alarmServer");
  await expect(notice).toHaveCount(0);
  await select("provisional");
  await expect(notice).toContainText("適用されていません");
});

test("a second launch shows the already-running notice", async ({ page }) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  await expect(page.getByRole("region", { name: "運転表示" })).toBeVisible();
  await expect
    .poll(() =>
      page.evaluate(() =>
        (window as any).__runtimeHost.calls.includes("plugin:event|listen"),
      ),
    )
    .toBe(true);
  await page.evaluate(() =>
    (window as any).__runtimeHost.emit("scada:second-instance", {
      reason: "otherProject",
    }),
  );
  await expect(page.locator("[data-runtime-second-instance]")).toContainText(
    "すでに起動しています。別の Project・別の mode で使うときは、いまの窓を閉じてから起動してください",
  );
});

test("the authentication popover at the right of the bar stays inside the window", async ({
  page,
}) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  await page.locator(".runtime-auth summary").click();
  const popover = page.locator(".runtime-auth .auth-popover");
  await expect(popover).toBeVisible();
  const box = await popover.boundingBox();
  const width = page.viewportSize()!.width;
  expect(box!.x).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width).toBeLessThanOrEqual(width);
});

/** Runtime reading from the mock Hub, and the frames of a read that lost it. */
async function openReading(page: Page, project?: "noTags") {
  await mockRuntimeHost(page, { project });
  await page.goto("/runtime.html");
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__runtimeHost.starts.length),
    )
    .toBe(1);
  const good = structuredClone(
    fixtures.find((item) => item.name === "good")!.update,
  ) as any;
  good.sdkGeneration = 1;
  const without = (connection: string, lastError: string | null) => {
    const update = structuredClone(good);
    update.sdkGeneration = null;
    for (const view of [update.text, update.slots]) {
      view.connection = connection;
      view.lastError = lastError;
      view.metadataReady = false;
    }
    for (const name of Object.keys(update.text.readings))
      update.text.readings[name] = { state: "disconnected" };
    update.text.provenance = {};
    for (const slot of update.slots.slots) {
      slot.provenance = null;
      if (slot.externalName) slot.reading = { state: "disconnected" };
    }
    return update;
  };
  // Far above the sequence of any frame the mock itself sends.
  let sequence = 1000;
  const send = (update: any) =>
    page.evaluate(
      (update) => {
        const host = (window as any).__runtimeHost;
        host.emit("scada:read", {
          subscriptionId: host.starts.at(-1).subscriptionId,
          update,
        });
      },
      { ...update, sequence: ++sequence },
    );
  const badge = page.locator("[data-hub-status]");
  const message = page.locator("[data-runtime-hub-message]");
  const stream = page.locator("[data-runtime-stream]");

  if (!project) {
    await send(good);
    await expect(stream).toHaveText("読取: 受信中");
  }
  await expect(badge).toContainText("Hub 接続中（3 件）");
  return { good, without, send, badge, message, stream };
}

test("the Hub badge warns while the Hub is down and comes back by itself", async ({
  page,
}) => {
  const { good, without, send, badge, message, stream } =
    await openReading(page);

  await send(without("reconnecting", "hub_unreachable"));
  await expect(stream).toHaveText("読取: server から Hub に届きません");
  await expect(badge).toHaveText("Hub 再接続中");
  await expect(badge).toHaveAttribute(
    "title",
    "Hub に届きません。自動でつなぎ直しています",
  );
  // It connects again by itself: nothing asks for a press or for Editor.
  await expect(message).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "再接続", exact: true }),
  ).toHaveCount(0);

  // A try is not a connection yet.
  await send(without("handshaking", null));
  await expect(stream).toHaveText("読取: 接続中");
  await expect(badge).toHaveText("Hub 再接続中");

  await send({ ...good, sdkGeneration: 2 });
  await expect(stream).toHaveText("読取: 受信中");
  await expect(badge).toContainText("Hub 接続中（3 件）");
});

test("the Hub badge comes back in a Project that shows no tag", async ({
  page,
}) => {
  const { without, send, badge, stream } = await openReading(page, "noTags");
  // Nothing is read, so the server never says that values are live.
  const none = (connection: string, lastError: string | null) => {
    const update = without(connection, lastError);
    update.text.readings = {};
    update.slots.slots = [];
    return update;
  };
  for (const why of ["hub_no_reader", "hub_unreachable"]) {
    await send(none("reconnecting", why));
    await expect(badge).toHaveText("Hub 再接続中");
    await send(none("connecting", null));
    await expect(stream).toHaveText("読取: 表示するタグなし");
    await expect(badge).toContainText("Hub 接続中（3 件）");
  }
});

test("a malformed frame is shown as such and the next good one recovers", async ({
  page,
}) => {
  const { good, send, badge, stream } = await openReading(page);
  await send({ ...good, slots: { ...good.slots, slots: {} } });
  await expect(stream).toHaveText("読取: 表示データを検証できません");
  await expect(badge).toContainText("Hub 接続中（3 件）");
  await send({ ...good, sdkGeneration: 2 });
  await expect(stream).toHaveText("読取: 受信中");
});

test("the top bar follows the display language at once", async ({ page }) => {
  const { without, send, badge, stream } = await openReading(page);
  const bar = page.locator("header.runtime-bar");
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  await expect(badge).toContainText("Hub: connected (tags: 3)");
  await expect(badge).toHaveAttribute("lang", "en");
  await expect(stream).toHaveText("Reading: receiving");
  await expect(
    page.getByRole("banner", { name: "Runtime status", exact: true }),
  ).toHaveAttribute("lang", "en");
  // Each text of the bar and its windows, shown or not, is told in its own
  // language: Japanese only where the element says so.
  const texts = await bar.evaluate((header) =>
    [header, ...header.querySelectorAll("*")].flatMap((e) =>
      [
        ...[...e.childNodes]
          .filter((node) => node.nodeType === Node.TEXT_NODE)
          .map((node) => node.textContent ?? ""),
        e.getAttribute("title") ?? "",
        e.getAttribute("aria-label") ?? "",
      ]
        .filter((text) => text.trim())
        .map((text) => ({
          text,
          lang: e.closest("[lang]")?.getAttribute("lang"),
        })),
    ),
  );
  const english = texts.filter(({ lang }) => lang === "en");
  expect(english.length).toBeGreaterThan(15);
  expect(english.filter(({ text }) => /[ぁ-んァ-ヶ一-龠]/.test(text))).toEqual(
    [],
  );
  const alarms = page.locator("[data-runtime-alarm-entry]");
  await expect(alarms).toHaveAttribute("lang", "en");
  await expect(alarms).toHaveText("Alarms: monitoring");
  await expect(page.locator("[data-server-entry]")).toContainText("Server:");
  await expect(page.locator("[data-runtime-tagout-entry]")).toHaveText(
    "Lockout tags: 0",
  );
  await expect(page.locator("[data-runtime-write-entry]")).toContainText(
    "Writes:",
  );
  await expect(page.locator("[data-runtime-recording]")).toContainText(
    "Recording",
  );

  // What is shown already is told in the other language, not only what comes.
  await send(without("reconnecting", "hub_unreachable"));
  await expect(stream).toHaveText("Reading: the server cannot reach the Hub");
  await expect(badge).toHaveText("Hub: reconnecting");
  await page.getByLabel("Display language", { exact: true }).selectOption("ja");
  await expect(stream).toHaveText("読取: server から Hub に届きません");
  await expect(badge).toHaveText("Hub 再接続中");
});

test("a key revoked while Runtime reads drops the Hub badge and asks for Editor", async ({
  page,
}) => {
  const { good, without, send, badge, message, stream } =
    await openReading(page);

  await send(without("reconnecting", "hub_key_invalid"));
  await expect(stream).toHaveText(
    "読取: Hub が server の読み用キーを受け付けません",
  );
  await expect(badge).toContainText("Hub 未接続");
  await expect(message).toContainText(
    "この窓を閉じ、Editor で Hub に接続してから Runtime を開き直してください",
  );
  await expect(
    page.getByRole("button", { name: "再接続", exact: true }),
  ).toHaveCount(0);

  // The server's next try does not bring the connected badge back.
  await send(without("handshaking", null));
  await expect(stream).toHaveText("読取: 接続中");
  await expect(badge).toContainText("Hub 未接続");

  // Values read again with the same key do (a new key needs a new window).
  await send({ ...good, sdkGeneration: 2 });
  await expect(stream).toHaveText("読取: 受信中");
  await expect(badge).toContainText("Hub 接続中（3 件）");
  await expect(message).toHaveCount(0);
  // Nothing was connected again for it.
  expect(
    (await calls(page)).filter(
      (name: string) => name === "runtime_hub_connect",
    ),
  ).toHaveLength(1);
});

test("a Runtime opened with a refused key keeps asking for Editor, also when values arrive", async ({
  page,
}) => {
  await mockRuntimeHost(page, { hub: "reconnectInEditor" });
  await page.goto("/runtime.html");
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__runtimeHost.starts.length),
    )
    .toBe(1);
  const update = structuredClone(
    fixtures.find((item) => item.name === "good")!.update,
  ) as any;
  update.sequence = 1000;
  update.sdkGeneration = 1;
  await page.evaluate((update) => {
    const host = (window as any).__runtimeHost;
    host.emit("scada:read", {
      subscriptionId: host.starts[0].subscriptionId,
      update,
    });
  }, update);
  await expect(page.locator("[data-runtime-stream]")).toHaveText(
    "読取: 受信中",
  );
  // This window's own connection failed at the start: only opening Runtime
  // anew connects it.
  await expect(page.locator("[data-hub-status]")).toContainText("Hub 未接続");
  await expect(page.locator("[data-runtime-hub-message]")).toContainText(
    "Runtime を開き直してください",
  );
});

test("a failed read subscription start is shown and can be retried", async ({
  page,
}) => {
  await mockRuntimeHost(page, { readStart: "failOnce" });
  await page.goto("/runtime.html");
  await expect(page.locator("[data-runtime-stream]")).toHaveText(
    "読取: 購読開始失敗",
  );
  await expect(page.locator("[data-hub-status]")).toContainText(
    "Hub 接続中・読取停止",
  );
  await expect(page.locator("[data-hub-status]")).not.toContainText(
    "Hub 接続中（3 件）",
  );
  await page.getByRole("button", { name: "読取を再試行" }).click();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__runtimeHost.starts.length),
    )
    .toBe(2);
  await expect(page.locator("[data-hub-status]")).toContainText(
    "Hub 接続中（3 件）",
  );
  await expect(page.getByRole("button", { name: "読取を再試行" })).toHaveCount(
    0,
  );
  await expect(page.locator("[data-runtime-stream]")).not.toContainText(
    "購読開始失敗",
  );
  const subscriptionId = await page.evaluate(
    () => (window as any).__runtimeHost.starts[1].subscriptionId,
  );
  // A valid update from the retried subscription reaches the screen.
  const update = structuredClone(
    fixtures.find((item) => item.name === "good")!.update,
  );
  update.sequence = 1;
  update.sdkGeneration = 1;
  await page.evaluate(
    ({ subscriptionId, update }) =>
      (window as any).__runtimeHost.emit("scada:read", {
        subscriptionId,
        update,
      }),
    { subscriptionId, update },
  );
  await expect(page.locator("[data-runtime-stream]")).toHaveText(
    "読取: 受信中",
  );
  const number = page
    .getByTestId("operator-frame")
    .locator('[data-tag-name="Demo.Number"]')
    .first();
  await expect(number).toHaveAttribute("data-tag-state", "good");
  await expect(number.locator("[data-text-content]")).toHaveText("0");
  expect(await calls(page)).not.toContain("auth_config_apply");
});

test("the Runtime authentication popover leaves the move to operation and the settings to Editor", async ({
  page,
}) => {
  await mockRuntimeHost(page, { auth: "setup" });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  await page.locator(".runtime-auth summary").click();
  const popover = page.locator(".runtime-auth .auth-popover");
  await expect(popover).toContainText(
    "運用への移行は Editor で行ってください。",
  );
  await expect(popover.getByRole("button", { name: /運用へ移行/ })).toHaveCount(
    0,
  );
  await expect(popover.getByRole("form", { name: "運用への移行" })).toHaveCount(
    0,
  );
  await expect(popover.getByRole("button", { name: "認証設定…" })).toHaveCount(
    0,
  );
  await expect(
    popover.getByRole("button", { name: "利用者管理…" }),
  ).toBeVisible();
  // No administrator account: made in user management (Banto v8.0.0 has no
  // first-run setup form).
  await expect(popover).toContainText(
    "利用者管理で管理者のアカウントを作ってから",
  );
  await expect(
    popover.getByRole("button", { name: "利用者管理を開く…" }),
  ).toBeVisible();
  await expect(popover.getByRole("form")).toHaveCount(0);
  expect(await calls(page)).not.toContain("auth_setup");
});

test("a Runtime in the middle of the move asks to re-run it in Editor", async ({
  page,
}) => {
  await mockRuntimeHost(page, { auth: "transitioning" });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  await page.locator(".runtime-auth summary").click();
  const popover = page.locator(".runtime-auth .auth-popover");
  await expect(popover.getByRole("alert")).toContainText(
    "Editor で管理者の資格情報を使って移行を再実行してください",
  );
  await expect(popover.getByRole("button", { name: /移行/ })).toHaveCount(0);
});

const alarmDialog = (page: Page) =>
  page.getByRole("dialog", { name: "アラーム一覧" });

test("the top bar alarm entry shows the alarm state and opens the alarm list; ACK goes to alarm_ack", async ({
  page,
}) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  const entry = page.locator("[data-runtime-alarm-entry]");
  await expect(entry).toHaveText("警報: 監視中");
  await entry.click();
  const dialog = alarmDialog(page);
  await expect(dialog).toBeVisible();
  const row = dialog.locator('[data-alarm-row="cond-a"]');
  await expect(row).toContainText("未確認（発生中）");
  await row.getByRole("checkbox").check();
  await dialog
    .getByRole("button", { name: "選んだ警報を ACK", exact: true })
    .click();
  await expect(row.locator("[data-alarm-row-result]")).toHaveText("受理");
  expect(await page.evaluate(() => (window as any).__runtimeHost.acks)).toEqual(
    [[{ conditionId: "cond-a", occurrence: "occ-1", recurrence: 0 }]],
  );
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(entry).toBeFocused();
  const used = await calls(page);
  expect(used).toContain("alarm_snapshot");
  expect(used).not.toContain("alarm_apply");
});

test("an unconfirmed gate shows 切替保留 in the top bar and the list, 確かめ直す flips it, and Runtime offers no revert (#480 P6b-5b)", async ({
  page,
}) => {
  await mockRuntimeHost(page, {
    gate: {
      gate: "pendingUnverified",
      switchPending: false,
      reason: "alarm_unreachable",
    },
  });
  await page.goto("/runtime.html");
  const entry = page.locator("[data-runtime-alarm-entry]");
  await expect(entry).toHaveText("警報: 切替保留・判定状態未確認");
  await entry.click();
  const dialog = alarmDialog(page);
  const notice = dialog.locator("[data-provisional-gate]");
  await expect(notice.locator("[data-provisional-gate-heading]")).toHaveText(
    "切替保留・判定状態未確認",
  );
  await expect(notice.locator("[data-provisional-gate-detail]")).toHaveText(
    "警報サーバーに届きません",
  );
  await expect(dialog).not.toContainText("判定停止");
  await expect(page.locator("[data-alarm-source-revert]")).toHaveCount(0);
  await page.evaluate(() => {
    (window as any).__runtimeHost.recheckAnswer = {
      gate: "running",
      switchPending: false,
      reason: null,
    };
  });
  await notice.locator("[data-provisional-gate-recheck]").click();
  await expect(notice.locator("[data-provisional-gate-answer]")).toContainText(
    "暫定 Engine で判定しています",
  );
  await expect(entry).toHaveText("警報: 監視中");
  expect(await calls(page)).toContain("server_alarm_gate_recheck");

  // The list, the answer already shown included, is told in English (#607).
  await dialog.getByRole("button", { name: "閉じる", exact: true }).click();
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  await entry.click();
  const english = page.getByRole("dialog", { name: "Alarm list", exact: true });
  await expect(english.locator("[data-provisional-gate-answer]")).toHaveText(
    "Checked again: nothing is applied to the alarm server, so the provisional Engine evaluates the alarms.",
  );
  expect(await japaneseIn(english)).toEqual([]);
  await english.getByRole("tab", { name: "History", exact: true }).click();
  await expect(
    english.getByRole("table", { name: "Alarm history", exact: true }),
  ).toBeVisible();
  expect(await japaneseIn(english)).toEqual([]);
});

test("a shared terminal of a provisional server points to the server PC instead of the list (#480 P6b-5b)", async ({
  page,
}) => {
  await mockRuntimeHost(page, {
    alarmSource: "provisional",
    alarm: "notApplied",
    server: {
      mode: "shared",
      state: "connected",
      target: {
        url: "https://192.168.0.10:8740",
        serviceId: SERVER_EMBEDDED.server.serviceId,
      },
      terminalId: "t-b",
      server: SERVER_EMBEDDED.server,
    },
  });
  await page.goto("/runtime.html");
  const entry = page.locator("[data-runtime-alarm-entry]");
  await expect(entry).toHaveText(
    "警報: 警報は scada-server の PC で確認してください",
  );
  await entry.click();
  const dialog = alarmDialog(page);
  await expect(page.locator("[data-runtime-alarm]")).toHaveCount(0);
  await expect(dialog.locator("[data-alarm-shared-provisional]")).toHaveText(
    "警報は scada-server の PC で確認してください",
  );
  await expect(dialog.locator('[data-alarm-row="cond-a"]')).toHaveCount(0);

  await dialog.getByRole("button", { name: "閉じる", exact: true }).click();
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  await entry.click();
  const english = page.getByRole("dialog", { name: "Alarm list", exact: true });
  await expect(english.locator("[data-alarm-shared-provisional]")).toHaveText(
    "Check the alarms on the scada-server PC",
  );
  expect(await japaneseIn(english)).toEqual([]);
});

test("a shared terminal shows the server PC's pending switch it was delivered, without 確かめ直す, then the note again (#480 P6b-5c)", async ({
  page,
}) => {
  await mockRuntimeHost(page, {
    alarmSource: "provisional",
    deliveredGate: {
      gate: "pendingUnverified",
      switchPending: false,
      reason: "alarm_unreachable",
    },
    server: {
      mode: "shared",
      state: "connected",
      target: {
        url: "https://192.168.0.10:8740",
        serviceId: SERVER_EMBEDDED.server.serviceId,
      },
      terminalId: "t-b",
      server: SERVER_EMBEDDED.server,
    },
  });
  await page.goto("/runtime.html");
  const entry = page.locator("[data-runtime-alarm-entry]");
  await expect(entry).toHaveText("警報: 切替保留・判定状態未確認");
  await entry.click();
  const dialog = alarmDialog(page);
  const notice = dialog.locator("[data-provisional-gate]");
  await expect(notice.locator("[data-provisional-gate-heading]")).toHaveText(
    "切替保留・判定状態未確認",
  );
  await expect(notice.locator("[data-provisional-gate-detail]")).toHaveText(
    "警報サーバーに届きません",
  );
  // The server PC's operations are not offered here.
  await expect(dialog.locator("[data-provisional-gate-recheck]")).toHaveCount(
    0,
  );
  await expect(page.locator("[data-alarm-source-revert]")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "確かめ直す" })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "暫定に戻す" })).toHaveCount(0);
  await expect(dialog.locator("[data-alarm-shared-provisional]")).toHaveText(
    "警報は scada-server の PC で確認してください",
  );
  await expect(dialog).not.toContainText("判定停止");

  // The server PC's gate runs again: only the note stays.
  await page.evaluate(() =>
    (window as any).__runtimeHost.emit("server_alarm_delivered_gate", {
      gate: "running",
      switchPending: false,
      reason: null,
    }),
  );
  await expect(notice).toHaveCount(0);
  await expect(entry).toHaveText(
    "警報: 警報は scada-server の PC で確認してください",
  );
  expect(await calls(page)).not.toContain("server_alarm_gate_recheck");
});

test("a shared Runtime waiting for alarmServer confirmation never reports 判定停止", async ({
  page,
}) => {
  await mockRuntimeHost(page, {
    alarmSource: "alarmServer",
    deliveredGate: { gate: "alarmServer", switchPending: true, reason: null },
    server: {
      mode: "shared",
      state: "connected",
      target: {
        url: "https://192.168.0.10:8740",
        serviceId: SERVER_EMBEDDED.server.serviceId,
      },
      terminalId: "t-b",
      server: SERVER_EMBEDDED.server,
    },
  });
  await page.goto("/runtime.html");
  const entry = page.locator("[data-runtime-alarm-entry]");
  await expect(entry).toHaveText("警報: 切替保留・判定状態未確認");
  await entry.click();
  const dialog = alarmDialog(page);
  await expect(dialog.locator("[data-provisional-gate-heading]")).toHaveText(
    "切替保留・判定状態未確認",
  );
  await expect(dialog.locator("[data-provisional-gate-detail]")).toContainText(
    "サーバー端末で",
  );
  await expect(dialog).not.toContainText("判定停止");
  await expect(dialog.locator("[data-provisional-gate-recheck]")).toHaveCount(
    0,
  );
  await page.evaluate(() =>
    (window as any).__runtimeHost.emit("server_alarm_delivered_gate", {
      gate: "alarmServer",
      switchPending: false,
      reason: null,
    }),
  );
  await expect(dialog.locator("[data-provisional-gate-heading]")).toHaveCount(
    0,
  );
  await expect(entry).not.toContainText("切替保留");
  expect(await calls(page)).not.toContain("server_alarm_gate_recheck");
});

test("the operator view opens the same alarm list and the terminal settings have no sound import", async ({
  page,
}) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  const view = page.getByRole("region", { name: "運転表示" });
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  await view.getByRole("button", { name: "アラーム一覧", exact: true }).click();
  const dialog = alarmDialog(page);
  await expect(dialog).toBeVisible();
  await expect(dialog.locator('[data-alarm-row="cond-a"]')).toBeVisible();
  await dialog.getByRole("button", { name: "端末設定", exact: true }).click();
  const settings = page.getByRole("dialog", { name: "警報の端末設定" });
  await expect(settings).toBeVisible();
  await expect(settings.locator("[data-alarm-sound]")).toContainText(
    "既定のビープ",
  );
  await expect(
    settings.getByRole("button", { name: "ファイルを選ぶ" }),
  ).toHaveCount(0);
  await expect(
    settings.getByRole("button", { name: "既定に戻す" }),
  ).toBeVisible();
  await expect(settings).not.toContainText(
    "この版では端末設定を変更できません",
  );
  const used = await calls(page);
  expect(used).toContain("alarm_settings_get");
  expect(used).not.toContain("alarm_sound_import");
  expect(used).not.toContain("alarm_apply");

  // 運転の言語が英語なら、端末設定の窓も英語（#607）。
  await page.keyboard.press("Escape");
  await expect(settings).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await page.getByLabel("表示言語", { exact: true }).selectOption("en");
  await page
    .getByRole("region", { name: "Operator view" })
    .getByRole("button", { name: /^(アラーム一覧|Alarm list)$/ })
    .first()
    .click();
  await page
    .getByRole("dialog", { name: "Alarm list", exact: true })
    .getByRole("button", { name: "Terminal settings", exact: true })
    .click();
  const english = page.getByRole("dialog", {
    name: "Alarm terminal settings",
    exact: true,
  });
  await expect(english.locator("[data-alarm-sound]")).toHaveText(
    "Current sound: default beep",
  );
  expect(await japaneseIn(english)).toEqual([]);
});

test("the top bar opens the history trend window over runtime_history_context", async ({
  page,
}) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  await page.locator("[data-runtime-history-entry]").click();
  const dialog = page.getByRole("dialog", {
    name: "履歴トレンド",
    exact: true,
  });
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("履歴系列一覧を確認しました");
  await dialog
    .getByRole("checkbox", { name: "温度 number", exact: true })
    .check();
  await dialog
    .getByLabel("開始UTC", { exact: true })
    .fill("1970-01-01T00:00:00.500Z");
  await dialog
    .getByLabel("終了UTC", { exact: true })
    .fill("1970-01-01T00:00:02.000Z");
  await dialog.getByLabel("取得モード").selectOption("raw");
  await dialog.getByLabel("系列ごとの点数上限").fill("20");
  await dialog.getByRole("button", { name: "取得", exact: true }).click();
  const trend = dialog.locator("[data-history-phase]");
  await expect(trend).toHaveAttribute("data-history-phase", "ready");
  await expect(trend.locator("[data-history-point]")).toHaveCount(2);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(page.locator("[data-runtime-history-entry]")).toBeFocused();
  const used = await calls(page);
  expect(used).toContain("runtime_history_context");
  expect(used).toContain("history_query");
  expect(used).not.toContain("history_context");
});

/** The recording commands only Editor may call (Runtime mode design §5, §10-3 案 A). */
const recordingWrites = [
  "recording_context",
  "recording_initial_setup",
  "recording_resume",
  "recording_stop",
  "recording_reconfigure",
  "recording_owner_rebind",
];

test("the top bar shows the recording state read-only and leaves starting it to Editor", async ({
  page,
}) => {
  await mockRuntimeHost(page);
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  const status = page.locator("[data-runtime-recording]");
  await expect(status).toContainText("記録未設定");
  await expect(page.locator("[data-runtime-recording-note]")).toHaveText(
    "Runtime の運転中は記録されません。記録は Editor で開始します",
  );
  await expect(
    page.getByRole("button", { name: /記録を(再開|開始|停止)/ }),
  ).toHaveCount(0);
  // A click inspects again.
  await status.click();
  await expect
    .poll(async () =>
      (await calls(page)).filter((c) => c === "recording_status"),
    )
    .toHaveLength(2);
  await expect(status).toContainText("記録未設定");
  const used = await calls(page);
  expect(used).toContain("runtime_recording_context");
  for (const command of recordingWrites) expect(used).not.toContain(command);
  expect(used.some((c) => c.startsWith("recording_workflow_"))).toBe(false);
});

test("the top bar shows a running recording without the Editor note", async ({
  page,
}) => {
  await mockRuntimeHost(page, { recording: "running" });
  await page.goto("/runtime.html");
  await expect(page.locator("[data-runtime-recording]")).toContainText(
    "記録中",
  );
  await expect(page.locator("[data-runtime-recording-note]")).toHaveCount(0);
  const used = await calls(page);
  for (const command of recordingWrites) expect(used).not.toContain(command);
});

test("a failed alarm subscription keeps a warning until a refresh re-subscribes, then changes arrive", async ({
  page,
}) => {
  await mockRuntimeHost(page, { alarmListen: "blocked" });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  const entry = page.locator("[data-runtime-alarm-entry]");
  // The snapshot is still read, but without the subscription it is not 監視中.
  await expect(entry).toHaveText("警報: 変化を受け取れません");
  await entry.click();
  const dialog = alarmDialog(page);
  const row = dialog.locator('[data-alarm-row="cond-a"]');
  await expect(row).toContainText("未確認（発生中）");
  await expect(entry).toHaveText("警報: 変化を受け取れません");

  // The host recovers; the refresh after ACK subscribes again.
  await page.evaluate(
    () => ((window as any).__runtimeHost.alarmListenBlocked = false),
  );
  await row.getByRole("checkbox").check();
  await dialog
    .getByRole("button", { name: "選んだ警報を ACK", exact: true })
    .click();
  await expect(row.locator("[data-alarm-row-result]")).toHaveText("受理");
  await expect(entry).toHaveText("警報: 監視中");

  // A new alarm reaches the list only through the subscription.
  await page.evaluate(() => {
    const host = (window as any).__runtimeHost;
    const engine = host.alarm.engine;
    engine.seq += 1;
    const state = {
      ...engine.conditions["cond-a"],
      acked: false,
      occurrence: "occ-b",
      orderKey: { generation: 1, seq: engine.seq },
    };
    engine.conditions["cond-b"] = state;
    host.emit("alarm_changed", {
      session: engine.session,
      seq: engine.seq,
      conditions: { "cond-b": state },
      engineUnavailable: null,
    });
  });
  await expect(dialog.locator('[data-alarm-row="cond-b"]')).toBeVisible();
  await expect(entry).toHaveText("警報: 監視中");
});

test("after re-subscribing, the top bar stays 再同期中 until a snapshot read after it arrives", async ({
  page,
}) => {
  await mockRuntimeHost(page, { alarmListen: "blocked" });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  const entry = page.locator("[data-runtime-alarm-entry]");
  await expect(entry).toHaveText("警報: 変化を受け取れません");
  await entry.click();
  const dialog = alarmDialog(page);
  const row = dialog.locator('[data-alarm-row="cond-a"]');
  await expect(row).toContainText("未確認（発生中）");

  // The host recovers, and an alarm happens while nothing is subscribed (never redelivered).
  await page.evaluate(() => {
    const host = (window as any).__runtimeHost;
    // Recover only at the ACK, so the retry timer cannot subscribe first.
    host.unblockListenOnAck = true;
    host.holdSnapshots = true;
    const engine = host.alarm.engine;
    engine.seq += 1;
    engine.conditions["cond-b"] = {
      ...engine.conditions["cond-a"],
      occurrence: "occ-b",
      orderKey: { generation: 1, seq: engine.seq },
    };
  });
  // The refresh after ACK subscribes again; the snapshot it reads is held.
  await row.getByRole("checkbox").check();
  await dialog
    .getByRole("button", { name: "選んだ警報を ACK", exact: true })
    .click();
  await expect(row.locator("[data-alarm-row-result]")).toHaveText("受理");
  await expect(entry).toHaveText("警報: 再同期中");
  await expect(dialog.locator('[data-alarm-row="cond-b"]')).toHaveCount(0);

  // The read already in flight before the subscription does not end the resync;
  // a fresh read follows it.
  const held = () =>
    page.evaluate(() => (window as any).__runtimeHost.heldSnapshots.length);
  await expect.poll(held).toBeGreaterThan(0);
  await page.evaluate(() => (window as any).__runtimeHost.releaseSnapshots());
  await expect.poll(held).toBeGreaterThan(0);
  await expect(entry).toHaveText("警報: 再同期中");

  await page.evaluate(() => {
    const host = (window as any).__runtimeHost;
    host.holdSnapshots = false;
    host.releaseSnapshots();
  });
  await expect(entry).toHaveText("警報: 監視中");
  await expect(dialog.locator('[data-alarm-row="cond-b"]')).toBeVisible();
});

test.describe("the faceplate's operation rows (operation stage 3, O3c-1)", () => {
  const pump = "[data-equipment-link='0199f700-0000-7000-8000-000000000002']";

  test("the product's hub_unsupported disables every row with its reason", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "hubUnsupported" });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(rows).toBeVisible();
    await expect(rows.locator("[data-operation-disabled]")).toHaveText(
      "Hub が書込みに対応していません",
    );
    await expect(rows.locator("[data-operation-banner]")).toHaveCount(0);
    await expect(rows.getByRole("button", { name: "運転" })).toBeDisabled();
    await expect(rows.getByRole("button", { name: "設定" })).toBeDisabled();
    await expect(page.getByText("表示確認（書込みなし）")).toHaveCount(0);
  });

  for (const operation of ["ready", "hubUnsupported"] as const) {
    test(`a server without a writer disables every row with why (S9b-5c, view ${operation})`, async ({
      page,
    }) => {
      // Hub の理由（hubUnsupported）より server の理由を先に出す
      // （S9b-5 受入 気づき 1）。
      await mockRuntimeHost(page, {
        operation,
        server: {
          mode: "shared",
          state: "connected",
          target: {
            url: "https://192.168.0.10:8740",
            serviceId: SERVER_EMBEDDED.server.serviceId,
          },
          terminalId: "t-b",
          server: { ...SERVER_EMBEDDED.server, writer: "no_writer" },
        },
      });
      await page.goto("/runtime.html");
      await page.locator(pump).first().click();
      const rows = page.getByRole("region", { name: "機器の操作" });
      await expect(rows.locator("[data-operation-disabled]")).toHaveText(
        "scada-server に Hub の書き用キーが無いため書けません（server の端末の「書込みの端末設定」で登録します）",
      );
      await expect(rows.getByRole("button", { name: "運転" })).toBeDisabled();
    });
  }

  test("a row the host finds outside its write.when is disabled with the reason (#311 F4a)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.evaluate(() => {
      (window as any).__runtimeHost.slotBlocked.current = "condition_not_met";
    });
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    const current = rows.locator("[data-operation-slot='current']");
    await expect(current.locator("[data-operation-condition]")).toHaveText(
      "書ける条件を満たしていません",
    );
    await expect(
      current.getByRole("button", { name: "設定", exact: true }),
    ).toBeDisabled();
    await expect(current.getByRole("textbox")).toBeDisabled();
    // Only that row: the others stay writable.
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled();
    // The condition met again: the next view enables it.
    await page.evaluate(() => {
      (window as any).__runtimeHost.slotBlocked.current = null;
    });
    await expect(
      current.getByRole("button", { name: "設定", exact: true }),
    ).toBeEnabled();
    await expect(current.locator("[data-operation-condition]")).toHaveCount(0);
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  test("runtime language reaches the top bar and read-only popup note", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.getByLabel("表示言語", { exact: true }).selectOption("en");
    await expect(
      page.getByRole("button", { name: "Historical trends", exact: true }),
    ).toBeVisible();
    await page
      .getByRole("button", { name: "Equipment list", exact: true })
      .click();
    const note = page.getByRole("dialog").locator("[data-picker-note]");
    await expect(note).toHaveAttribute("lang", "en");
    await expect(note).toContainText("read-only");
    const picker = page.getByRole("dialog", {
      name: "Equipment list",
      exact: true,
    });
    expect(
      await picker.evaluate((el) => el.closest("[lang]")?.getAttribute("lang")),
    ).toBe("en");
    await expect(
      picker.getByText("Search equipment", { exact: true }),
    ).toBeVisible();
    const search = picker.getByRole("searchbox", {
      name: /^Search equipment/,
    });
    await search.fill("no-such-pump");
    await expect(picker.getByText("No matching equipment.")).toBeVisible();
    await expect(
      picker.getByRole("button", { name: "Open popup" }),
    ).toBeDisabled();
    await search.fill("");
    await expect(picker.getByRole("radio").first()).toBeVisible();
    await picker.getByRole("button", { name: "Cancel" }).click();
    await expect(
      page.getByRole("button", { name: "Equipment list", exact: true }),
    ).toBeFocused();
    // The choice is this terminal's default: it is back after a restart.
    await page.reload();
    await expect(
      page.getByRole("button", { name: "Historical trends", exact: true }),
    ).toBeVisible();
    await expect(page.locator(".operator-view")).toHaveAttribute("lang", "en");
  });

  test("a person's own language follows the login and leaves the terminal's default alone", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", person: "tanaka" });
    await page.goto("/runtime.html");
    const view = page.locator(".operator-view");
    const target = page.getByLabel(
      /^(表示言語の保存先|Save display language for)$/,
    );
    const language = page.getByLabel(/^(表示言語|Display language)$/);
    await expect(target).toHaveValue("terminal");
    await target.selectOption("personal");
    await language.selectOption("en");
    await expect(view).toHaveAttribute("lang", "en");
    const saved = () =>
      page.evaluate(() => (window as any).__runtimeHost.languages);
    await expect.poll(saved).toEqual({ tanaka: "en" });

    // Logged out: the terminal's default, and no personal target.
    await page.locator(".runtime-auth summary").click();
    const popover = page.locator(".runtime-auth .auth-popover");
    await popover.getByRole("button", { name: "ログアウト" }).click();
    await expect(view).toHaveAttribute("lang", "ja");
    await expect(target).toHaveCount(0);

    const login = async (name: string) => {
      const form = popover.getByRole("form", { name: "ログイン" });
      await form.locator("input").first().fill(name);
      await form.locator("input[type=password]").fill("test");
      await form.locator("button[type=submit]").click();
      await expect(target).toHaveCount(1);
    };
    // Another person starts from the terminal's default.
    await login("suzuki");
    await expect(target).toHaveValue("terminal");
    await expect(view).toHaveAttribute("lang", "ja");
    await popover.getByRole("button", { name: "ログアウト" }).click();
    await login("tanaka");
    await expect(target).toHaveValue("personal");
    await expect(view).toHaveAttribute("lang", "en");
    expect(await saved()).toEqual({ tanaka: "en" });
  });

  test("the top bar's 機器一覧 opens the equipment picker and the faceplate is read-only (F2b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    const entry = page.locator("[data-runtime-equipment-list-entry]");
    await expect(entry).toHaveText("機器一覧");
    const picker = page.getByRole("dialog", {
      name: "機器一覧",
      exact: true,
    });
    // Esc closes the picker and the focus returns to the entry.
    await entry.click();
    await expect(picker).toBeVisible();
    // The note speaks for the Runtime, not the Editor's preview.
    await expect(picker.locator("[data-picker-note]")).toHaveText(
      "一覧から開いた小窓は読むだけです。操作は画面の機器を押して開いた小窓で行います。位置やサイズは保存しません。",
    );
    await page.keyboard.press("Escape");
    await expect(picker).toHaveCount(0);
    await expect(entry).toBeFocused();

    await entry.click();
    await picker
      .locator(`input[value="0199f700-0000-7000-8000-000000000002"]`)
      .check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(rows.locator("[data-operation-disabled]")).toHaveText(
      "配置から開いたときだけ操作できます",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  test("詳細 opens the tuning window with the popup's placement; from the list it is read-only (#311 F5a)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    const tuning = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="tuning"]`,
    );
    const tuningRows = tuning.getByRole("region", { name: "機器の操作" });
    // 配置から開いた小窓の「詳細」は、その配置を引き継いで操作できる。
    await page.locator(pump).first().click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="equipment"]`,
    );
    await popup.getByRole("button", { name: "詳細", exact: true }).click();
    await expect(tuning).toBeVisible();
    await expect(tuning.locator("[data-tuning-row]").first()).toBeVisible();
    await expect(
      tuningRows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled();
    await expect(tuningRows.locator("[data-operation-disabled]")).toHaveCount(
      0,
    );
    await tuning.getByRole("button", { name: "閉じる", exact: true }).click();
    await expect(tuning).toHaveCount(0);
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .click();

    // 一覧から開いた小窓の「詳細」は読むだけ。
    await page.locator("[data-runtime-equipment-list-entry]").click();
    const picker = page.getByRole("dialog", {
      name: "機器一覧",
      exact: true,
    });
    await picker.locator(`input[value="${id}"]`).check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    await popup.getByRole("button", { name: "詳細", exact: true }).click();
    await expect(tuning).toBeVisible();
    await expect(tuningRows.locator("[data-operation-disabled]")).toHaveText(
      "配置から開いたときだけ操作できます",
    );
    await expect(
      tuningRows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();
    await expect(tuning).not.toContainText("SIM");
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  test("reopening the tuning window from another entry drops the draft typed for the old placement (#311 F5a)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="equipment"]`,
    );
    const tuning = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="tuning"]`,
    );
    const draft = tuning
      .getByRole("region", { name: "機器の操作" })
      .getByRole("textbox", { name: /電流 設定/ });
    // 配置から開いた詳細で値を打ち、窓は残したまま小窓を閉じる。
    await page.locator(pump).first().click();
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await draft.fill("50");
    await expect(draft).toHaveValue("50");
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .press("Enter");
    // 一覧から開いた小窓の詳細は同じ窓を読むだけにし、前の下書きを出さない。
    await page.locator("[data-runtime-equipment-list-entry]").click();
    const picker = page.getByRole("dialog", { name: "機器一覧", exact: true });
    await picker.locator(`input[value="${id}"]`).check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await expect(tuning).toHaveCount(1);
    await expect(draft).toBeDisabled();
    await expect(draft).toHaveValue("");
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .press("Enter");
    // 配置から開き直しても古い下書きは戻らず、何も送られない。
    await page.locator(pump).first().press("Enter");
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await expect(draft).toBeEnabled();
    await expect(draft).toHaveValue("");
    // 同じ配置からの前面化では、打った値を保つ。
    await draft.fill("40");
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await expect(draft).toHaveValue("40");
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  /** 読取の購読へ Good の値（電流 0・運転 停止）を 1 回届ける（#311 F5b）。 */
  async function emitGoodReading(page: Page) {
    await expect
      .poll(() =>
        page.evaluate(() => (window as any).__runtimeHost.starts.length),
      )
      .toBeGreaterThan(0);
    const update = structuredClone(
      fixtures.find((item) => item.name === "good")!.update,
    );
    await page.evaluate(
      ({ update }) => {
        const host = (window as any).__runtimeHost;
        host.emit("scada:read", {
          subscriptionId: host.starts.at(-1).subscriptionId,
          update,
        });
      },
      { update },
    );
  }

  test("a writable number cell of the tuning table asks through the faceplate's confirmation (#311 F5b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await emitGoodReading(page);
    const id = "0199f700-0000-7000-8000-000000000002";
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="equipment"]`,
    );
    const tuning = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="tuning"]`,
    );
    await page.locator(pump).first().click();
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await expect(tuning).toBeVisible();
    // 小窓を閉じても窓は残る（重なりでクリックが遮られないように）。
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .press("Enter");
    const grid = tuning.getByRole("grid");
    const cell = tuning.locator(
      "[data-tuning-row='current'] [data-tuning-value]",
    );
    const input = cell.getByRole("textbox");
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await expect(cell).toHaveAttribute("aria-readonly", "false");
    await expect(cell).toHaveAttribute("data-tuning-editable", "");

    // 範囲の外は確認へ進まず、セルの下に誤りを出す。
    await cell.click();
    await expect(input).toBeFocused();
    await input.fill("120");
    await input.press("Enter");
    await expect(cell.locator("[data-tuning-error]")).toHaveText(
      "値が範囲の外です",
    );
    await expect(dialog).toHaveCount(0);
    // Esc で入力をやめ、表へ戻る（窓は閉じない）。
    await input.press("Escape");
    await expect(input).toHaveCount(0);
    await expect(cell.locator("[data-tuning-error]")).toHaveCount(0);
    await expect(grid).toBeFocused();
    await expect(tuning).toBeVisible();

    // 選んだ行で F2 でも入力になる。取消では送らず、焦点は表へ戻る。
    await grid.press("F2");
    await expect(input).toBeFocused();
    await input.fill("50");
    await input.press("Enter");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("button", { name: "取消" })).toBeFocused();
    await expect(
      dialog.locator("[data-operation-confirm-value]"),
    ).toContainText("→ 50");
    await dialog.getByRole("button", { name: "取消" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(input).toHaveCount(0);
    await expect(grid).toBeFocused();
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);

    // Enter で入力し、「設定」→「実行」で 1 件送り、結果は右の盤面に出る。
    await grid.press("Enter");
    await input.fill("50");
    await cell.getByRole("button", { name: "設定", exact: true }).click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(
      tuning
        .getByRole("region", { name: "機器の操作" })
        .locator("[data-operation-slot='current'] [data-operation-result]"),
    ).toContainText("書込みました");
    await expect(grid).toBeFocused();
    const writes = await page.evaluate(
      () => (window as any).__runtimeHost.writes,
    );
    expect(writes).toHaveLength(1);
    expect(writes[0]).toMatchObject({
      equipmentId: id,
      slotName: "current",
      expectedValue: 50,
    });
  });

  test("reopening the tuning window from another entry drops the cell draft (#311 F5b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await emitGoodReading(page);
    const id = "0199f700-0000-7000-8000-000000000002";
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="equipment"]`,
    );
    const tuning = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="tuning"]`,
    );
    const cell = tuning.locator(
      "[data-tuning-row='current'] [data-tuning-value]",
    );
    const input = cell.getByRole("textbox");
    // 配置から開いた詳細のセルで値を打ち、確定せずに小窓を閉じる。
    await page.locator(pump).first().click();
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .press("Enter");
    await cell.click();
    await input.fill("50");
    // 一覧から開いた小窓の詳細で、同じ窓を読むだけにする。
    await page.locator("[data-runtime-equipment-list-entry]").click();
    const picker = page.getByRole("dialog", { name: "機器一覧", exact: true });
    await picker.locator(`input[value="${id}"]`).check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await expect(tuning).toHaveCount(1);
    await expect(input).toHaveCount(0);
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .press("Enter");
    // 配置から開き直しても、古い下書きの入力欄は戻らない。
    await page.locator(pump).first().press("Enter");
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await expect(cell).toHaveAttribute("data-tuning-editable", "");
    await expect(input).toHaveCount(0);
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  test("the tuning table does not edit rows the faceplate cannot write (#311 F5b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await emitGoodReading(page);
    const id = "0199f700-0000-7000-8000-000000000002";
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="equipment"]`,
    );
    const tuning = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="tuning"]`,
    );
    const current = tuning.locator(
      "[data-tuning-row='current'] [data-tuning-value]",
    );
    const running = tuning.locator(
      "[data-tuning-row='running'] [data-tuning-value]",
    );
    await page.locator(pump).first().click();
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .press("Enter");
    await expect(current).toHaveAttribute("aria-readonly", "false");
    // 数値でない行は入力にならない。
    await expect(running).toHaveAttribute("aria-readonly", "true");
    await running.click();
    await expect(running.getByRole("textbox")).toHaveCount(0);
    // 書ける条件を満たさない間は、右の盤面の理由のまま入力にならない。
    await page.evaluate(() => {
      (window as any).__runtimeHost.slotBlocked.current = "condition_not_met";
    });
    await expect(current).toHaveAttribute("aria-readonly", "true");
    await current.click();
    await expect(current.getByRole("textbox")).toHaveCount(0);
    await expect(
      tuning.locator(
        "[data-operation-slot='current'] [data-operation-condition]",
      ),
    ).toHaveText("書ける条件を満たしていません");
    await page.evaluate(() => {
      (window as any).__runtimeHost.slotBlocked.current = null;
    });
    await expect(current).toHaveAttribute("aria-readonly", "false");
    await tuning.getByRole("button", { name: "閉じる", exact: true }).click();

    // 一覧から開いた窓は読むだけで、入力にならない。
    await page.locator("[data-runtime-equipment-list-entry]").click();
    const picker = page.getByRole("dialog", { name: "機器一覧", exact: true });
    await picker.locator(`input[value="${id}"]`).check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    await popup
      .getByRole("button", { name: "詳細", exact: true })
      .press("Enter");
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .press("Enter");
    await expect(current).toHaveAttribute("aria-readonly", "true");
    await current.click();
    await expect(current.getByRole("textbox")).toHaveCount(0);
    await tuning.getByRole("grid").press("Enter");
    await expect(current.getByRole("textbox")).toHaveCount(0);
    await expect(tuning).not.toContainText("SIM");
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  test("the same equipment opened from the list is read-only again after a placement opened it (F2b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled();
    await expect(rows.locator("[data-operation-disabled]")).toHaveCount(0);
    await page.keyboard.press("Escape");

    await page.locator("[data-runtime-equipment-list-entry]").click();
    const picker = page.getByRole("dialog", {
      name: "機器一覧",
      exact: true,
    });
    await picker
      .locator(`input[value="0199f700-0000-7000-8000-000000000002"]`)
      .check();
    await picker
      .getByRole("button", { name: "小窓を表示", exact: true })
      .click();
    await expect(rows.locator("[data-operation-disabled]")).toHaveText(
      "配置から開いたときだけ操作できます",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();
  });

  test("the top bar's 機器一覧 is disabled with a reason when no screen can be shown (F2b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { project: "noScreen" });
    await page.goto("/runtime.html");
    await expect(page.locator(".runtime-empty")).toBeVisible();
    const entry = page.locator("[data-runtime-equipment-list-entry]");
    await expect(entry).toBeDisabled();
    await expect(entry).toHaveAttribute("title", /画面がない/);
  });

  test("a confirmation closes when the Hub changes, and only the one confirmed again is sent (§7.1 の 7)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    const run = rows.getByRole("button", { name: "運転", exact: true });
    await expect(run).toBeEnabled();
    await run.click();
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await expect(dialog).toBeVisible();
    // The server met the same Hub again (a new generation): the values
    // the confirmation was opened on are gone, so it closes unsent.
    await page.evaluate(
      ({ update }) => {
        const host = (window as any).__runtimeHost;
        host.emit("scada:read", {
          subscriptionId: host.starts.at(-1).subscriptionId,
          update,
        });
      },
      {
        update: {
          ...fixtures.find((item) => item.name === "good")!.update,
          sequence: 2,
          sdkGeneration: 2,
          hub: { ...READ_HUB, generation: 2 },
        },
      },
    );
    await expect(dialog).toHaveCount(0);
    await expect(
      rows.locator("[data-operation-slot='running'] [data-operation-notice]"),
    ).toContainText("確認の間に Hub が変わりました。送っていません");
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);

    // Confirmed again on the new values: sent with what it saw.
    await run.click();
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(dialog).toHaveCount(0);
    const writes = await page.evaluate(
      () => (window as any).__runtimeHost.writes,
    );
    expect(writes).toHaveLength(1);
    expect(writes[0].hub).toEqual({ ...READ_HUB, generation: 2 });
  });

  test("while the values from the server are pending, no confirmation opens (§7.1 の 7)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", readHub: null });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(rows.locator("[data-operation-disabled]")).toHaveText(
      "server から Hub の値が届くまで操作を確認できません",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();
  });

  test("a batch confirmation opened while pending binds the Hub only after the operator checks (#519)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, {
      operation: "ready",
      batchTable: true,
      readHub: null,
    });
    await page.goto("/runtime.html");
    const tableId = "0199f6ab-0000-7000-8000-0000000008c2";
    const table = page.locator(`g[data-object-id='${tableId}']`);
    await table.locator('[data-table-select="0"]').click();
    await table.locator('[data-table-batch-action="0"]').click();
    const dialog = page.locator("[data-table-batch-dialog]");
    const execute = dialog.locator("[data-table-batch-execute]");
    await expect(dialog.locator("[data-table-batch-row]")).toHaveCount(1);
    // Pending: the sentence says so and nothing can be run.
    await expect(dialog.locator("[data-table-batch-hub]")).toBeVisible();
    await expect(dialog.locator("[data-table-batch-bind]")).toHaveCount(0);
    await expect(execute).toBeDisabled();
    // The values arrive: still not bound by itself.
    await page.evaluate(
      ({ update }) => {
        const host = (window as any).__runtimeHost;
        host.emit("scada:read", {
          subscriptionId: host.starts.at(-1).subscriptionId,
          update,
        });
      },
      {
        update: {
          ...fixtures.find((item) => item.name === "good")!.update,
          sequence: 1,
          sdkGeneration: 1,
          hub: READ_HUB,
        },
      },
    );
    const bind = dialog.locator("[data-table-batch-bind]");
    await expect(bind).toBeVisible();
    await expect(dialog.locator("[data-table-batch-arrived]")).toContainText(
      "Hub の値が届きました",
    );
    await expect(dialog.locator("[data-table-batch-hub]")).toHaveCount(0);
    await expect(execute).toBeDisabled();
    // Only the operator's check binds the arrived pair.
    await bind.click();
    await expect(bind).toHaveCount(0);
    await expect(execute).toBeEnabled();
    // The same pair arriving again keeps the confirmation open.
    await page.evaluate(
      ({ update }) => {
        const host = (window as any).__runtimeHost;
        host.emit("scada:read", {
          subscriptionId: host.starts.at(-1).subscriptionId,
          update,
        });
      },
      {
        update: {
          ...fixtures.find((item) => item.name === "good")!.update,
          sequence: 2,
          sdkGeneration: 1,
          hub: READ_HUB,
        },
      },
    );
    await expect(execute).toBeEnabled();
    await execute.click();
    await expect(dialog.locator("[data-table-batch-progress]")).toContainText(
      "一括を終えました",
    );
    const batches = await page.evaluate(
      () => (window as any).__runtimeHost.batches,
    );
    expect(batches).toHaveLength(1);
    expect(batches[0].hub).toEqual(READ_HUB);
  });

  test("a button asks with 取消 focused and 実行 sends operation_write", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(rows.locator("[data-operation-banner]")).toHaveText(
      "初期設定中: ログインなしで書込みできます",
    );
    // An input outside the range is stopped before the confirmation.
    await rows.getByRole("textbox", { name: /電流 設定/ }).fill("120");
    await rows.getByRole("button", { name: "設定" }).click();
    await expect(rows.getByRole("alert")).toHaveText("値が範囲の外です");
    await expect(page.getByRole("dialog", { name: "操作の確認" })).toHaveCount(
      0,
    );

    await rows.getByRole("button", { name: "運転", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("button", { name: "取消" })).toBeFocused();
    await expect(
      dialog.locator("[data-operation-confirm-value]"),
    ).toContainText("→ 運転（true）");
    await dialog.getByRole("button", { name: "実行" }).click();
    await expect(dialog).toHaveCount(0);
    const result = rows.locator(
      "[data-operation-slot='running'] [data-operation-result]",
    );
    await expect(result).toContainText("書込みました");
    await expect(result).toContainText("要求値 運転（true）");
    const writes = await page.evaluate(
      () => (window as any).__runtimeHost.writes,
    );
    expect(writes).toEqual([
      {
        projectId: sample.manifest.projectId,
        projectDigest: "00",
        screenId: expect.any(String),
        objectId: expect.any(String),
        equipmentId: "0199f700-0000-7000-8000-000000000002",
        slotName: "running",
        expectedValue: true,
        buttonIndex: 0,
        hub: READ_HUB,
      },
    ]);
    const objectId = await page
      .locator(pump)
      .first()
      .getAttribute("data-object-id");
    expect(writes[0].objectId).toBe(objectId);
  });

  test("a press write Text sends one operation_write with the confirmed input (#312 W1b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", pressWrite: true });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    const placement = page.locator(pump).first();
    const target = placement.locator('[data-press-write="current"]');
    await target.click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    const input = popup.getByRole("textbox");
    await expect(input).toBeFocused();
    await expect(popup.locator("[data-operation-simulated]")).toHaveCount(0);
    await input.fill("40");
    // 確認へ進めた Enter の押しっぱなしでは送らない。
    await page.keyboard.down("Enter");
    await expect(popup.locator("[data-press-write-confirm]")).toContainText(
      "→ 40",
    );
    await page.keyboard.down("Enter");
    await page.keyboard.up("Enter");
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
    await page.keyboard.press("Enter");
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    const writes = await page.evaluate(
      () => (window as any).__runtimeHost.writes,
    );
    expect(writes).toEqual([
      {
        projectId: sample.manifest.projectId,
        projectDigest: "00",
        screenId: expect.any(String),
        objectId: await placement.getAttribute("data-object-id"),
        equipmentId: id,
        slotName: "current",
        expectedValue: 40,
        input: "40",
        hub: READ_HUB,
      },
    ]);
    await expect(popup).toHaveCount(0);
  });

  test("a screen table cell sends one operation_write with its cell (#312 W3b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", tableCell: true });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    const table = page.locator(
      "g[data-object-id='0199f6ab-0000-7000-8000-0000000008c1']",
    );
    await expect(table).not.toHaveAttribute("role", "button");
    const target = table.locator('[data-press-write-cell="0:1"]');
    await expect(target).toHaveAttribute(
      "aria-label",
      "P-101 電流 設定 を書く",
    );
    await target.click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    const input = popup.getByRole("textbox");
    await expect(input).toBeFocused();
    // セルの format.decimals（1 桁）を超える桁は確認へ進まない。
    await input.fill("40.25");
    await input.press("Enter");
    await expect(popup.locator("[data-press-write-confirm]")).toHaveCount(0);
    await input.fill("40.5");
    await input.press("Enter");
    await expect(popup.locator("[data-press-write-confirm]")).toContainText(
      "→ 40.5",
    );
    await page.keyboard.press("Enter");
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([
      {
        projectId: sample.manifest.projectId,
        projectDigest: "00",
        screenId: sample.screens[0].id,
        objectId: "0199f6ab-0000-7000-8000-0000000008c1",
        equipmentId: id,
        slotName: "current",
        expectedValue: 40.5,
        cell: { row: 0, column: 1 },
        input: "40.5",
        hub: READ_HUB,
      },
    ]);
  });

  test("a press write Text focuses its input once a slow first view answers (#312 W1b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", pressWrite: true });
    await page.addInitScript(() => {
      const wait = setInterval(() => {
        const host = (window as any).__runtimeHost;
        if (host) {
          host.viewDelayMs = 1_500;
          clearInterval(wait);
        }
      });
    });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    await page
      .locator(pump)
      .first()
      .locator('[data-press-write="current"]')
      .click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    const input = popup.getByRole("textbox");
    await expect(input).toBeEnabled({ timeout: 10_000 });
    await expect(input).toBeFocused();
    // 全選択されているので、そのまま打つと置き換わる。
    await page.keyboard.type("41");
    await expect(input).toHaveValue("41");
  });

  test("a press write result marks the element that sent it, not one pressed later (#312 W1b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", pressWrite: true });
    await page.goto("/runtime.html");
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.writeDelayMs = 1_500;
      host.writeOutcome = "failed";
      host.writeReason = "WriteFailed";
    });
    const id = "0199f700-0000-7000-8000-000000000002";
    const placement = page.locator(pump).first();
    await placement.locator('[data-press-write="running"]').click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    await popup.getByRole("button", { name: "運転", exact: true }).click();
    await popup.getByRole("button", { name: "実行" }).click();
    // 送信中に同じ機器の別の要素を押して小窓の中身を替える（小窓が要素に重なるので直接押す）。
    await placement
      .locator('[data-press-write="current"]')
      .dispatchEvent("click");
    await expect(popup.getByRole("textbox")).toBeVisible();
    await expect
      .poll(() =>
        page.evaluate(() => (window as any).__runtimeHost.writes.length),
      )
      .toBe(1);
    // 前の要求の結果（不成立）の印は、送った要素（running）にだけ付く。
    await expect(
      placement.locator('[data-press-write="running"][data-press-write-mark]'),
    ).toHaveCount(1, { timeout: 10_000 });
    await expect(
      placement.locator('[data-press-write="current"][data-press-write-mark]'),
    ).toHaveCount(0);
  });

  test("a press write popup stays open when the value is edited during the success display (#312 W1b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", pressWrite: true });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    await page
      .locator(pump)
      .first()
      .locator('[data-press-write="current"]')
      .click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    const input = popup.getByRole("textbox");
    await input.fill("40");
    await page.keyboard.press("Enter");
    await page.keyboard.press("Enter");
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    // 成功の表示の間（1 秒）に入力を変えると、閉じる予定をやめる。
    await input.fill("41");
    await page.waitForTimeout(1_500);
    await expect(popup).toBeVisible();
    await expect(input).toHaveValue("41");
  });

  test("a press write result that returns after the screen changed leaves no mark (#312 W1b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", pressWrite: true });
    await page.goto("/runtime.html");
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.writeDelayMs = 1_500;
      host.writeOutcome = "failed";
      host.writeReason = "WriteFailed";
    });
    const id = "0199f700-0000-7000-8000-000000000002";
    const placement = page.locator(pump).first();
    await placement.locator('[data-press-write="running"]').click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    await popup.getByRole("button", { name: "運転", exact: true }).click();
    await popup.getByRole("button", { name: "実行" }).click();
    // 送信を始めたら「閉じる」になり、閉じても取り消さないと出る。
    await expect(
      popup.getByRole("button", { name: "閉じる", exact: true }),
    ).toBeVisible();
    await expect(popup.getByText(/取り消されません/)).toBeVisible();
    // 応答の前に画面を替えて戻る（戻った後に前の書込みの応答が返る）。
    await page
      .locator('[data-object-id="0199f6ab-0000-7000-8000-0000000008a2"]')
      .dispatchEvent("click");
    const back = page.locator(
      '[data-object-id="0199f6ab-0000-7000-8000-0000000008a3"]',
    );
    await expect(back).toHaveCount(1);
    await back.dispatchEvent("click");
    await expect(back).toHaveCount(0);
    await expect(
      placement.locator('[data-press-write="running"]'),
    ).toBeVisible();
    await page.waitForTimeout(2_500);
    await expect(placement.locator("[data-press-write-mark]")).toHaveCount(0);
  });

  test("a press write bool Text chooses a button and asks with 取消 focused (#312 W1b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", pressWrite: true });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    await page
      .locator(pump)
      .first()
      .locator('[data-press-write="running"]')
      .click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    await expect(popup.getByRole("textbox")).toHaveCount(0);
    await popup.getByRole("button", { name: "運転", exact: true }).click();
    await expect(popup.locator("[data-press-write-confirm]")).toContainText(
      "→ 運転（true）",
    );
    await expect(popup.getByRole("button", { name: "取消" })).toBeFocused();
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toMatchObject([
      { slotName: "running", buttonIndex: 0, expectedValue: true },
    ]);
  });

  for (const kind of ["switch", "text"] as const) {
    test(`a press write confirmation closed by a Hub change explains it and re-confirms on the new Hub (${kind}) (#519)`, async ({
      page,
    }) => {
      await mockRuntimeHost(
        page,
        kind === "switch"
          ? { operation: "ready", switchShape: true }
          : { operation: "ready", pressWrite: true },
      );
      await page.goto("/runtime.html");
      const id = "0199f700-0000-7000-8000-000000000002";
      const placement = page.locator(pump).first();
      await placement
        .locator(
          kind === "switch"
            ? '[data-press-write="running"][data-press-write-button="1"]'
            : '[data-press-write="current"]',
        )
        .click();
      const popup = page.locator(
        `[data-preview-popup="${id}"][data-popup-kind="write"]`,
      );
      if (kind === "text") {
        await popup.getByRole("textbox").fill("40");
        await page.keyboard.press("Enter");
      }
      await expect(popup.locator("[data-press-write-confirm]")).toBeVisible();
      await page.evaluate(
        ({ update }) => {
          const host = (window as any).__runtimeHost;
          host.emit("scada:read", {
            subscriptionId: host.starts.at(-1).subscriptionId,
            update,
          });
        },
        {
          update: {
            ...fixtures.find((item) => item.name === "good")!.update,
            sequence: 2,
            sdkGeneration: 2,
            hub: { ...READ_HUB, generation: 2 },
          },
        },
      );
      await expect(popup.locator("[data-press-write-confirm]")).toHaveCount(0);
      await expect(popup.locator("[data-press-write-stale]")).toContainText(
        "確認の間に Hub が変わりました。送っていません",
      );
      expect(
        await page.evaluate(() => (window as any).__runtimeHost.writes),
      ).toEqual([]);
      await popup.getByRole("button", { name: "確かめ直す" }).click();
      await expect(popup.locator("[data-press-write-confirm]")).toBeVisible();
      await expect(popup.locator("[data-press-write-stale]")).toHaveCount(0);
      await popup.getByRole("button", { name: "実行" }).click();
      await expect(popup.locator("[data-press-write-result]")).toContainText(
        "書込みました",
      );
      const writes = await page.evaluate(
        () => (window as any).__runtimeHost.writes,
      );
      expect(writes).toHaveLength(1);
      expect(writes[0].hub).toEqual({ ...READ_HUB, generation: 2 });
    });
  }

  test("a switch button asks its own value with 取消 focused and sends it (#312 W2b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", switchShape: true });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    await page
      .locator(pump)
      .first()
      .locator('[data-press-write="running"][data-press-write-button="1"]')
      .click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    // 選択を挟まずに押したボタンの確認。
    await expect(popup.getByRole("group")).toHaveCount(0);
    await expect(popup.locator("[data-press-write-confirm]")).toContainText(
      "→ 停止（false）",
    );
    await expect(popup.getByRole("button", { name: "取消" })).toBeFocused();
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator("[data-press-write-result]")).toContainText(
      "書込みました",
    );
    const writes = await page.evaluate(
      () => (window as any).__runtimeHost.writes,
    );
    expect(writes).toMatchObject([
      { slotName: "running", buttonIndex: 1, expectedValue: false },
    ]);
    // 押した子の要素は要求に入れない（objectId は Symbol の配置）。
    expect(Object.keys(writes[0])).not.toContain("cell");

    // 失敗の結果は切替スイッチに 1 つだけ「!」を出す（最初のボタンの左上）。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.writeOutcome = "failed";
      host.writeReason = "WriteFailed";
    });
    const placement = page.locator(pump).first();
    await expect(popup).toHaveCount(0);
    await placement
      .locator('[data-press-write="running"][data-press-write-button="0"]')
      .click();
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator("[data-press-write-result]")).toBeVisible();
    await expect(
      placement.locator(
        '[data-press-write-result-mark="0199f6ab-0000-7000-8000-0000000008b1"]',
      ),
    ).toHaveCount(1);
    await expect(
      placement.locator(
        '[data-press-write="running"][data-press-write-button="0"][data-press-write-mark]',
      ),
    ).toHaveCount(1);
    await expect(placement.locator("[data-press-write-mark]")).toHaveCount(1);
  });

  test("pressing the same switch again while it sends keeps that send, and its slow answer does not clear a later mark (#470 review)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", switchShape: true });
    await page.goto("/runtime.html");
    await page.evaluate(() => {
      (window as any).__runtimeHost.writeDelayMs = 2_500;
    });
    const id = "0199f700-0000-7000-8000-000000000002";
    const placement = page.locator(pump).first();
    const button = (index: number) =>
      placement.locator(
        `[data-press-write="running"][data-press-write-button="${index}"]`,
      );
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    const writes = () =>
      page.evaluate(() => (window as any).__runtimeHost.writes.length);
    // 先の送信（運転、成功が遅れて返る）。
    await button(0).click();
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator(".sending")).toBeVisible();
    // 送信中に別のボタンを押し直しても小窓は作り直さず、送信中のまま。
    await button(1).dispatchEvent("click");
    await expect(popup).toHaveCount(1);
    await expect(popup.locator(".sending")).toBeVisible();
    await expect(popup.locator("[data-press-write-confirm]")).toHaveCount(0);
    expect(await writes()).toBe(1);

    // 送信中に小窓を閉じ、後の操作（停止）は拒否される。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.writeDelayMs = 0;
      host.writeOutcome = "failed";
      host.writeReason = "WriteFailed";
    });
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .click();
    await expect(popup).toHaveCount(0);
    await button(1).click();
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator("[data-press-write-result]")).toBeVisible();
    await expect(placement.locator("[data-press-write-mark]")).toHaveCount(1);
    expect(await writes()).toBe(2);
    // 先の遅い成功が返っても、後の失敗の「!」は消えない。
    await page.waitForTimeout(3_000);
    await expect(placement.locator("[data-press-write-mark]")).toHaveCount(1);
    expect(await writes()).toBe(2);
  });

  test("cancelling a later button of the same switch keeps the slow failure of the earlier send (#470 review)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", switchShape: true });
    await page.goto("/runtime.html");
    // 先の送信（運転）は遅れて失敗が返る（結果は受けた時点の設定で返る）。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.writeDelayMs = 2_500;
      host.writeOutcome = "failed";
      host.writeReason = "WriteFailed";
    });
    const id = "0199f700-0000-7000-8000-000000000002";
    const placement = page.locator(pump).first();
    const button = (index: number) =>
      placement.locator(
        `[data-press-write="running"][data-press-write-button="${index}"]`,
      );
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    const writes = () =>
      page.evaluate(() => (window as any).__runtimeHost.writes.length);
    await button(0).click();
    await popup.getByRole("button", { name: "実行" }).click();
    await expect(popup.locator(".sending")).toBeVisible();
    // 送信中に小窓を閉じ、同じスイッチの「停止」を確認の段で取消す（送らない）。
    await popup
      .getByRole("button", { name: "小窓を閉じる", exact: false })
      .click();
    await expect(popup).toHaveCount(0);
    await button(1).click();
    await expect(popup.locator("[data-press-write-confirm]")).toBeVisible();
    await popup.getByRole("button", { name: "取消", exact: true }).click();
    await expect(popup).toHaveCount(0);
    expect(await writes()).toBe(1);
    // 先の失敗が返ると「!」が出る（未送信の取消は結果の世代を変えない）。
    await expect(placement.locator("[data-press-write-mark]")).toHaveCount(1, {
      timeout: 6_000,
    });
    expect(await writes()).toBe(1);
  });

  test("a switch the host blocks opens with the reason and sends nothing (#312 W2b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, {
      operation: "hubUnsupported",
      switchShape: true,
    });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    await page
      .locator(pump)
      .first()
      .locator('[data-press-write="running"][data-press-write-button="0"]')
      .click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    await expect(popup.locator("[data-press-write-blocked]")).not.toBeEmpty();
    await expect(popup.locator("[data-press-write-confirm]")).toHaveCount(0);
    await expect(popup.locator("[data-press-write-choice]")).toContainText(
      "運転 を書く",
    );
    await expect(popup.getByRole("button", { name: "実行" })).toBeDisabled();
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  test("a press write Text the host blocks opens with the reason and sends nothing (#312 W1b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, {
      operation: "hubUnsupported",
      pressWrite: true,
    });
    await page.goto("/runtime.html");
    const id = "0199f700-0000-7000-8000-000000000002";
    await page
      .locator(pump)
      .first()
      .locator('[data-press-write="current"]')
      .click();
    const popup = page.locator(
      `[data-preview-popup="${id}"][data-popup-kind="write"]`,
    );
    await expect(popup.locator("[data-press-write-blocked]")).not.toBeEmpty();
    await expect(popup.getByRole("textbox")).toBeDisabled();
    await expect(popup.getByRole("button", { name: "実行" })).toBeDisabled();
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });

  test("an open faceplate reads the host again and is released when busy ends", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.addInitScript(() => {
      const wait = setInterval(() => {
        const host = (window as any).__runtimeHost;
        if (host) {
          host.operationBlocked = "busy";
          clearInterval(wait);
        }
      });
    });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    const run = rows.getByRole("button", { name: "運転", exact: true });
    await expect(run).toBeDisabled();
    // Another write ends: the next read releases the rows without reopening.
    await page.evaluate(() => {
      (window as any).__runtimeHost.operationBlocked = null;
    });
    await expect(run).toBeEnabled({ timeout: 10_000 });
  });

  test("a faceplate whose reads take longer than the refresh still loads", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.addInitScript(() => {
      const wait = setInterval(() => {
        const host = (window as any).__runtimeHost;
        if (host) {
          host.viewDelayMs = 2_500;
          clearInterval(wait);
        }
      });
    });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled({ timeout: 10_000 });
  });

  test("実行 keeps focus inside the faceplate while the answer is held (#311 F4b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.evaluate(() => {
      (window as any).__runtimeHost.writeDelayMs = 3000;
    });
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    const run = rows.getByRole("button", { name: "運転", exact: true });
    await run.click();
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await dialog.getByRole("button", { name: "実行" }).press("Enter");
    await expect(dialog).toHaveCount(0);
    // 送信中は開いた元のボタンも押せないので、焦点は操作の欄に置く（body へ落とさない）。
    await expect(run).toBeDisabled();
    await expect(rows).toBeFocused();
    await expect(
      rows.locator("[data-operation-slot='running'] [data-operation-result]"),
    ).toContainText("書込みました");
  });

  test("a write whose answer is lost reads as unknown, not as refused", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.evaluate(() => {
      (window as any).__runtimeHost.writeLost = true;
    });
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await rows.getByRole("button", { name: "運転", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await dialog.getByRole("button", { name: "実行" }).click();
    const slot = rows.locator("[data-operation-slot='running']");
    const notice = slot.locator("[data-operation-notice]");
    await expect(notice).toContainText(
      "結果不明。現在値と実行記録を確認してください",
    );
    await expect(notice).toContainText("要求値 運転（true）");
    await expect(slot).not.toContainText("受け付けませんでした");
    // Another operation's row arrives in the record: it is shown, and the
    // notice of the lost answer stays (the two cannot be matched).
    await page.evaluate(() => {
      (window as any).__runtimeHost.latest = {
        id: "another-operation",
        state: "finished",
        outcome: "refused",
        reason: "busy",
        requestedAtMs: Date.UTC(2026, 10, 19, 1, 2, 3),
        finishedAtMs: Date.UTC(2026, 10, 19, 1, 2, 4),
        tag: "Plant.Run",
        value: false,
        auditId: null,
      };
    });
    await expect(slot.locator("[data-operation-result]")).toContainText(
      "送っていません",
      { timeout: 10_000 },
    );
    await expect(notice).toContainText(
      "結果不明。現在値と実行記録を確認してください",
    );
  });
});

test.describe("the faceplate's tag-out (#315 T3b)", () => {
  const pump = "[data-equipment-link='0199f700-0000-7000-8000-000000000002']";

  test("Runtime places and removes a tag; while the server waits it is not established and cannot be cancelled (#315 T2b, #502)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled();

    // 掛ける小窓は §7 の注記（すべての端末を止める）を出し、掛けられる。
    await rows.getByRole("button", { name: "札を掛ける" }).click();
    const place = page.getByRole("dialog", { name: "札を掛ける" });
    await expect(place.locator("[data-tagout-note]")).toContainText(
      "すべての端末の SCADA からの操作を止めます",
    );
    await expect(place.locator("[data-tagout-note]")).toContainText(
      "現場の盤からの操作は止まりません",
    );
    await expect(place.locator("[data-tagout-locked]")).toHaveCount(0);
    await place.locator("[data-tagout-reason]").fill("ポンプの点検");
    // server が先に始まった書込みの終わりを待っている間（#502 オーナー）。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tagoutChangeHold = new Promise<void>(
        (done) => (host.releaseTagoutChange = done),
      );
    });
    await place.getByRole("button", { name: "掛ける" }).click();
    await expect(place.locator("[data-tagout-pending]")).toHaveText(
      "札はまだ成立していません（先に始まった書込みの終わりを待っています）",
    );
    // 取消のように見せない。
    await expect(place.getByRole("button", { name: "取消" })).toHaveCount(0);
    await expect(
      place.locator(".actions").getByRole("button", { name: "閉じる" }),
    ).toBeDisabled();
    await expect(rows.locator("[data-tagout-tag]")).toHaveCount(0);
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tagoutChangeHold = null;
      host.releaseTagoutChange();
    });
    await expect(place).toBeHidden();
    await expect(rows.locator("[data-tagout-tag]")).toHaveAccessibleName(
      "札: 未ログイン・ポンプの点検",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();

    // 外すときも待つ間は「まだ外れていません」。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tagoutChangeHold = new Promise<void>(
        (done) => (host.releaseTagoutChange = done),
      );
    });
    await rows.locator("[data-tagout-tag]").click();
    const remove = page.getByRole("dialog", { name: "札を外す" });
    await expect(remove.locator("[data-tagout-note]")).toContainText(
      "すべての端末の SCADA からの操作を止めます",
    );
    await remove.getByRole("button", { name: "外す" }).click();
    await expect(remove.locator("[data-tagout-pending]")).toContainText(
      "札はまだ外れていません",
    );
    await expect(
      remove.locator(".actions").getByRole("button", { name: "閉じる" }),
    ).toBeDisabled();
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tagoutChangeHold = null;
      host.releaseTagoutChange();
    });
    await expect(remove).toBeHidden();
    await expect(
      rows.getByRole("button", { name: "札を掛ける" }),
    ).toBeVisible();
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled();
  });

  test("in operation the dialog names the user and does not send without the permission (tagout-operator-identity §7)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", mayOperate: false });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await rows.getByRole("button", { name: "札を掛ける" }).click();
    const place = page.getByRole("dialog", { name: "札を掛ける" });
    await expect(place.locator("[data-tagout-operator]")).toHaveText(
      "ローカル",
    );
    await expect(place.locator("[data-tagout-locked]")).toHaveText(
      "札の掛け外しには、機器操作の権限を持つ利用者のログインが必要です",
    );
    await expect(place.locator("[data-tagout-note]")).toHaveCount(0);
    await place.locator("[data-tagout-reason]").fill("ポンプの点検");
    await expect(place.getByRole("button", { name: "掛ける" })).toBeDisabled();
    await place.getByRole("button", { name: "取消" }).click();
    await expect(rows.locator("[data-tagout-tag]")).toHaveCount(0);
  });

  test("a lost place is never sent again from its dialog, also after reopening it (#492, #489)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await rows.getByRole("button", { name: "札を掛ける" }).click();
    const place = page.getByRole("dialog", { name: "札を掛ける" });
    await place.locator("[data-tagout-reason]").fill("点検");
    // 応答を失う（記録されたかは分からない）。
    await page.evaluate(() => {
      (window as any).__runtimeHost.tagoutError = "unreachable";
    });
    await place.getByRole("button", { name: "掛ける" }).click();
    const lost = place.locator("[data-tagout-unknown-outcome]");
    await expect(lost).toContainText("記録されたかは分かりません");
    // 一覧に変化が見えなくても「成立しなかった」とは言わない（#489）。
    await expect(lost).not.toContainText("成立しませんでした");
    await expect(place.getByRole("button", { name: "掛ける" })).toHaveCount(0);
    await expect(
      place.getByRole("button", { name: "状態を再確認" }),
    ).toBeVisible();
    await place
      .locator(".actions")
      .getByRole("button", { name: "閉じる" })
      .click();
    await expect(place).toBeHidden();

    // 開き直しても送らせず、状態を再確認だけを出す（#492）。
    await page.evaluate(() => {
      (window as any).__runtimeHost.tagoutError = null;
    });
    // mock の誤りは一覧の読取も止めていたので、札の欄で読み直す。
    await rows.locator("[data-tagout-retry]").click();
    await rows.getByRole("button", { name: "札を掛ける" }).click();
    await expect(place.locator("[data-tagout-unknown-outcome]")).toContainText(
      "前に送った掛け外しの応答がありませんでした",
    );
    await expect(place.getByRole("button", { name: "掛ける" })).toHaveCount(0);
    await place.getByRole("button", { name: "状態を再確認" }).click();
    // 一覧を読めても、札が無いうちは前の要求の結果を確定しない（#506 オーナー）。
    await expect(place.locator("[data-tagout-unknown-outcome]")).toContainText(
      "前の要求の結果は分かりません",
    );
    await expect(place.getByRole("button", { name: "掛ける" })).toHaveCount(0);

    // 別の端末の札が見えても、前の要求の終わりは分からない。その札が外れた
    // 後に開き直しても送らせない（#506 オーナー）。
    await page.evaluate((projectId) => {
      const host = (window as any).__runtimeHost;
      host.tags.push({
        id: "tag-b",
        projectId,
        equipmentId: "0199f700-0000-7000-8000-000000000002",
        equipmentCode: "P-101",
        placedBy: "未ログイン",
        placedAtMs: Date.now(),
        placedFrom: { id: "t-b", name: "B 端末" },
        reason: "別の端末で点検",
        targets: [],
      });
      host.emit("tagout_changed", null);
    }, sample.manifest.projectId);
    await place.getByRole("button", { name: "状態を再確認" }).click();
    await expect(place.locator("[data-tagout-unknown-outcome]")).toContainText(
      "前の要求の結果は分かりません",
    );
    await place
      .locator(".actions")
      .getByRole("button", { name: "閉じる" })
      .click();
    await expect(rows.locator("[data-tagout-tag]")).toBeVisible();
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tags.length = 0;
      host.emit("tagout_changed", null);
    });
    await rows.getByRole("button", { name: "札を掛ける" }).click();
    await expect(place.locator("[data-tagout-unknown-outcome]")).toContainText(
      "前に送った掛け外しの応答がありませんでした",
    );
    await expect(place.getByRole("button", { name: "掛ける" })).toHaveCount(0);
    const placed = await page.evaluate(
      () =>
        (window as any).__runtimeHost.calls.filter(
          (call: string) => call === "tagout_place",
        ).length,
    );
    expect(placed).toBe(1);
  });

  test("the host's check names the tag before the confirmation and in the write's answer (#315 T2b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    const tag = {
      id: "tag-other",
      projectId: "another-project",
      equipmentId: "x",
      equipmentCode: "P-201",
      placedBy: "山田",
      placedBySource: "verified",
      placedById: "h-yamada",
      placedAtMs: Date.UTC(2026, 11, 8, 1, 2, 3),
      placedFrom: { id: "t-b", name: "B 端末" },
      reason: "共通の書込先の点検",
      targets: ["Plant.Run"],
    };
    // 別の Project の札が共通の書込先に掛かっている（写しでは当たらない、#492）。
    await page.addInitScript((tag) => {
      const host = (window as any).__runtimeHost;
      host.slotBlocked = { running: "tagged_out" };
      host.slotTaggedOut = { running: tag };
    }, tag);
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    const running = rows.locator("[data-operation-slot='running']");
    await expect(running.locator("[data-operation-condition]")).toContainText(
      "操作禁止の札が掛かっています（山田・",
    );
    await expect(running.locator("[data-operation-condition]")).toContainText(
      "共通の書込先の点検",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();

    // 確認の後に掛かった札は、書込みの答えに札の中身が出る。
    await page.evaluate((tag) => {
      const host = (window as any).__runtimeHost;
      host.slotBlocked = {};
      host.slotTaggedOut = {};
      host.writeOutcome = "refused";
      host.writeReason = "tagged_out";
      host.writeTaggedOut = tag;
    }, tag);
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled();
    await rows.getByRole("button", { name: "運転", exact: true }).click();
    const dialog = page.getByRole("dialog", { name: "操作の確認" });
    await dialog.getByRole("button", { name: "実行" }).click();
    const result = running.locator("[data-operation-result]");
    await expect(result).toContainText("操作禁止の札が掛かっています（山田・");
    await expect(result).toContainText("共通の書込先の点検");

    // server を使えない元の理由（3a）。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.operationBlocked = "tag_unknown";
      host.viewTagUnknownCause = "not_registered";
    });
    await expect(rows.locator("[data-operation-disabled]")).toHaveText(
      "札を確かめられないため書けません（理由: この端末は scada-server に未登録）",
    );
  });

  test("a tag placed elsewhere shows up through tagout_changed", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(
      rows.getByRole("button", { name: "札を掛ける" }),
    ).toBeVisible();
    // 別の端末が掛けた札が server の知らせで届く。
    await page.evaluate((projectId) => {
      const host = (window as any).__runtimeHost;
      host.tags.push({
        id: "tag-b",
        projectId,
        equipmentId: "0199f700-0000-7000-8000-000000000002",
        equipmentCode: "P-101",
        placedBy: "未ログイン",
        placedAtMs: Date.now(),
        placedFrom: { id: "t-b", name: "B 端末" },
        reason: "別の端末で点検",
        targets: [],
      });
      host.emit("tagout_changed", null);
    }, sample.manifest.projectId);
    await expect(rows.locator("[data-tagout-tag]")).toHaveAccessibleName(
      "札: 未ログイン・別の端末で点検",
    );
    await expect(rows.locator("[data-operation-disabled]")).toContainText(
      "操作禁止の札が掛かっています（未ログイン・",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();

    // 外す小窓は札の中身を見せ、外せる（#315 T2b）。
    await rows.locator("[data-tagout-tag]").click();
    const remove = page.getByRole("dialog", { name: "札を外す" });
    await expect(remove).toContainText("B 端末");
    await expect(remove.locator("[data-tagout-locked]")).toHaveCount(0);
    await expect(remove.getByRole("button", { name: "外す" })).toBeEnabled();
  });

  test("a tag can be placed again while the server waits for reconciling (S9b-5 段 32, #505)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.addInitScript(() => {
      (window as any).__runtimeHost.tagoutState = {
        state: "needs_reconcile",
        cause: "restored",
      };
    });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    // 照合待ちは「札を確かめられません」と一緒に掛ける入口を出す。
    await expect(rows.locator("[data-tagout-unknown]")).toHaveText(
      "札を確かめられません",
    );
    await expect(rows.locator("[data-operation-disabled]")).toContainText(
      "照合を待っています",
    );
    await rows.getByRole("button", { name: "札を掛ける" }).click();
    const place = page.getByRole("dialog", { name: "札を掛ける" });
    await expect(place.locator("[data-tagout-locked]")).toHaveCount(0);
    await place.locator("[data-tagout-reason]").fill("掛け直し");
    await place.getByRole("button", { name: "掛ける" }).click();
    await expect(place).toBeHidden();
    // 掛け直した札を出し、照合済みまで操作の行は押せないまま。
    await expect(rows.locator("[data-tagout-tag]")).toHaveAccessibleName(
      "札: 未ログイン・掛け直し",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();

    // 札の無い別の機器（P-102）も、照合待ちの理由で押せないまま。掛け直した機器は
    // 札だけでも止まるので、段 32 の要件（照合済みまで書けない）はここで区別して守る。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.operationBlocked = "tag_unknown";
      host.viewTagUnknownCause = "tag_unknown";
      host.emit("tagout_changed", null);
    });
    await page
      .locator("[data-equipment-link='0199f700-0000-7000-8000-000000000003']")
      .first()
      .click();
    const spare = page
      .getByRole("dialog", { name: /P-102/ })
      .getByRole("region", { name: "機器の操作" });
    await expect(spare.locator("[data-tagout-tag]")).toHaveCount(0);
    await expect(spare.locator("[data-operation-disabled]")).toHaveText(
      "札を確かめられないため書けません（理由: scada-server の札が現場との照合を待っているか、札の記録を読めない）",
    );
    await expect(
      spare.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();
  });

  test("tags that cannot be read stop the rows", async ({ page }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.addInitScript(() => {
      // 読込より前に失敗させる（init script は mock の後に走る）。
      (window as any).__runtimeHost.tagoutError = "unreachable";
    });
    await page.goto("/runtime.html");
    await page.locator(pump).first().click();
    const rows = page.getByRole("region", { name: "機器の操作" });
    await expect(rows.locator("[data-tagout-unknown]")).toHaveText(
      "札を確かめられません",
    );
    await expect(rows.locator("[data-operation-disabled]")).toHaveText(
      "札を確かめられないため書けません（scada-server に接続できません）",
    );
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeDisabled();

    // 読み直すと、server に届けば札の欄と操作の行が戻る（#492 Codex）。
    await page.evaluate(() => {
      (window as any).__runtimeHost.tagoutError = null;
    });
    await rows.locator("[data-tagout-retry]").click();
    await expect(
      rows.getByRole("button", { name: "札を掛ける" }),
    ).toBeVisible();
    await expect(
      rows.getByRole("button", { name: "運転", exact: true }),
    ).toBeEnabled();
  });
});

test.describe("the top bar's tag list (#315 T4a)", () => {
  const pumpId = "0199f700-0000-7000-8000-000000000002";
  const tagOf = (overrides: Record<string, unknown>) => ({
    id: "tag-a",
    projectId: sample.manifest.projectId,
    equipmentId: pumpId,
    equipmentCode: "P-101",
    placedBy: "未ログイン",
    placedAtMs: Date.UTC(2026, 11, 7, 1, 2, 3),
    placedFrom: { id: "t-b", name: "B 端末" },
    reason: "点検",
    targets: [],
    ...overrides,
  });

  test("shows 札 0, then the count through tagout_changed", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.goto("/runtime.html");
    const entry = page.locator("[data-runtime-tagout-entry]");
    await expect(entry).toHaveText("札 0");
    await page.evaluate((tag) => {
      const host = (window as any).__runtimeHost;
      host.tags.push(tag);
      host.emit("tagout_changed", null);
    }, tagOf({}));
    await expect(entry).toHaveText("札 1");
  });

  test("the list puts tags outside the applied Project first and removes them (#315 T2b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.addInitScript(
      (tags) => {
        (window as any).__runtimeHost.tags.push(...tags);
      },
      [
        tagOf({ id: "tag-here" }),
        tagOf({
          id: "tag-gone",
          equipmentId: "0199f700-0000-7000-8000-0000000000ff",
          equipmentCode: "P-999",
          reason: "撤去した機器",
        }),
      ],
    );
    await page.goto("/runtime.html");
    const entry = page.locator("[data-runtime-tagout-entry]");
    await expect(entry).toHaveText("札 2");
    await entry.click();
    const list = page.getByRole("dialog", { name: "札の一覧" });
    await expect(list.locator("[data-tag-list-note]")).toContainText(
      "すべての端末の SCADA からの操作を止めます",
    );
    await expect(list.locator("[data-tag-list-note]")).toContainText(
      "現場の盤からの操作は止まりません",
    );
    const rows = list.locator("[data-tag-list-row]");
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0)).toHaveAttribute("data-tag-list-row", "tag-gone");
    await expect(rows.nth(0)).toContainText("適用中の Project に無い機器");
    await expect(rows.nth(0)).toContainText("P-999");
    await expect(rows.nth(1)).toHaveAttribute("data-tag-list-row", "tag-here");
    await expect(rows.nth(1)).toContainText("B 端末");
    await expect(rows.nth(1)).toContainText("点検");

    // 外す小窓（T3b と同じ）で、Project に無い機器の札も外せる。
    await rows.nth(0).getByRole("button", { name: "P-999 の札を外す" }).click();
    const remove = page.getByRole("dialog", { name: "札を外す" });
    await expect(remove).toContainText("撤去した機器");
    await expect(remove.locator("[data-tagout-locked]")).toHaveCount(0);
    await remove.getByRole("button", { name: "外す" }).click();
    await expect(remove).toBeHidden();
    await expect(list).toBeVisible();
    await expect(rows).toHaveCount(1);
    await expect(entry).toHaveText("札 1");
  });

  test("says it cannot confirm while the server is unreachable or reconciling", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready" });
    await page.addInitScript(() => {
      (window as any).__runtimeHost.tagoutError = "unreachable";
    });
    await page.goto("/runtime.html");
    const entry = page.locator("[data-runtime-tagout-entry]");
    await expect(entry).toHaveText("札: 確かめられません");
    await entry.click();
    const list = page.getByRole("dialog", { name: "札の一覧" });
    await expect(list.locator("[data-tag-list-unknown]")).toContainText(
      "scada-server に接続できません",
    );

    // 届いても照合待ちなら確かめられない。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tagoutError = null;
      host.tagoutState = { state: "needs_reconcile", cause: "missing" };
    });
    await list.locator("[data-tag-list-retry]").click();
    await expect(list.locator("[data-tag-list-unknown]")).toContainText(
      "照合を待っています",
    );
    await expect(entry).toHaveText("札: 確かめられません");
    // 照合待ちの空の一覧では「札なし」と断定しない（#493 オーナー）。
    await expect(list.locator("[data-tag-list-empty]")).toHaveCount(0);

    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tagoutState = { state: "ready" };
      host.emit("tagout_changed", null);
    });
    await expect(entry).toHaveText("札 0");
    await expect(list.locator("[data-tag-list-unknown]")).toHaveCount(0);
    await expect(list.locator("[data-tag-list-empty]")).toHaveText(
      "掛かっている札はありません。",
    );
  });

  test("the top bar's tags mark the diagram and block its press write elements (#315 T4b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, { operation: "ready", pressWrite: true });
    await page.addInitScript(
      (tag) => {
        (window as any).__runtimeHost.tags.push(tag);
      },
      tagOf({ reason: "ポンプの点検" }),
    );
    await page.goto("/runtime.html");
    await expect(page.locator("[data-runtime-tagout-entry]")).toHaveText(
      "札 1",
    );
    const placement = page.locator(`[data-equipment-link='${pumpId}']`).first();
    const objectId = await placement.getAttribute("data-object-id");
    const mark = page.locator(`[data-diagram-tag="${objectId}"]`);
    await expect(mark).toHaveAccessibleName("札: 未ログイン・ポンプの点検");
    const target = placement.locator('[data-press-write="current"]');
    await expect(target).toHaveAttribute("aria-disabled", "true");
    // 押すと入力の小窓が開き、札の理由を出して書けない。
    await target.click({ force: true });
    const popup = page.locator(
      `[data-preview-popup="${pumpId}"][data-popup-kind="write"]`,
    );
    await expect(popup.locator("[data-press-write-blocked]")).toContainText(
      "操作禁止の札が掛かっています",
    );
    await expect(popup.getByRole("textbox")).toBeDisabled();

    // 外れたら（知らせで読み直す）印が消え、押せる。
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tags.length = 0;
      host.emit("tagout_changed", null);
    });
    await expect(mark).toHaveCount(0);
    await expect(target).not.toHaveAttribute("aria-disabled", "true");
    await expect(popup.getByRole("textbox")).toBeEnabled();

    // 知らせの後、新しい一覧の応答が遅れている間は、開いている小窓でも前の
    // 「札なし」で書かせない（#494 オーナー）。
    await page.evaluate(
      (tag) => {
        const host = (window as any).__runtimeHost;
        host.tagoutHold = new Promise<void>((resolve) => {
          host.releaseTagout = resolve;
        });
        host.tags.push(tag);
        host.emit("tagout_changed", null);
      },
      tagOf({ reason: "再点検" }),
    );
    await expect(popup.locator("[data-press-write-blocked]")).toContainText(
      "札を確かめています",
    );
    await expect(popup.getByRole("textbox")).toBeDisabled();
    await expect(target).toHaveAttribute("aria-disabled", "true");
    await expect(page.locator("[data-runtime-tagout-entry]")).toHaveText(
      "札: 確認中",
    );
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.tagoutHold = null;
      host.releaseTagout();
    });
    await expect(popup.locator("[data-press-write-blocked]")).toContainText(
      "操作禁止の札が掛かっています",
    );
    await expect(mark).toHaveAccessibleName("札: 未ログイン・再点検");
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.writes),
    ).toEqual([]);
  });
});

test.describe("the operation history placed on the screen (eventList S4b)", () => {
  const LIST = '[data-event-list="operationHistory"]';
  const setHost = (page: Page, patch: Record<string, unknown>) =>
    page.evaluate(
      (patch) => Object.assign((window as any).__runtimeHost, patch),
      patch,
    );
  const rows = (page: Page) =>
    page
      .locator(LIST)
      .locator("[data-operation-history-row], [data-operation-history-tag-row]")
      .evaluateAll((all) =>
        all.map((row) =>
          row.hasAttribute("data-operation-history-tag-row")
            ? `tag-${row.getAttribute("data-operation-history-tag-row")}`
            : `op-${row.getAttribute("data-operation-history-row")}`,
        ),
      );
  const at = (second: number) => Date.UTC(2026, 10, 20, 0, 0, second);
  const tagEvent = (seq: number, atMs: number) => ({
    seq,
    kind: "placed",
    tagId: `tag-${seq}`,
    user: "山田",
    userSource: "local",
    phase: "commissioning",
    terminal: { id: "term-b", name: "B 端末" },
    atMs,
    projectId: sample.manifest.projectId,
    equipmentId: "0199f700-0000-7000-8000-000000000002",
    equipmentCode: "P-101",
    reason: "点検中",
  });
  const ops = (from: number, count: number) =>
    Array.from({ length: count }, (_, i) => ({ seq: from - i }));
  async function open(page: Page, host: Record<string, unknown> = {}) {
    await page.setViewportSize({ width: 1920, height: 1080 });
    await page.clock.install();
    await mockRuntimeHost(page, { operation: "ready", operationList: true });
    await page.addInitScript(
      (patch) => Object.assign((window as any).__runtimeHost, patch),
      host,
    );
    await page.goto("/runtime.html");
    await expect(page.locator(LIST)).toBeVisible({ timeout: 15_000 });
  }

  test("shows the operations and tags together, and a write and a tag bring a new read", async ({
    page,
  }) => {
    await open(page, {
      operationRows: [
        { seq: 3 },
        { seq: 1, outcome: "refused", reason: "phase_unavailable" },
      ],
      tagHistory: [tagEvent(7, at(2))],
    });
    const list = page.locator(LIST);
    await expect.poll(() => rows(page)).toEqual(["op-3", "tag-7", "op-1"]);
    await expect(list.locator("[data-event-list-count]")).toHaveText(
      "最新 3 件",
    );
    const tag = list.locator('[data-operation-history-tag-row="7"]');
    await expect(tag).toContainText("B 端末");
    await expect(tag).toContainText("札: 掛けました");
    await expect(tag).toContainText("点検中");
    // 起動のときに利用者が決まると読み直すので、回数は決めない。
    const histories = await page.evaluate(
      () => (window as any).__runtimeHost.histories as unknown[],
    );
    expect(histories.length).toBeGreaterThan(0);
    for (const request of histories) expect(request).toEqual({ limit: 100 });

    // この端末の書込みが終わると、30 秒を待たずに出る。
    await page
      .locator('[data-equipment-link="0199f700-0000-7000-8000-000000000002"]')
      .first()
      .click();
    const panel = page.getByRole("region", { name: "機器の操作" });
    await panel.getByRole("button", { name: "運転", exact: true }).click();
    await page
      .getByRole("dialog", { name: "操作の確認" })
      .getByRole("button", { name: "実行" })
      .click();
    await expect(
      panel.locator("[data-operation-slot='running'] [data-operation-result]"),
    ).toContainText("書込みました");
    await page.clock.runFor(5_000);
    await expect
      .poll(() => rows(page))
      .toEqual(["op-4", "op-3", "tag-7", "op-1"]);

    // 札の知らせでも読み直す。
    await page.evaluate(
      (tag) => {
        const host = (window as any).__runtimeHost;
        host.tagHistory = [tag, ...host.tagHistory];
        host.emit("tagout_changed", null);
      },
      tagEvent(8, at(9)),
    );
    await page.clock.runFor(5_000);
    await expect.poll(async () => (await rows(page))[0]).toBe("tag-8");
  });

  test("opens the window with the same rows", async ({ page }) => {
    await open(page, {
      operationRows: ops(3, 3),
      tagHistory: [tagEvent(7, at(2) + 500)],
    });
    await expect
      .poll(() => rows(page))
      .toEqual(["op-3", "tag-7", "op-2", "op-1"]);
    await page
      .locator(LIST)
      .getByRole("button", { name: "一覧を開く" })
      .click();
    const dialog = page.getByRole("dialog", { name: "操作履歴" });
    await expect(dialog.locator("tbody tr")).toHaveCount(4);
    await expect(
      dialog.locator('[data-operation-history-tag-row="7"]'),
    ).toBeVisible();
    await dialog.press("Escape");
  });

  test("keeps the rows still while scrolled, but renews what they say", async ({
    page,
  }) => {
    await open(page, {
      operationRows: [
        { seq: 60, state: "sending", outcome: null, finishedAtMs: null },
        ...ops(59, 59),
      ],
    });
    const list = page.locator(LIST);
    await expect.poll(async () => (await rows(page)).length).toBe(60);
    const top = list.locator('[data-operation-history-row="60"]');
    await expect(top).toContainText("送信中");
    await list.getByRole("group").evaluate((node) => (node.scrollTop = 200));
    await setHost(page, { operationRows: ops(62, 62) });
    await page.clock.runFor(30_000);
    const fresh = list.locator("[data-event-list-new]");
    await expect(fresh).toHaveText("新しい出来事 2 件");
    expect((await rows(page))[0]).toBe("op-60");
    await expect(top).not.toContainText("送信中");
    await expect(top).toContainText("書込みました");
    // 最新の 100 件から外れても、見た結果を「送信中」へ戻さない。
    await setHost(page, { operationRows: ops(300, 300) });
    await page.clock.runFor(30_000);
    await expect(fresh).toContainText("100 件以上");
    await expect(top).toContainText("書込みました");
    await setHost(page, { operationRows: ops(62, 62) });
    await page.clock.runFor(30_000);
    await expect(fresh).toHaveText("新しい出来事 2 件");

    // 札の履歴だけ読めなくなっても、それを新しい出来事と言わない。
    await fresh.click();
    await expect.poll(async () => (await rows(page))[0]).toBe("op-62");
    await list.getByRole("group").evaluate((node) => (node.scrollTop = 200));
    await setHost(page, { tagHistoryError: "unreachable" });
    await page.clock.runFor(30_000);
    await expect(list.locator("[data-event-list-notice]")).toContainText(
      "札の履歴を読めません",
    );
    await expect(fresh).toHaveCount(0);

    // 間に見ていない行があるときは、件数を言い切らない。
    await setHost(page, {
      operationRows: ops(300, 300),
      tagHistoryError: null,
    });
    await page.clock.runFor(30_000);
    await expect(fresh).toHaveText(
      "新しい出来事 100 件以上（間に表示していない行があります）",
    );
    await fresh.click();
    await expect.poll(async () => (await rows(page)).length).toBe(100);
  });

  test("drops the held tags when they cannot be read, and everything held of another server or record", async ({
    page,
  }) => {
    const mixed = {
      operationRows: ops(59, 59),
      tagHistory: [tagEvent(7, at(58) + 500), tagEvent(6, at(50) + 500)],
    };
    await open(page, mixed);
    const list = page.locator(LIST);
    const scroll = () =>
      list.getByRole("group").evaluate((node) => (node.scrollTop = 200));
    const tags = list.locator("[data-operation-history-tag-row]");
    const fresh = list.locator("[data-event-list-new]");
    await expect(tags).toHaveCount(2);
    await scroll();
    await setHost(page, { tagHistoryError: "unreachable" });
    await page.clock.runFor(30_000);
    await expect(tags).toHaveCount(0);
    await expect(list.locator("[data-event-list-notice]")).toContainText(
      "札の履歴を読めません",
    );
    // 読めるようになっても、見ている表へは前の札を戻さない。
    await setHost(page, { tagHistoryError: null });
    await page.clock.runFor(30_000);
    await expect(list.locator("[data-event-list-notice]")).toHaveCount(0);
    await expect(tags).toHaveCount(0);
    await fresh.click();
    await expect(tags).toHaveCount(2);

    // server の状態が分からない間は、札が読めても採らない。操作の行は残す。
    await setHost(page, { server: { state: "disconnected" } });
    await page.clock.runFor(30_000);
    await expect(tags).toHaveCount(0);
    await expect(list.locator("[data-event-list-notice]")).toContainText(
      "札を確かめられません",
    );
    await expect(
      list.locator("[data-operation-history-row]").first(),
    ).toBeVisible();
    await setHost(page, { server: null });
    await page.clock.runFor(30_000);
    await expect(tags).toHaveCount(2);

    // 別の server（起動し直しを含む）の履歴。同じ通番が別の札を指す。
    await scroll();
    await page.evaluate(
      ({ tag, server }) => {
        const host = (window as any).__runtimeHost;
        host.server = server;
        host.tagHistory = [tag];
        host.emit("server_status_changed", null);
      },
      {
        tag: { ...tagEvent(7, at(20) + 500), reason: "別の札" },
        server: {
          ...SERVER_EMBEDDED,
          server: { ...SERVER_EMBEDDED.server, instanceId: "another" },
        },
      },
    );
    await page.clock.runFor(5_000);
    await expect(tags).toHaveCount(1);
    await expect(tags).toContainText("別の札");
    await expect(fresh).toHaveCount(0);

    // 操作の記録が作り直された。
    await scroll();
    await setHost(page, {
      operationRows: [{ seq: 59, id: "recreated", outcome: "failed" }],
    });
    await page.clock.runFor(30_000);
    await expect
      .poll(() => list.locator("[data-operation-history-row]").count())
      .toBe(1);
    await expect(fresh).toHaveCount(0);
  });

  test("says why it cannot read, keeps the last rows as stale, and recovers", async ({
    page,
  }) => {
    await open(page, { operationHistoryError: "record_failed" });
    const list = page.locator(LIST);
    const notice = list.locator("[data-event-list-notice]");
    await expect(notice).toContainText("操作履歴を読めません");
    await expect(list).not.toContainText("該当する履歴はありません");
    await setHost(page, { operationHistoryError: null, operationRows: [] });
    await page.clock.runFor(30_000);
    await expect(notice).toHaveCount(0);
    await expect(list).toContainText("該当する履歴はありません");
    await setHost(page, { operationRows: ops(2, 2) });
    await page.clock.runFor(30_000);
    await expect.poll(() => rows(page)).toEqual(["op-2", "op-1"]);
    await setHost(page, { operationHistoryError: "record_failed" });
    await page.clock.runFor(30_000);
    await expect(notice).toContainText("更新が止まっています");
    expect(await rows(page)).toEqual(["op-2", "op-1"]);
  });
});

test("a navButton to operationList opens the operation history window (O4c)", async ({
  page,
}) => {
  await mockRuntimeHost(page, { operation: "ready" });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  await page.getByRole("button", { name: /操作履歴へ/ }).click();
  await expect(page.getByRole("dialog", { name: "操作履歴" })).toBeVisible();
});

test("the top bar opens the operation history; its filters and さらに読む go to operation_history (O4b)", async ({
  page,
}) => {
  await mockRuntimeHost(page, { operation: "ready" });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  const entry = page.locator("[data-runtime-operation-history-entry]");
  await entry.click();
  const dialog = page.getByRole("dialog", { name: "操作履歴" });
  await expect(dialog).toBeVisible();
  const histories = () =>
    page.evaluate(() => (window as any).__runtimeHost.histories);
  await expect.poll(histories).toEqual([{}]);

  const newest = dialog.locator('[data-operation-history-row="12"]');
  await expect(newest).toContainText("P-101 ");
  await expect(newest).toContainText("運転指令");
  // The value as recorded, without the current Project's button name.
  await expect(newest).toContainText("true");
  await expect(newest).not.toContainText("運転（true）");
  await expect(newest).toContainText("書込みました");
  await expect(newest).toContainText("250 ms");
  await expect(newest).toContainText("912");
  const refused = dialog.locator('[data-operation-history-row="11"]');
  await expect(refused).toContainText("送っていません");
  await expect(refused).toContainText("運用の段階を確かめられません");
  await expect(refused.locator("[data-operation-history-repeat]")).toHaveText(
    "×3",
  );
  await expect(newest.locator("[data-operation-history-repeat]")).toHaveText(
    "",
  );

  // The filters change the request; さらに読む reads on with the same ones.
  await dialog
    .locator("[data-operation-history-equipment]")
    .selectOption("0199f700-0000-7000-8000-000000000002");
  await dialog.locator('[data-operation-history-outcome="ok"]').uncheck();
  await dialog
    .locator("[data-operation-history-from]")
    .fill("2026-11-20T08:00");
  await dialog.getByRole("button", { name: "照会", exact: true }).click();
  const fromMs = await page.evaluate(() =>
    new Date("2026-11-20T08:00").getTime(),
  );
  const narrowed = {
    fromMs,
    equipmentId: "0199f700-0000-7000-8000-000000000002",
    outcomes: [
      "refused",
      "not_sent",
      "stopped",
      "failed",
      "uncertain",
      "pending",
    ],
  };
  await expect.poll(histories).toEqual([{}, narrowed]);
  await dialog.locator("[data-operation-history-more]").click();
  await expect
    .poll(histories)
    .toEqual([{}, narrowed, { ...narrowed, beforeSeq: 11 }]);
  await expect(
    dialog.locator('[data-operation-history-row="4"]'),
  ).toContainText("結果を記録できませんでした");
  await expect(dialog.locator("[data-operation-history-more]")).toHaveCount(0);

  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await expect(entry).toBeFocused();
});

test("the operation history lists the server's tag history as 札 rows and keeps the operations when it cannot (#315 T4c)", async ({
  page,
}) => {
  await mockRuntimeHost(page, { operation: "ready" });
  await page.goto("/runtime.html");
  await expect(page.getByTestId("operator-frame")).toBeVisible();
  const pump = "0199f700-0000-7000-8000-000000000002";
  const at = (second: number) => Date.UTC(2026, 10, 20, 0, 0, second);
  const tagEvent = (seq: number, patch: Record<string, unknown>) => ({
    seq,
    kind: "placed",
    tagId: `tag-${seq}`,
    user: "山田",
    phase: "commissioning",
    terminal: { id: "term-b", name: "B 端末" },
    atMs: at(seq),
    projectId: sample.manifest.projectId,
    equipmentId: pump,
    equipmentCode: "P-101",
    reason: "点検中",
    ...patch,
  });
  await page.evaluate(
    (rows) => ((window as any).__runtimeHost.tagHistory = rows),
    [
      // Between the operation rows 12 and 11 (seconds 12 and 11).
      tagEvent(13, {
        kind: "refused",
        tagId: undefined,
        atMs: at(11) + 500,
        refusal: "already_tagged",
      }),
      // Another Project's row is not shown.
      tagEvent(12, { projectId: "other-project", atMs: at(11) + 600 }),
      // Older than the first page of operations: shown after さらに読む.
      tagEvent(3, { kind: "removed", atMs: at(3), reason: "点検終わり" }),
    ],
  );
  const entry = page.locator("[data-runtime-operation-history-entry]");
  await entry.click();
  const dialog = page.getByRole("dialog", { name: "操作履歴" });
  await expect(dialog).toBeVisible();
  await expect
    .poll(() =>
      page.evaluate(() => (window as any).__runtimeHost.tagHistoryLimits),
    )
    .toEqual([1000]);

  const refused = dialog.locator('[data-operation-history-tag-row="13"]');
  await expect(refused).toContainText("札: 掛けるのを拒みました");
  await expect(refused).toContainText("この機器にはすでに札が掛かっています");
  await expect(refused).toContainText("B 端末");
  await expect(refused).toContainText("P-101 ");
  await expect(
    dialog.locator('[data-operation-history-tag-row="12"]'),
  ).toHaveCount(0);
  await expect(
    dialog.locator('[data-operation-history-tag-row="3"]'),
  ).toHaveCount(0);
  const order = () =>
    dialog
      .locator("[data-operation-history-row], [data-operation-history-tag-row]")
      .evaluateAll((rows) =>
        rows.map((row) =>
          row.hasAttribute("data-operation-history-tag-row")
            ? `tag-${row.getAttribute("data-operation-history-tag-row")}`
            : `op-${row.getAttribute("data-operation-history-row")}`,
        ),
      );
  await expect.poll(order).toEqual(["op-12", "tag-13", "op-11"]);

  await dialog.locator("[data-operation-history-more]").click();
  await expect
    .poll(order)
    .toEqual(["op-12", "tag-13", "op-11", "op-4", "tag-3"]);
  await expect(
    dialog.locator('[data-operation-history-tag-row="3"]'),
  ).toContainText("札: 外しました");
  // さらに読むは札の履歴を読み直さない。
  expect(
    await page.evaluate(() => (window as any).__runtimeHost.tagHistoryLimits),
  ).toEqual([1000]);

  // 札だけを選ぶと操作の行は読まない。
  const histories = () =>
    page.evaluate(() => (window as any).__runtimeHost.histories.length);
  const asked = await histories();
  for (const box of await dialog
    .locator("[data-operation-history-outcome]")
    .all())
    await box.uncheck();
  await dialog.getByRole("button", { name: "照会", exact: true }).click();
  await expect.poll(order).toEqual(["tag-13", "tag-3"]);
  expect(await histories()).toBe(asked);

  // 札の履歴を読めなくても操作の行は出す。
  await page.evaluate(
    () => ((window as any).__runtimeHost.tagHistoryError = "unreachable"),
  );
  for (const box of await dialog
    .locator("[data-operation-history-outcome]")
    .all())
    await box.check();
  await dialog.getByRole("button", { name: "照会", exact: true }).click();
  await expect(dialog.locator("[data-operation-history-tag-issue]")).toHaveText(
    "札の履歴を読めません（scada-server に接続できません）",
  );
  await expect.poll(order).toEqual(["op-12", "op-11"]);
  await expect(dialog.locator("[data-operation-history-empty]")).toHaveCount(0);

  // 札だけを選び、読めなければ「該当なし」と断定しない（#495 オーナー）。
  for (const box of await dialog
    .locator("[data-operation-history-outcome]")
    .all())
    await box.uncheck();
  await dialog.getByRole("button", { name: "照会", exact: true }).click();
  await expect(
    dialog.locator("[data-operation-history-tag-issue]"),
  ).toBeVisible();
  await expect.poll(order).toEqual([]);
  await expect(dialog.locator("[data-operation-history-empty]")).toHaveCount(0);

  // 上限まで別の Project の札で埋まっていたら、読み込んだ範囲に無いとだけ言う。
  await page.evaluate((projectId) => {
    const host = (window as any).__runtimeHost;
    host.tagHistoryError = null;
    host.tagHistory = Array.from({ length: 1000 }, (_, i) => ({
      seq: 5000 - i,
      kind: "placed",
      tagId: `other-${i}`,
      user: "山田",
      phase: "commissioning",
      terminal: { id: "term-b", name: "B 端末" },
      atMs: Date.UTC(2026, 10, 21) - i,
      projectId,
      equipmentId: "other-equipment",
      equipmentCode: "X-1",
      reason: "別",
    }));
  }, "other-project");
  await dialog.getByRole("button", { name: "照会", exact: true }).click();
  await expect(dialog.locator("[data-operation-history-empty]")).toHaveText(
    "読み込んだ範囲（札の履歴は新しい 1000 件）に該当する履歴はありません。",
  );
  await expect(
    dialog.locator("[data-operation-history-tag-truncated]"),
  ).toBeVisible();

  // 読めて上限に達していなければ「該当する履歴はありません」。
  await page.evaluate(() => ((window as any).__runtimeHost.tagHistory = []));
  await dialog.getByRole("button", { name: "照会", exact: true }).click();
  await expect(dialog.locator("[data-operation-history-empty]")).toHaveText(
    "該当する履歴はありません。",
  );
  await expect(
    dialog.locator("[data-operation-history-tag-truncated]"),
  ).toHaveCount(0);
});

test.describe("the write terminal settings (operation stage 3, O2c-4a)", () => {
  const entry = "[data-runtime-write-entry]";

  test("registers a pasted key, never shows it back, and deletes it after a confirmation", async ({
    page,
  }) => {
    await mockRuntimeHost(page);
    await page.goto("/runtime.html");
    await expect(page.locator(entry)).toHaveText("書込み: キー未登録");
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    await expect(dialog.locator("[data-operation-key]")).toHaveText(
      "登録されていません",
    );
    // S9b-5c: on the server's terminal the key is the server's Hub write key,
    // with the old terminal keys' revocation on the Hub and its three checks.
    await expect(
      dialog.getByRole("heading", { name: "server の Hub の書き用キー" }),
    ).toBeVisible();
    const revoke = dialog.locator("[data-operation-old-key-revoke]");
    await revoke.locator("summary").click();
    await expect(revoke).toContainText("Hub の側では有効なまま残ります");
    await expect(revoke.locator("li")).toHaveText([
      "対象のすべての端末を S9b-5 の版へ移した",
      "旧端末の書き用キーを Hub の側で失効させた",
      "各端末の読取りのキーは失効させずに残した",
    ]);
    await expect(dialog.locator("[data-operation-hub-endpoint]")).toHaveText(
      "http://127.0.0.1:8722",
    );
    // No key: nothing to delete.
    await expect(
      dialog.getByRole("button", { name: "キーを削除" }),
    ).toHaveCount(0);

    const input = dialog.getByLabel("書き用キーを登録する");
    await expect(input).toHaveAttribute("type", "password");
    await input.fill("  secret-123\n");
    await dialog.getByRole("button", { name: "登録", exact: true }).click();
    await expect(dialog.locator("[data-operation-settings-done]")).toHaveText(
      "server の書き用キーを登録しました。最初の書込みで Hub がキーを確かめます。",
    );
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.keySecrets),
    ).toEqual(["secret-123"]);
    await expect(dialog.getByLabel("書き用キーを登録し直す")).toHaveValue("");
    await expect(dialog.locator("[data-operation-key]")).toHaveText(
      "登録済み（http://127.0.0.1:8722）",
    );
    await expect(page.locator(entry)).toHaveText("書込み: キー登録済み");
    await expect(dialog).not.toContainText("secret-123");

    await dialog.getByRole("button", { name: "キーを削除" }).click();
    await dialog.getByRole("button", { name: "取消" }).click();
    expect(
      await page.evaluate(
        () => (window as any).__runtimeHost.keyStatus.keyEndpoint,
      ),
    ).toBe("http://127.0.0.1:8722");
    await dialog.getByRole("button", { name: "キーを削除" }).click();
    await dialog.getByRole("button", { name: "削除する" }).click();
    await expect(dialog.locator("[data-operation-key]")).toHaveText(
      "登録されていません",
    );
    await expect(page.locator(entry)).toHaveText("書込み: キー未登録");

    // A secret typed and left behind is gone when the window opens again.
    await dialog.getByLabel("書き用キーを登録する").fill("left-behind");
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(page.locator(entry)).toBeFocused();
    await page.locator(entry).click();
    await expect(dialog.getByLabel("書き用キーを登録する")).toHaveValue("");
  });

  test("a shared terminal has no key field and shows the server's answer (S9b-5c)", async ({
    page,
  }) => {
    await mockRuntimeHost(page, {
      server: {
        mode: "shared",
        state: "connected",
        target: {
          url: "https://192.168.0.10:8740",
          serviceId: SERVER_EMBEDDED.server.serviceId,
        },
        terminalId: "t-b",
        server: { ...SERVER_EMBEDDED.server, writer: "no_writer" },
      },
    });
    await page.goto("/runtime.html");
    await expect(page.locator(entry)).toHaveText("書込み: server にキー無し");
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    const key = dialog.locator("[data-operation-key-shared]");
    await expect(key).toContainText("この端末は書き用キーを持ちません");
    await expect(
      key.locator('[data-operation-server-writer="no_writer"]'),
    ).toContainText("server に Hub の書き用キーが無いか");
    await expect(key.locator("[data-operation-old-key-revoke]")).toContainText(
      "Hub の管理画面で失効させてください",
    );
    await expect(dialog.locator("input[type=password]")).toHaveCount(0);
    await expect(
      dialog.getByRole("button", { name: "キーを削除" }),
    ).toHaveCount(0);
  });

  test("a tripped key shows on the top bar and 書込みを再開 resumes it", async ({
    page,
  }) => {
    await mockRuntimeHost(page);
    await page.addInitScript(() => {
      const wait = setInterval(() => {
        const host = (window as any).__runtimeHost;
        if (!host) return;
        clearInterval(wait);
        host.keyStatus.keyEndpoint = "http://127.0.0.1:8722";
        host.keyStatus.write = {
          state: "stopped",
          changedAtMs: Date.UTC(2026, 10, 20, 0, 0, 0),
        };
      });
    });
    await page.goto("/runtime.html");
    await expect(page.locator(entry)).toHaveText("書込み: 停止中");
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    await expect(
      dialog.locator('[data-operation-write-state="stopped"]'),
    ).toContainText("Hub の管理画面で解除してから");
    await dialog.getByRole("button", { name: "書込みを再開" }).click();
    await expect(dialog.locator("[data-operation-settings-done]")).toHaveText(
      "書込みを再開しました。次の書込みで Hub がもう一度確かめます。",
    );
    await expect(
      dialog.getByRole("button", { name: "書込みを再開" }),
    ).toHaveCount(0);
    await expect(page.locator(entry)).toHaveText("書込み: キー登録済み");
  });

  test("a refused change shows its reason and the state the host still has", async ({
    page,
  }) => {
    await mockRuntimeHost(page);
    await page.goto("/runtime.html");
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.keyRefusal = "unauthorized";
      host.keyStatus.keyEndpoint = "http://10.0.0.1:8722";
    });
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    await expect(dialog.locator("[data-operation-key-mismatch]")).toBeVisible();
    await expect(page.locator(entry)).toHaveText("書込み: 接続先違い");
    await dialog.getByLabel("書き用キーを登録し直す").fill("new-key");
    await dialog.getByRole("button", { name: "登録", exact: true }).click();
    await expect(dialog.locator("[data-operation-settings-issue]")).toHaveText(
      "書込みの設定の変更には Admin でのログインが必要です。",
    );
    await expect(dialog.locator("[data-operation-key]")).toHaveText(
      "登録済み（http://10.0.0.1:8722）",
    );
  });

  test("the reread after a refusal holds the next change and never overwrites it", async ({
    page,
  }) => {
    await mockRuntimeHost(page);
    await page.goto("/runtime.html");
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    await expect(dialog.locator("[data-operation-key]")).toHaveText(
      "登録されていません",
    );
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.keyRefusal = "forbidden";
      host.keyStatusDelayMs = 1500;
    });
    await dialog.getByLabel("書き用キーを登録する").fill("key-1");
    const submit = dialog.getByRole("button", { name: "登録", exact: true });
    await submit.click();
    await expect(dialog.locator("[data-operation-settings-issue]")).toHaveText(
      "書込みの設定の変更は Admin だけが行えます。",
    );
    // The reread of the state before the retry is still on its way.
    await expect(submit).toBeDisabled();
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.keyRefusal = null;
    });
    await expect(submit).toBeEnabled();
    await submit.click();
    await expect(dialog.locator("[data-operation-key]")).toHaveText(
      "登録済み（http://127.0.0.1:8722）",
    );
    await page.waitForTimeout(2000);
    await expect(dialog.locator("[data-operation-key]")).toHaveText(
      "登録済み（http://127.0.0.1:8722）",
    );
    await expect(page.locator(entry)).toHaveText("書込み: キー登録済み");
  });

  test("the minimum interval is saved in seconds and checked before it is sent (O2c-4b)", async ({
    page,
  }) => {
    await mockRuntimeHost(page);
    await page.goto("/runtime.html");
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    const input = dialog.getByLabel("前の書込みからの最小の間隔（秒）");
    await expect(input).toHaveValue("0");
    const save = dialog
      .locator("[data-operation-interval]")
      .getByRole("button", { name: "保存" });

    await input.fill("0.05");
    await save.click();
    await expect(dialog.locator("[data-operation-settings-issue]")).toHaveText(
      "最小間隔は 0（なし）か 0.1〜60 秒（0.1 秒刻み）で入れてください。",
    );
    expect(
      await page.evaluate(
        () => (window as any).__runtimeHost.keyStatus.minIntervalMs,
      ),
    ).toBe(0);

    await input.fill("2.5");
    await save.click();
    await expect(dialog.locator("[data-operation-settings-done]")).toHaveText(
      "最小間隔を 2.5 秒にしました。次の書込みから使います。",
    );
    expect(
      await page.evaluate(
        () => (window as any).__runtimeHost.keyStatus.minIntervalMs,
      ),
    ).toBe(2500);
    // Opened again, the window shows the saved interval.
    await page.keyboard.press("Escape");
    await page.locator(entry).click();
    await expect(input).toHaveValue("2.5");
    // Zero takes the interval away again (#561).
    await input.fill("0");
    await save.click();
    await expect(dialog.locator("[data-operation-settings-done]")).toHaveText(
      "最小間隔をなしにしました。次の書込みから使います。",
    );
  });

  test("the record's retention is saved as days and a count (O4a)", async ({
    page,
  }) => {
    await mockRuntimeHost(page);
    await page.goto("/runtime.html");
    // The header's status does not count the record; the window does.
    await expect(page.locator(entry)).toBeVisible();
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.recordSizeCalls),
    ).toBe(0);
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    const form = dialog.locator("[data-operation-retention]");
    const days = form.getByLabel("日数");
    const count = form.getByLabel("件数");
    await expect(days).toHaveValue("365");
    await expect(count).toHaveValue("100000");
    await expect(form.locator("[data-operation-record-size]")).toContainText(
      "今の記録: 2 件（最古",
    );
    const save = form.getByRole("button", { name: "保存" });

    await count.fill("9999");
    await save.click();
    await expect(dialog.locator("[data-operation-settings-issue]")).toHaveText(
      "記録の保持は 1〜3650 日、10000〜10000000 件の整数で入れてください。",
    );
    expect(
      await page.evaluate(
        () => (window as any).__runtimeHost.keyStatus.retention,
      ),
    ).toEqual({ days: 365, count: 100_000 });

    await days.fill("30");
    await count.fill("20000");
    await page.evaluate(() => {
      (window as any).__runtimeHost.recordSize = {
        rowCount: 1,
        oldestRequestedAtMs: null,
      };
    });
    await save.click();
    await expect(dialog.locator("[data-operation-settings-done]")).toHaveText(
      "記録の保持を 30 日・20000 件にしました。古い記録はどちらかを超えたものから消します。",
    );
    // The size is read again after the save.
    await expect(form.locator("[data-operation-record-size]")).toHaveText(
      "今の記録: 1 件",
    );
    // Opened again, the window shows the saved retention.
    await page.keyboard.press("Escape");
    await page.locator(entry).click();
    await expect(days).toHaveValue("30");
    await expect(count).toHaveValue("20000");
  });

  test("an empty key is not sent", async ({ page }) => {
    await mockRuntimeHost(page);
    await page.goto("/runtime.html");
    await page.locator(entry).click();
    const dialog = page.getByRole("dialog", { name: "書込みの端末設定" });
    await dialog.getByLabel("書き用キーを登録する").fill("   ");
    await dialog.getByRole("button", { name: "登録", exact: true }).click();
    await expect(dialog.locator("[data-operation-settings-issue]")).toHaveText(
      "書き用キーを入れてください。",
    );
    expect(
      await page.evaluate(() => (window as any).__runtimeHost.keySecrets),
    ).toEqual([]);
  });
});

test.describe("the server's automations (S10b A3-2)", () => {
  const ENTRY = "[data-automation-entry]";
  const automation = (id: string, name: string) => ({
    id,
    name,
    enabled: true,
    trigger: { kind: "risingEdge", tag: `Line1.${id}.Req` },
    handshake: { done: `Line1.${id}.Done`, requestOffTimeoutMs: 30_000 },
    action: { kind: "write", target: "Line1.Lot", value: { constant: 1 } },
  });
  const quiet = () => ({
    applied: {
      revision: 3,
      appliedAtMs: Date.UTC(2026, 11, 19, 1),
      appliedBy: "chief",
      hubId: READ_HUB.hubId,
      projectId: sample.manifest.projectId,
      projectDigest: "00",
      automations: [automation("a", "ロット番号"), automation("b", "集計")],
    },
    onAppliedHub: true,
    openExecutions: [] as unknown[],
    stopped: [] as unknown[],
    standingRequests: [] as unknown[],
    uncertainRuns: [] as unknown[],
    batches: {
      keepsChanges: true,
      sending: { kind: "allowed" },
      limit: 10_000,
      lines: [] as unknown[],
    },
  });
  const troubled = () => ({
    ...quiet(),
    openExecutions: [
      {
        runId: "run-a",
        automationId: "a",
        automationName: "ロット番号",
        revision: 3,
        hubId: READ_HUB.hubId,
        tags: { request: "Line1.a.Req", done: "Line1.a.Done" },
        state: "clear_failed",
        resultWrite: "accepted",
        startedAtMs: Date.UTC(2026, 11, 19, 2),
        updatedAtMs: Date.UTC(2026, 11, 19, 2, 1),
        reason: "still_on",
      },
    ],
    stopped: [
      {
        automationId: "b",
        automationName: "集計",
        stopId: "stop-b",
        stoppedAtMs: Date.UTC(2026, 11, 19, 3),
        starts: 60,
      },
    ],
  });
  const RUNS = [
    {
      seq: 2,
      id: "run-a",
      automationId: "a",
      automationName: "ロット番号",
      revision: 3,
      triggerValue: 1,
      triggeredAtMs: Date.UTC(2026, 11, 19, 2),
      outcome: "succeeded",
      writes: 1,
      correlationId: "run-a",
      finishedAtMs: Date.UTC(2026, 11, 19, 2, 0, 1),
    },
    {
      seq: 1,
      id: "run-old",
      automationId: "b",
      automationName: "集計",
      revision: 3,
      triggeredAtMs: Date.UTC(2026, 11, 19, 1),
      outcome: "skipped",
      writes: 0,
      correlationId: "run-old",
      reason: "previous_run_not_finished",
      finishedAtMs: Date.UTC(2026, 11, 19, 1),
    },
  ];
  async function start(
    page: Page,
    status: unknown,
    options: RuntimeHostOptions = { auth: "setup" },
  ) {
    await mockRuntimeHost(page, options);
    await page.addInitScript(
      ({ status, runs }) => {
        const host = (window as any).__runtimeHost;
        host.automations = status;
        host.automationRuns = runs;
      },
      { status, runs: RUNS },
    );
    await page.goto("/runtime.html");
    await expect(page.getByTestId("operator-frame")).toBeVisible();
  }
  const dialog = (page: Page) =>
    page.getByRole("dialog", { name: "自動の処理" });
  const changes = (page: Page) =>
    page.evaluate(() => (window as any).__runtimeHost.automationChanges);

  test("is not shown on a shared terminal", async ({ page }) => {
    await start(page, null);
    await expect.poll(() => calls(page)).toContain("server_automations");
    await expect(page.locator(ENTRY)).toHaveCount(0);
  });

  test("follows the server, and never shows an old state as the present", async ({
    page,
  }) => {
    await start(page, quiet());
    const entry = page.locator(ENTRY);
    await expect(entry).toHaveText("自動 2");
    await page.evaluate((next) => {
      (window as any).__runtimeHost.automations = next;
    }, troubled());
    await expect(entry).toHaveText("自動: 後始末の失敗 1・止まった処理 1");
    await page.evaluate(() => {
      (window as any).__runtimeHost.automationError = {
        code: "record_failed",
        message: "",
      };
    });
    await expect(entry).toHaveText("自動: 確かめられません");
    await entry.click();
    await expect(
      dialog(page).locator("[data-automation-unknown]"),
    ).toContainText("今の状態とは限りません");
  });

  test("retries the cleanup, resumes and stops after a confirmation", async ({
    page,
  }) => {
    await start(page, troubled());
    await page.locator(ENTRY).click();
    const list = dialog(page);
    const message = list.locator("[data-automation-message]");
    const issue = list.locator("[data-automation-issue]");
    await expect(issue).toHaveCount(2);
    await expect(issue.nth(0)).toContainText("0 を書いても 1 のまま");
    await expect(issue.nth(1)).toContainText("1 分に 60 回");

    await issue.nth(0).getByRole("button").click();
    // Nothing is sent before the confirmation, and it can be given up.
    await issue.nth(0).getByRole("button", { name: "やめる" }).click();
    expect(await changes(page)).toEqual([]);
    await issue.nth(0).getByRole("button").click();
    await issue.nth(0).getByRole("button", { name: "0 を書く" }).click();
    await expect(message).toContainText("後始末を始めました");
    await expect(message).toBeFocused();
    await expect(issue).toHaveCount(1);

    await issue.getByRole("button").click();
    await expect(issue).toContainText("設備への書込みが自動で始まります");
    await issue.getByRole("button", { name: "再開する" }).click();
    await expect(list.locator("[data-automation-no-issue]")).toBeVisible();

    const row = list.locator('[data-automation-row="a"]');
    await row.getByRole("button").click();
    await list.getByRole("button", { name: "止める", exact: true }).click();
    await expect(row.locator("[data-automation-state]")).toHaveText(
      "止まっています",
    );
    expect(await changes(page)).toEqual([
      [
        "server_automation_cleanup_retry",
        { requestTag: "Line1.a.Req", runId: "run-a" },
      ],
      [
        "server_automation_resume",
        {
          automationId: "b",
          confirmed: {
            revision: 3,
            stops: ["stop-b"],
          },
        },
      ],
      ["server_automation_stop", { automationId: "a" }],
    ]);
  });

  for (const theme of ["light", "dark"] as const)
    test(`shows what the database recorded, page by page, and saves it (${theme})`, async ({
      page,
    }) => {
      await start(page, quiet());
      await page.evaluate((theme) => {
        document.documentElement.dataset.theme = theme;
        const host = (window as any).__runtimeHost;
        const id = { name: "id", type: "int32", nullable: false };
        const lists: Record<string, object> = {
          batches: {
            hubId: "HUB-1",
            key: "k-1",
            name: "batches",
            contractVersion: "v-1",
            args: [{ name: "line", type: "string", nullable: true }],
            columns: [
              id,
              { name: "at", type: "timestamp", nullable: false },
              { name: "note", type: "string", nullable: true },
              ...Array.from({ length: 20 }, (_, i) => ({
                name: `value_${i}`,
                type: "float32",
                nullable: false,
              })),
            ],
            page: {
              key: ["id"],
              filters: [
                { column: "id", ops: ["eq", "gte", "lte"] },
                { column: "at", ops: ["gte", "lt"] },
                { column: "note", ops: ["eq", "isNull"] },
              ],
              sorts: [
                [{ column: "at", direction: "desc" }],
                [{ column: "id", direction: "asc" }],
              ],
              maxPageSize: 500,
            },
          },
        };
        host.automations.hubId = "hub-1";
        host.automations.databaseKey = "k-1";
        let written = 0;
        let ended: { resolve(v: unknown): void; reject(e: unknown): void };
        host.endExport = (error: unknown) =>
          error ? ended.reject(error) : ended.resolve({ rows: 230 });
        host.datasets = {
          server_datasets: () => ({
            hubId: "HUB-1",
            key: host.automations.databaseKey,
            names: ["batches", "recipe"],
          }),
          server_dataset: ({ name }: any) => {
            if (!lists[name]) throw { kind: "notAList" };
            return { ...lists[name], key: host.automations.databaseKey };
          },
          server_dataset_page: ({ query, cursor }: any) => {
            if (host.pageError) {
              const error = host.pageError;
              host.pageError = null;
              throw error;
            }
            if (query.filters[0]?.value === "x")
              throw { kind: "condition", name: "id" };
            const size = cursor?.pageSize ?? 100;
            const from = Number(cursor?.token ?? 0);
            const rows = Array.from(
              { length: Math.min(size, 230 - from) },
              (_, i) => [
                String(from + i + 1),
                "2026-12-31T00:00:00.5Z",
                i % 2 ? "" : null,
                ...Array.from({ length: 20 }, () => "20.1"),
              ],
            );
            const next = from + rows.length;
            return {
              rows,
              next: next < 230 ? { token: String(next), pageSize: size } : null,
            };
          },
          server_dataset_export: () =>
            new Promise((resolve, reject) => (ended = { resolve, reject })),
          server_dataset_export_rows: () => (written += 100),
        };
      }, theme);
      const sent = (command: string) =>
        page.evaluate(
          (command) =>
            (window as any).__runtimeHost.datasetCalls
              .filter(([name]: [string]) => name === command)
              .map(([, args]: [string, unknown]) => args),
          command,
        );
      await page.locator(ENTRY).click();
      const lists = dialog(page).locator("[data-automation-datasets]");
      // The Hub is asked only when the user asks.
      expect(await sent("server_datasets")).toEqual([]);
      await lists.locator("[data-dataset-names]").click();
      const name = lists.locator("[data-dataset-name]");
      const issue = lists.locator("[data-dataset-issue]");
      await name.selectOption("recipe");
      await expect(issue).toContainText("一覧用（page）ではない");
      await name.selectOption("batches");
      await expect(issue).toHaveCount(0);
      await lists.getByRole("textbox", { name: "line" }).fill("A");
      await lists.locator("[data-dataset-show]").click();
      const range = lists.locator("[data-dataset-range]");
      const rows = lists.locator("tbody tr");
      await expect(range).toHaveText("1〜100 件目（続きがあります）");
      await expect(rows).toHaveCount(100);
      await expect(rows.first().locator("td").nth(1)).toHaveText(
        /^2026-12-31 \d\d:\d\d:00\.5$|^2026-12-30 \d\d:\d\d:00\.5$/,
      );
      await expect(rows.first().locator("td").nth(2)).toHaveText("NULL");
      await expect(rows.nth(1).locator("td").nth(2)).toHaveText("");
      await lists.scrollIntoViewIfNeeded();
      await page.screenshot({
        path: test.info().outputPath(`datasets-${theme}.png`),
      });
      const next = lists.locator("[data-dataset-next]");
      await next.click();
      await next.click();
      await expect(range).toHaveText("201〜230 件目（ここまで）");
      await expect(next).toBeDisabled();
      await lists.locator("[data-dataset-first]").click();
      await expect(range).toContainText("1〜100 件目");

      // A page too large: with fewer rows, from the first one.
      await page.evaluate(() => {
        (window as any).__runtimeHost.pageError = {
          kind: "tooLarge",
          pageSize: 50,
        };
      });
      await next.click();
      await expect(issue).toContainText("4 MiB");
      await lists.locator("[data-dataset-again]").click();
      await expect(range).toHaveText("1〜50 件目（続きがあります）");
      await expect(issue).toHaveCount(0);

      // Neither the next page nor the file is of conditions not shown yet.
      const save = lists.locator("[data-dataset-export]");
      await lists.locator("[data-dataset-filter-add]").click();
      await expect(lists.locator("[data-dataset-edited]")).toBeVisible();
      await expect(next).toBeDisabled();
      await expect(save).toBeDisabled();
      await lists.locator("[data-dataset-show]").click();
      await expect(issue).toContainText("「id」の値を入れて");
      const value = lists.getByRole("textbox", { name: "条件の値" });
      await value.fill("x");
      await value.press("Enter");
      await expect(issue).toContainText("列の型に合わない");
      await value.fill("7");
      await lists
        .getByRole("combobox", { name: "条件の比べ方" })
        .selectOption("gte");
      await lists.locator("[data-dataset-sort]").selectOption("1");
      await lists.locator("[data-dataset-show]").click();
      await expect(issue).toHaveCount(0);
      const query = {
        hubId: "HUB-1",
        key: "k-1",
        name: "batches",
        contractVersion: "v-1",
        args: [{ name: "line", value: "A" }],
        filters: [{ column: "id", op: "gte", value: "7" }],
        sort: 1,
      };
      expect((await sent("server_dataset_page")).at(-1)).toEqual({
        query,
        cursor: null,
      });

      // Closing the window does not end the file, and stopping it is said only
      // with its answer.
      const exporting = lists.locator("[data-dataset-exporting]");
      const result = lists.locator("[data-dataset-export-result]");
      await save.click();
      await expect(exporting).toContainText(/[1-9]\d* 件/);
      await page.screenshot({
        path: test.info().outputPath(`dataset-export-${theme}.png`),
      });
      await page.keyboard.press("Escape");
      await expect(dialog(page)).toHaveCount(0);
      await page.locator(ENTRY).click();
      await lists.locator("[data-dataset-export-cancel]").click();
      await expect(exporting).toContainText("結果を待っています");
      await expect(result).toHaveCount(0);
      await page.evaluate(() => (window as any).__runtimeHost.endExport());
      await expect(result).toContainText("230 件を CSV に");
      expect(await sent("server_dataset_export")).toEqual([{ query }]);

      // The file is refused as its key was replaced: the list goes with it.
      await lists.locator("[data-dataset-names]").click();
      await name.selectOption("batches");
      await lists.locator("[data-dataset-show]").click();
      await save.click();
      await page.evaluate(() =>
        (window as any).__runtimeHost.endExport({ kind: "keyChanged" }),
      );
      await expect(result).toContainText("キーが替わりました");
      await expect(range).toHaveCount(0);
      await expect(name).toHaveCount(0);

      // Another key of the same Hub, or none: nothing read before stays.
      for (const [next, text] of [
        ["k-2", "キーが替わりました"],
        [undefined, "登録されていません"],
      ]) {
        await lists.locator("[data-dataset-names]").click();
        await name.selectOption("batches");
        await expect(lists.locator("[data-dataset-form]")).toBeVisible();
        await page.evaluate((next) => {
          (window as any).__runtimeHost.automations.databaseKey = next;
        }, next);
        await expect(issue).toContainText(text!);
        await expect(lists.locator("[data-dataset-form]")).toHaveCount(0);
        await expect(name).toHaveCount(0);
      }

      // Another Hub: nothing of the one before stays.
      await page.evaluate(() => {
        (window as any).__runtimeHost.automations.databaseKey = "k-3";
      });
      await lists.locator("[data-dataset-names]").click();
      await name.selectOption("batches");
      await expect(lists.locator("[data-dataset-form]")).toBeVisible();
      await page.evaluate(() => {
        (window as any).__runtimeHost.automations.hubId = "hub-2";
      });
      await expect(issue).toContainText("Hub が替わりました");
      await expect(lists.locator("[data-dataset-form]")).toHaveCount(0);
      await expect(name).toHaveCount(0);
    });

  test("does not take the names read with a key that was replaced meanwhile", async ({
    page,
  }) => {
    await start(page, { ...quiet(), hubId: "hub-1", databaseKey: "k-1" });
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.datasets = {
        server_datasets: () =>
          new Promise((resolve) => {
            host.answerNames = (key: string) =>
              resolve({ hubId: "hub-1", key, names: ["batches"] });
          }),
      };
    });
    await page.locator(ENTRY).click();
    const lists = dialog(page).locator("[data-automation-datasets]");
    const issue = lists.locator("[data-dataset-issue]");
    const name = lists.locator("[data-dataset-name]");
    const answer = (key: string) =>
      page.evaluate(
        (key) => (window as any).__runtimeHost.answerNames(key),
        key,
      );
    /** The screen has seen this state. */
    const registered = async (key?: string) => {
      await page.evaluate((key) => {
        (window as any).__runtimeHost.automations.databaseKey = key;
      }, key);
      const asked = async () =>
        (await calls(page)).filter((c) => c === "server_automations").length;
      const before = await asked();
      await expect.poll(asked, { timeout: 15_000 }).toBeGreaterThan(before + 1);
    };
    const ask = lists.locator("[data-dataset-names]");
    for (const [old, next, text] of [
      ["k-1", "k-2", "キーが替わりました"],
      ["k-2", undefined, "登録されていません"],
    ] as const) {
      await ask.click();
      await registered(next);
      await answer(old);
      await expect(issue).toContainText(text);
      await expect(name).toHaveCount(0);
    }
    // The names of a new key may come before the state that tells of it.
    await ask.click();
    await answer("k-3");
    await expect(name).toBeVisible();
    await registered("k-3");
    await expect(name).toBeVisible();
    await expect(issue).toHaveCount(0);
  });

  test("lets anyone see the lists, and only an administrator save one", async ({
    page,
  }) => {
    await start(page, { ...quiet(), hubId: "hub-1", databaseKey: "k" }, {});
    await page.evaluate(() => {
      const id = { name: "id", type: "int32", nullable: false };
      (window as any).__runtimeHost.datasets = {
        server_datasets: { hubId: "hub-1", key: "k", names: ["batches"] },
        server_dataset: {
          hubId: "hub-1",
          key: "k",
          name: "batches",
          contractVersion: "v-1",
          args: [],
          columns: [id],
          page: {
            key: ["id"],
            filters: [],
            sorts: [[{ column: "id", direction: "asc" }]],
            maxPageSize: 500,
          },
        },
        server_dataset_page: { rows: [["1"]], next: null },
      };
    });
    await page.locator(ENTRY).click();
    const lists = dialog(page).locator("[data-automation-datasets]");
    await lists.locator("[data-dataset-names]").click();
    await lists.locator("[data-dataset-name]").selectOption("batches");
    await lists.locator("[data-dataset-show]").click();
    await expect(lists.locator("[data-dataset-range]")).toHaveText(
      "1〜1 件目（ここまで）",
    );
    await expect(lists.locator("[data-dataset-export]")).toBeDisabled();
    await expect(lists).toContainText("CSV に保存できるのは管理者だけです");
  });

  for (const theme of ["light", "dark"] as const)
    test(`lets an administrator decide about the kept batches (${theme})`, async ({
      page,
    }) => {
      // Waits for the state to be read again several times.
      test.setTimeout(60_000);
      const now = Date.now();
      const row = (n: number, over: object, resendTo?: string) => ({
        automationName: "ロットの記録",
        triggeredAtMs: now - 3_600_000 + n * 60_000,
        hubId: "hub-1",
        resendTo,
        batch: {
          runId: `run-${n}`,
          command: "batch_log",
          contractVersion: "v-1",
          resend: false,
          recordName: "line_a",
          batchId: n,
          storedAtMs: now - 3_600_000,
          sending: false,
          state: "held",
          changes: n,
          tries: 1,
          ...over,
        },
      });
      const line = {
        hubId: "hub-1",
        command: "batch_log",
        contractVersion: "v-1",
        waiting: 2,
        neverSent: 2,
        held: 203,
        firstStoredAtMs: now - 3_600_000,
        firstReason: "db_contract_changed",
        stopped: { reason: "db_contract_changed", atMs: now - 60_000 },
        appliedVersion: "v-2",
      };
      const status = quiet();
      const stop = { id: "stop-1", reason: "restored", stoppedAtMs: now };
      await start(page, {
        ...status,
        hubId: "HUB-1",
        batches: {
          ...status.batches,
          sending: { kind: "stopped", stop },
          lines: [line],
        },
      });
      await page.evaluate(
        ({ theme, queued }) => {
          document.documentElement.dataset.theme = theme;
          (window as any).__runtimeHost.automationQueued = queued;
        },
        {
          theme,
          queued: {
            held: [
              row(41, { reason: "batch_answer_lost", sentAtMs: 1 }, "v-2"),
              row(42, { reason: "batch_duplicate" }, "v-2"),
              row(43, { reason: "batch_columns_changed" }),
            ],
            first: [row(44, { state: "waiting" }, "v-2")],
          },
        },
      );
      const entry = page.locator(ENTRY);
      await expect(entry).toHaveText("自動: バッチ送信停止 2・バッチ保留 203");
      await entry.click();
      const list = dialog(page);
      const message = list.locator("[data-automation-message]");
      const queue = list.locator("[data-automation-queue]");
      const held = (n: number) =>
        queue.locator(`[data-automation-held="run-${n}"]`);
      // Three are listed of all there are.
      await expect(queue.locator("[data-automation-held-more]")).toContainText(
        "203 件",
      );
      await expect(held(43)).toContainText("列が違う");
      await expect(
        held(43).getByRole("button", { name: /もう一度送る/ }),
      ).toHaveCount(0);
      await held(41)
        .getByRole("button", { name: /もう一度送る/ })
        .click();
      const confirm = list.locator("[data-automation-confirm]");
      await expect(confirm).toContainText("登録先の DB と表");
      await queue.scrollIntoViewIfNeeded();
      await page.screenshot({
        path: test.info().outputPath(`batch-queue-${theme}.png`),
      });
      await list.locator("[data-automation-yes]").click();
      await expect(message).toBeFocused();
      await expect(held(41)).toHaveCount(0);
      await held(42)
        .getByRole("button", { name: /送るのをやめる/ })
        .click();
      await expect(confirm.getByRole("button")).toHaveText([
        "送るのをやめる",
        "決めずに戻る",
      ]);
      await list.locator("[data-automation-yes]").click();
      await expect(held(42)).toHaveCount(0);
      await queue.getByRole("button", { name: /新しい版で送る/ }).click();
      await list.locator("[data-automation-yes]").click();
      await expect(message).toContainText("2 件を新しい版で");
      await list.getByRole("button", { name: /送信を再開/ }).click();
      await expect(confirm).toContainText("前の PC");
      await page.screenshot({
        path: test.info().outputPath(`batch-restore-${theme}.png`),
      });
      await list.locator("[data-automation-yes]").click();
      await expect(message).toContainText("再開しました");
      const same = {
        hubId: READ_HUB.hubId,
        revision: 3,
        command: "batch_log",
        from: "v-1",
        to: "v-2",
      };
      expect(await changes(page)).toEqual([
        [
          "server_automation_batch_resend",
          {
            runId: "run-41",
            confirmed: { changes: 41, contractVersion: "v-2" },
          },
        ],
        ["server_automation_batch_drop", { runId: "run-42", changes: 42 }],
        ["server_automation_batches_move", { same }],
        ["server_automation_batch_sending_resume", { stopId: "stop-1" }],
      ]);

      // Of two batches of the same number, the one chosen is given up; and not
      // once the state cannot be read, also from a confirmation open before.
      const other = "9b8a1c7d-2f4b-4a6c-8d9e-1f2a3b4c5d6e";
      await page.evaluate(
        ({ held, stop }) => {
          const host = (window as any).__runtimeHost;
          host.automationQueued.held = held;
          host.automations.batches.lines[0].held = 3;
          host.automations.batches.sending = { kind: "stopped", stop };
        },
        {
          stop,
          held: [
            row(43, {}, "v-1"),
            row(43, { runId: "run-b", recordName: "line_b" }, "v-1"),
            { ...row(43, { runId: "run-c" }, "v-1"), hubId: other },
          ],
        },
      );
      const drop = (run: string) =>
        queue
          .locator(`[data-automation-held="${run}"]`)
          .getByRole("button", { name: /送るのをやめる/ });
      await expect(
        queue.locator('[data-automation-held="run-b"]'),
      ).toContainText("line_b");
      await drop("run-c").click();
      await expect(confirm).toContainText(other);
      await list.locator("[data-automation-yes]").click();
      await expect(drop("run-c")).toHaveCount(0);
      expect((await changes(page)).at(-1)).toEqual([
        "server_automation_batch_drop",
        { runId: "run-c", changes: 43 },
      ]);
      const sent = (await changes(page)).length;
      const readable = (error: unknown) =>
        page.evaluate((error) => {
          (window as any).__runtimeHost.automationStatusError = error;
        }, error);
      const resume = list.getByRole("button", { name: /送信を再開/ });
      for (const opener of [drop("run-b"), resume]) {
        await opener.click();
        await expect(confirm).toBeVisible();
        await readable({ code: "gone" });
        await expect(confirm).toHaveCount(0);
        await expect(message).toContainText("操作はしていません");
        await expect(drop("run-b")).toHaveCount(0);
        await expect(resume).toHaveCount(0);
        await readable(null);
        await expect(resume).toBeVisible();
      }
      expect(await changes(page)).toHaveLength(sent);

      // What was read before is not shown as how it is now.
      await page.evaluate(() => {
        (window as any).__runtimeHost.automationError = { code: "gone" };
      });
      await expect(queue.locator("[data-automation-line-state]")).toHaveText(
        "今の様子は確かめられません",
      );
      await expect(queue.getByRole("button")).toHaveCount(0);
    });

  for (const theme of ["light", "dark"] as const)
    test(`shows how to look into a batch of an unknown result (${theme})`, async ({
      page,
    }) => {
      const run = {
        ...RUNS[0],
        id: "0199f900-0000-7000-8000-00000000000a",
        automationName: "ロットの記録",
        outcome: "uncertain",
        reason: "batch_answer_lost",
        batchSent: true,
      };
      await start(page, {
        ...quiet(),
        hubId: READ_HUB.hubId,
        uncertainRuns: [run],
      });
      await page.evaluate(
        ({ run, theme }) => {
          document.documentElement.dataset.theme = theme;
          const host = (window as any).__runtimeHost;
          host.automationRuns = [run, { ...host.automationRuns[1] }];
          host.automationBatches[run.id] = {
            sourceId: "0199f900-0000-7000-8000-0000000000ff",
            hubId: "5e8a1c7d-2f4b-4a6c-8d9e-1f2a3b4c5d6e",
            run,
            batch: {
              runId: run.id,
              command: "batch_log",
              contractVersion: "v-1",
              resend: false,
              recordName: "line_a",
              batchId: 42,
              values: [
                { column: "speed", value: 1.5 },
                { column: "total", value: "12.50" },
              ],
              storedAtMs: run.triggeredAtMs,
              sentAtMs: run.triggeredAtMs + 100,
              sending: false,
              changes: 2,
              state: "held",
              tries: 1,
              correlationId: "0199f900-0000-7000-8000-0000000000cc",
              reason: "batch_answer_lost",
            },
          };
        },
        { run, theme },
      );
      const entry = page.locator(ENTRY);
      await expect(entry).toHaveText("自動: 結果不明 1");
      await entry.click();
      const list = dialog(page);
      const issue = list.locator("[data-automation-issue]");
      await expect(issue).toContainText("DB に記録されたか分かりません");
      await expect(issue).not.toContainText("設備の値");
      await issue.getByRole("button", { name: "ロットの記録: 調べ方" }).click();
      const detail = list.getByRole("region", { name: "バッチの記録の内容" });
      await expect(detail.getByRole("heading").first()).toBeFocused();
      await expect(
        detail.locator("[data-automation-batch-steps] li"),
      ).toHaveCount(6);
      await expect(detail.locator("[data-automation-batch-hub]")).toHaveText(
        "5e8a1c7d-2f4b-4a6c-8d9e-1f2a3b4c5d6e",
      );
      // Sent to the Hub of before.
      await expect(
        detail.locator("[data-automation-batch-other-hub]"),
      ).toContainText(READ_HUB.hubId);
      await expect(detail.locator("[data-automation-batch-source]")).toHaveText(
        "0199f900-0000-7000-8000-0000000000ff",
      );
      await expect(
        detail.locator("[data-automation-batch-correlation]"),
      ).toHaveText("0199f900-0000-7000-8000-0000000000cc");
      await expect(detail.getByRole("row", { name: /total/ })).toContainText(
        "12.50",
      );
      await page.screenshot({
        path: test.info().outputPath(`batch-detail-${theme}.png`),
      });

      // The next batch succeeds: what is being looked into stays.
      await page.evaluate((next) => {
        (window as any).__runtimeHost.automations = next;
      }, quiet());
      await expect(entry).toHaveText("自動 2");
      await expect(detail).toBeVisible();
      await detail.getByRole("button").click();
      await expect(detail).toHaveCount(0);
      // Only a run with a batch record has it, and it can be opened again.
      const opener = list.getByRole("button", { name: /バッチの内容/ });
      await expect(opener).toHaveCount(1);
      await opener.click();
      await expect(detail).toContainText("line_a");
      await detail.getByRole("button").click();
      await expect(opener).toBeFocused();
      expect(await changes(page)).toEqual([]);
    });

  test("closes a confirmation once another definition is applied", async ({
    page,
  }) => {
    await start(page, troubled());
    await page.locator(ENTRY).click();
    const list = dialog(page);
    const row = list.locator('[data-automation-row="b"]');
    await row.getByRole("button").click();
    await expect(list.locator("[data-automation-confirm]")).toBeVisible();
    await page.evaluate(() => {
      (window as any).__runtimeHost.automations.applied.revision = 4;
    });
    await expect(list.locator("[data-automation-confirm]")).toHaveCount(0);
    await expect(list.locator("[data-automation-message]")).toContainText(
      "確かめを閉じました",
    );
    expect(await changes(page)).toEqual([]);
  });

  test("does not keep the last state while the server does not answer", async ({
    page,
  }) => {
    await start(page, quiet());
    const entry = page.locator(ENTRY);
    await expect(entry).toHaveText("自動 2");
    await page.evaluate(() => {
      const host = (window as any).__runtimeHost;
      host.automationHold = new Promise<void>((done) => {
        host.releaseAutomations = done;
      });
    });
    await expect(entry).toHaveText("自動: 確かめられません", {
      timeout: 15_000,
    });
    await page.evaluate((next) => {
      const host = (window as any).__runtimeHost;
      host.automations = next;
      host.automationHold = null;
      host.releaseAutomations();
    }, troubled());
    await expect(entry).toHaveText("自動: 後始末の失敗 1・止まった処理 1");
  });

  test("leaves the changes to an administrator", async ({ page }) => {
    await start(page, troubled(), {});
    await page.locator(ENTRY).click();
    const list = dialog(page);
    await expect(list.locator("[data-automation-admin]")).toBeVisible();
    for (const button of await list.locator("[data-automation-change]").all())
      await expect(button).toBeDisabled();
  });

  for (const theme of ["light", "dark"])
    test(`stays readable in ${theme}`, async ({ page }) => {
      await start(page, troubled());
      await page.evaluate(
        (theme) => document.documentElement.setAttribute("data-theme", theme),
        theme,
      );
      await page.locator(ENTRY).click();
      const list = dialog(page);
      await expect(
        list.locator('[data-automation-run="run-old"]'),
      ).toContainText("実行せず（前の実行が終わっていない）");
      await list
        .locator("[data-automation-issue]")
        .first()
        .getByRole("button")
        .click();
      // The contrast of each text with what is painted behind it.
      const ratios = await list.evaluate((root) => {
        const canvas = document.createElement("canvas").getContext("2d", {
          willReadFrequently: true,
        })!;
        canvas.canvas.width = canvas.canvas.height = 1;
        const light = (layers: string[]) => {
          canvas.clearRect(0, 0, 1, 1);
          for (const color of layers) {
            canvas.fillStyle = color;
            canvas.fillRect(0, 0, 1, 1);
          }
          const [r, g, b] = [...canvas.getImageData(0, 0, 1, 1).data].map(
            (v) => {
              const c = v / 255;
              return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
            },
          );
          return 0.2126 * r + 0.7152 * g + 0.0722 * b;
        };
        return [
          ...root.querySelectorAll(
            "[data-automation-issue] p, [data-automation-issue] strong, [data-automation-issue] .time, [data-automation-confirm] p, [data-automation-applied], h3, td, th",
          ),
        ]
          .filter((e) => e.textContent!.trim())
          .map((e) => {
            const layers: string[] = [];
            for (let at: Element | null = e; at; at = at.parentElement)
              layers.unshift(getComputedStyle(at).backgroundColor);
            const back = light(layers);
            const text = light([...layers, getComputedStyle(e).color]);
            const [hi, lo] = back > text ? [back, text] : [text, back];
            return {
              text: e.textContent!.trim().slice(0, 20),
              ratio: (hi + 0.05) / (lo + 0.05),
            };
          });
      });
      expect(ratios.length).toBeGreaterThan(10);
      expect(ratios.filter((r) => r.ratio < 4.5)).toEqual([]);
      const shot = process.env.AUTOMATION_SHOTS;
      if (shot) await page.screenshot({ path: `${shot}/${theme}.png` });
    });
});
