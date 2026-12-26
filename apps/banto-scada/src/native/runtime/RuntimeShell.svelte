<script lang="ts">
  import * as m from "../../lib/paraglide/messages.js";
  import { appLanguage } from "../../lib/localization.svelte";
  const locale = $derived(appLanguage.locale);
  import { createLocalUiSettings } from "@banto/admin-core";
  import { nativePersonalLanguage } from "./personal-language";
  import {
    DESKTOP_TERMINAL,
    usePersonalLanguage,
    useTerminalLocale,
  } from "../../lib/display-language.svelte";
  import { onDestroy, onMount, untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { StatusBadge } from "@banto/ui";
  import AuthControls from "../auth/AuthControls.svelte";
  import CloseConfirm from "../CloseConfirm.svelte";
  import type { NativeAuthClient } from "../auth/client";
  import {
    AuthSession,
    canChangeSettings,
    canRequestScadaAck,
    languagePerson,
    scadaAckGeneration,
    viewerKey,
    tagOperatorAuth,
  } from "../auth/session.svelte";
  import {
    hubReadLost,
    nativeReadSource,
    readPhaseText,
    runtimeReadStart,
    type ReadPhase,
    type StreamState,
  } from "../sources";
  import type { ReadSource } from "../../lib/designer/controllers/read-presentation.svelte";
  import { applyWindowTitle } from "../../lib/window-title";
  import { runtimeAlarmFeed, runtimeServerAlarmFeed } from "../project-file";
  import {
    alarmSourceWatch,
    chooseAlarmFeed,
    followAlarmSource,
    type AlarmSourceName,
  } from "../../lib/server-alarm-feed";
  import {
    createNativeHistory,
    nativeHistorySource,
    runtimeHistoryContext,
  } from "../history";
  import { runtimeLiveStart, type NativeListen } from "../live-trend";
  import { createLiveTrendState } from "../../lib/history/live-trend-state.svelte";
  import { createAlarmFeedController } from "../../lib/alarm-list/alarm-feed-controller.svelte";
  import { provideAlarmAckHost } from "../../lib/alarm-list/alarm-ack-host";
  import { provideAlarmHistory } from "../../lib/alarm-list/alarm-history-source.svelte";
  import { provideOperationHistory } from "../../lib/alarm-list/operation-history-source.svelte";
  import {
    deliveredGatePort,
    provisionalGatePort,
  } from "../../lib/provisional-gate";
  import { createProvisionalGateState } from "../../lib/provisional-gate-state.svelte";
  import AlarmListWindow from "../../lib/alarm-list/AlarmListWindow.svelte";
  import AlarmSettingsWindow from "../../lib/alarm-list/AlarmSettingsWindow.svelte";
  import { alarmSettingsEntryReason } from "../../lib/alarm-settings";
  import { setAlarmViewProject } from "../../lib/alarm-view-state.svelte";
  import type { AlarmFeed } from "../../lib/project-file-service";
  import HistoryWorkspace from "../../lib/history/HistoryWorkspace.svelte";
  import { createHistoryController } from "../../lib/history/presentation";
  import {
    trendObjectDefinitionId,
    historyContext,
    type HistoryPreset,
    type HistoryService,
  } from "../../lib/history/workspace-model";
  import RuntimeOperator from "./RuntimeOperator.svelte";
  import {
    createOperationHost,
    notifyingOperationHost,
  } from "../../lib/operation-faceplate";
  import { createBatchHost } from "../../lib/operation-batch";
  import {
    createTagoutHost,
    tagOperator,
    createTagoutMirror,
    type TagoutMirror,
    type TagoutSnapshot,
  } from "../../lib/tagout";
  import { tagEntryBadge } from "../../lib/tagout-list";
  import TagListWindow from "./TagListWindow.svelte";
  import OperationSettingsWindow from "./OperationSettingsWindow.svelte";
  import OperationHistoryWindow from "./OperationHistoryWindow.svelte";
  import ServerEntry from "../server/ServerEntry.svelte";
  import AutomationEntry from "../automation/AutomationEntry.svelte";
  import { createAutomationHost } from "../automation/automations";
  import {
    createServerHost,
    type TerminalServerStatus,
  } from "../server/server-status";
  import { createOperationHistoryHost } from "../../lib/operation-history";
  import {
    createOperationSettingsHost,
    settingsErrorCode,
    writeBadge,
    type OperationKeyStatus,
  } from "./operation-settings";
  import {
    createNativeRecordingManagement,
    runtimeRecordingContext,
  } from "../recording-management";
  import type { RecordingManagementService } from "../../lib/recording-management/service";
  import {
    inspectRuntimeRecording,
    recordingFailureView,
    runtimeRecordingBadge,
    type RuntimeRecordingView,
  } from "./recording-status";
  import {
    alarmDefinitionNotice,
    loadRuntimeProject,
    projectFailureText,
    hubKeyRefused,
    runtimeHubView,
    type HubOutcome,
    type HubStatus,
    type RuntimeProject,
  } from "./runtime-state";

  /**
   * The Runtime window (Runtime mode design §6-4): the operator view of the
   * host's startup Project and a top bar. No menubar, work tabs, panes, file
   * operations or preview switch, and no route to the Editor screen.
   */
  let { authClient }: { authClient: NativeAuthClient } = $props();
  /** How often the top bar reads the write state again. */
  const WRITE_STATUS_POLL_MS = 5000;
  // The client is fixed for the life of the window.
  // svelte-ignore state_referenced_locally
  const authSession = new AuthSession(authClient);

  let loaded = $state.raw<RuntimeProject>();
  // 札掛け（#315）: 小窓（T3b）と上端の「札 n」・一覧の窓（T4a）が同じ host を使う。
  const tagoutHost = createTagoutHost(
    (command, args) => invoke(command, args),
    (event, handler) => listen(event, handler),
    // 掛け外しの小窓の利用者と送れない理由（tagout-operator-identity §7）。
    () => tagOperator(tagOperatorAuth(authSession.view)),
  );
  // The faceplate's operation rows (operation stage 3 §8) for the startup Project.
  const operations = $derived(
    loaded?.status === "opened"
      ? notifyingOperationHost(
          createOperationHost(
            (command, args) => invoke(command, args),
            loaded.project.manifest.projectId,
            loaded.projectDigest,
            // 一括の進み具合は呼んだ webview にだけ届く（#312 W4c・W4d）。
            createBatchHost(
              (command, args) => invoke(command, args),
              (event, handler) => getCurrentWebview().listen(event, handler),
            ),
            // 札掛け（#315 T3b）: 札は server が持ち、host の知らせで読み直す。
            tagoutHost,
            // server が今書けるか（S9b-5c）: 書き手が無ければ理由を行に出す。
            async () => (await serverHost.status()).server?.writer,
          ),
          () => operationRows.signal(),
        )
      : undefined,
  );
  let wrongMode = $state(false);
  let hubOutcome = $state.raw<HubOutcome>("none");
  // The key can be revoked while this window reads: only the read's frames
  // say so, after `runtime_hub_connect` answered connected.
  let keyRefused = $state(false);
  const hub = $derived(
    runtimeHubView(keyRefused ? "refused" : hubOutcome, locale),
  );
  let hubBusy = $state(false);
  let stream = $state.raw<{ phase: ReadPhase; state?: StreamState }>();
  let readSource = $state.raw<ReadSource>();
  /** The answer of `runtime_alarm_status`; none before it. */
  let alarmMatch = $state<string>();
  const alarmNotice = $derived(
    alarmMatch === undefined ? null : alarmDefinitionNotice(alarmMatch, locale),
  );
  let secondInstance = $state(false);
  let message = $state("");

  // Hub connection and the read subscription fail separately: a failed
  // subscription start leaves the Hub connected but values stopped, so it
  // gets its own state and a retry that only re-creates the subscription.
  let readFailed = $state(false);
  /** 読んでいる間に Hub へ届かなくなった。値が読めるまで自動でつなぎ直す。 */
  let hubLost = $state(false);

  const project = $derived(
    loaded?.status === "opened" ? loaded.project : undefined,
  );

  // Alarms (Runtime mode design §5, §6-4): the same feed controller as the
  // Editor, over the Runtime's commands (no `alarm_apply` / sound import).
  let provisionalAlarmFeed = $state.raw<AlarmFeed>();
  let serverAlarmFeed = $state.raw<AlarmFeed>();
  // 警報の元（#480 P6b-2b）: server が `alarmServer` なら server の写しの feed。
  let alarmSource = $state<AlarmSourceName | null>(null);
  const alarmFeed = $derived(
    chooseAlarmFeed(alarmSource, provisionalAlarmFeed, serverAlarmFeed),
  );
  $effect(() =>
    followAlarmSource(
      alarmSourceWatch((command, args) => invoke(command, args), listen),
      (source) => (alarmSource = source),
    ),
  );
  /** A shared terminal keeps no Hub connection: it only reads through its
   * server (PR-R3, terminal connection design §7.1 の 2). */
  let shared = $state(false);
  // この端末の暫定 Engine の扱い（#480 P6b-5b）。共有の端末は自分の扱いが
  // `notConfigured` なので、server が届けた server の PC の扱いを出す（P6b-5c、
  // 文だけで「確かめ直す」は無い）。
  const gatePort = provisionalGatePort(
    (command, args) => invoke(command, args),
    listen,
  );
  const sharedGatePort = deliveredGatePort(
    (command, args) => invoke(command, args),
    listen,
  );
  const gate = createProvisionalGateState(
    () => (shared ? sharedGatePort : gatePort),
    { shared: () => shared },
  );
  /** `provisional` の共有の端末は警報を出さず、server の PC へ案内する（§5.1）。 */
  const sharedProvisional = $derived(shared && alarmSource === "provisional");
  const alarms = createAlarmFeedController({
    silencePolicy: () => ({
      project,
      allowScadaAck: canRequestScadaAck(authSession.view),
      ackGeneration: scadaAckGeneration(authSession.view),
    }),
    feed: () => alarmFeed,
    projectId: () => project?.manifest.projectId ?? "",
    onerror: (text) => (message = text),
    // 切替の保留・警報サーバーの判定（共有の端末では届いた server の PC の扱い）を
    // 先に出す。何も無ければ、`provisional` の共有の端末は server の PC へ案内する。
    override: () =>
      gate.view?.kind ?? (sharedProvisional ? "sharedProvisional" : null),
    locale: () => locale,
  });
  $effect(() => {
    if (project) setAlarmViewProject(project);
  });
  // 画面に置く警報の一覧からの ACK（窓と同じ送り先）。
  provideAlarmAckHost({
    feed: () => alarmFeed,
    snapshot: () => alarms.snapshot,
    snapshotCurrent: () => alarms.snapshotCurrent,
    allowScadaAck: () => canRequestScadaAck(authSession.view),
    ackGeneration: () => scadaAckGeneration(authSession.view),
    viewer: () => viewerKey(authSession.view),
    onrefresh: () => alarms.refresh(),
  });
  // 画面に置く警報の履歴（置いた部品のすべてが同じ行を見る）。
  provideAlarmHistory({
    feed: () => alarmFeed,
    alarms,
    projectId: () => project?.manifest.projectId ?? "",
    viewer: () => viewerKey(authSession.view),
  });
  let alarmListOpen = $state(false);
  let alarmSettingsOpen = $state(false);
  let alarmListOpener: Element | null = null;
  let alarmSettingsOpener: Element | null = null;
  let alarmEntry = $state<HTMLButtonElement>();
  const alarmSettingsReason = $derived(alarmSettingsEntryReason(alarmFeed));
  function openAlarmList() {
    if (alarmListOpen) return;
    alarmListOpener = document.activeElement;
    alarmListOpen = true;
  }
  // The operation history (operation stage 3 §9, O4b): read-only, opened
  // from the top bar like the alarm list.
  const operationHistory = createOperationHistoryHost((command, args) =>
    invoke(command, args),
  );
  // 画面に置く操作履歴（置いた部品のすべてが同じ行を見る）。
  const operationRows = provideOperationHistory({
    history: operationHistory,
    tags: {
      host: tagoutHost,
      server: async () => {
        const { server, terminalId } = await serverHost.status();
        return server
          ? JSON.stringify([
              server.serviceId,
              server.instanceId,
              terminalId ?? null,
            ])
          : null;
      },
    },
    project: () => project,
    viewer: () => viewerKey(authSession.view),
  });
  let operationHistoryOpen = $state(false);
  let operationHistoryOpener: Element | null = null;
  let operationHistoryEntry = $state<HTMLButtonElement>();
  function openOperationHistory() {
    if (operationHistoryOpen) return;
    operationHistoryOpener = document.activeElement;
    operationHistoryOpen = true;
  }
  // 上端の「札 n」と札の一覧の窓（equipment-tagout §7、#315 T4a）。写しは
  // 表示にだけ使い、host の知らせ（`tagout_changed`・`server_status_changed`）
  // で読み直す。
  let tagSnapshot = $state.raw<TagoutSnapshot>({ kind: "loading" });
  let tagMirror: TagoutMirror | null = null;
  $effect(() => {
    if (!project) return;
    const mirror = createTagoutMirror(
      tagoutHost,
      (next) => (tagSnapshot = next),
    );
    tagMirror = mirror;
    tagSnapshot = mirror.current();
    return () => {
      mirror.stop();
      if (tagMirror === mirror) tagMirror = null;
      tagSnapshot = { kind: "loading" };
    };
  });
  const tagBadge = $derived(tagEntryBadge(tagSnapshot, locale));
  const refreshTags = async () => {
    const mirror = tagMirror;
    if (!mirror) return false;
    await mirror.refresh();
    const now = mirror.current();
    return now.kind === "loaded" && now.tracking && !now.rereading;
  };
  let tagListOpen = $state(false);
  let tagListOpener: Element | null = null;
  let tagListEntry = $state<HTMLButtonElement>();
  function openTagList() {
    if (tagListOpen) return;
    tagListOpener = document.activeElement;
    tagListOpen = true;
  }
  function openAlarmSettings() {
    if (alarmSettingsOpen || alarmSettingsReason) return;
    alarmSettingsOpener = document.activeElement;
    alarmSettingsOpen = true;
  }
  /** Focus back to the opener while it is still shown, else the top bar entry. */
  function restoreFocus(opener: Element | null, entry?: HTMLElement) {
    if (
      (opener instanceof HTMLElement || opener instanceof SVGElement) &&
      opener.isConnected &&
      !opener.closest("[inert]") &&
      opener.getClientRects().length
    ) {
      opener.focus();
      return undefined;
    }
    return entry;
  }

  // The write key and the write state (operation stage 3 §7, §8, O2c-4a): a
  // top bar badge read every few seconds (a write may trip the key), and the
  // terminal settings window for the key and 「書込みを再開」.
  // host 1 of the scada-server (S9b-2b): the top bar state and its window.
  const serverHost = createServerHost(
    (command, args) => invoke(command, args),
    (event, handler) => listen(event, () => handler()),
  );
  // The server's automations (S10b A3-2), shown on the server's terminal.
  const automationHost = createAutomationHost((command, args) =>
    invoke(command, args),
  );
  const operationSettings = createOperationSettingsHost((command, args) =>
    invoke(command, args),
  );
  let writeView = $state.raw<
    { status: OperationKeyStatus } | { error: string } | undefined
  >();
  /** この端末の server の状態（S9b-5c: 共有の端末か、server が今書けるか）。 */
  let serverView = $state.raw<TerminalServerStatus | null>(null);
  const writeEntryBadge = $derived(writeBadge(writeView, serverView, locale));
  let writeSettingsOpen = $state(false);
  let writeSettingsOpener: Element | null = null;
  let writeEntry = $state<HTMLButtonElement>();
  let writeReading = false;
  /** Bumped by the window's answers, so an older poll never overwrites them. */
  let writeGeneration = 0;
  async function readWriteStatus() {
    if (writeReading) return;
    writeReading = true;
    const generation = writeGeneration;
    let next: { status: OperationKeyStatus } | { error: string };
    try {
      // 読めなければ前の値のまま（上端の札は鍵の状態で出す）。
      void serverHost
        .status()
        .then((server) => (serverView = server))
        .catch(() => {});
      next = { status: await operationSettings.status() };
    } catch (error) {
      next = { error: settingsErrorCode(error) };
    } finally {
      writeReading = false;
    }
    if (generation === writeGeneration) writeView = next;
  }
  function writeChanged(
    view: { status: OperationKeyStatus } | { error: string },
  ) {
    writeGeneration++;
    writeView = view;
  }
  function openWriteSettings() {
    if (writeSettingsOpen) return;
    writeSettingsOpener = document.activeElement;
    writeSettingsOpen = true;
  }
  $effect(() => {
    if (!project) return;
    void readWriteStatus();
    const timer = setInterval(
      () => void readWriteStatus(),
      WRITE_STATUS_POLL_MS,
    );
    return () => clearInterval(timer);
  });

  // History (Runtime mode design §5): the context of the startup Project comes
  // from `runtime_history_context`; the Project never changes in this window.
  let historyService = $state.raw<HistoryService>();
  const nativeHistory = createNativeHistory(
    invoke,
    (service) => (historyService = service),
    runtimeHistoryContext,
  );
  const historyController = createHistoryController();
  // The always-on trend (historian-live-trend §3.5, #359 L4c): one controller
  // for this window over the same context; the main screen's trend
  // placements show and hide themselves. The workspace's own search goes
  // first (§2.3).
  const liveTrend = createLiveTrendState({
    invoke,
    listen: listen as NativeListen,
    source: nativeHistorySource(invoke),
    start: runtimeLiveStart,
    refreshContext: () => {
      if (project) nativeHistory.refresh(project);
    },
    hidden: () => document.hidden,
  });
  $effect(() => {
    const current = project;
    const selection = current
      ? historyContext(historyService, current)
      : undefined;
    liveTrend.controller.setContext(
      current,
      selection?.phase === "ready" ? selection.context : undefined,
    );
  });
  const stopWorkspaceBusy = historyController.subscribe((state) =>
    liveTrend.controller.workspaceBusy(state.phase === "loading"),
  );
  let historyOpen = $state(false);
  let historyPreset = $state.raw<
    (HistoryPreset & { popupToken?: object }) | undefined
  >();
  let historyOpener: Element | null = null;
  let historyEntry = $state<HTMLButtonElement>();
  let operator = $state<{
    showEquipmentPicker: (o: HTMLElement) => void;
    hasScreen: () => boolean;
  }>();
  /** A plan applied after startup gives a context only when asked again. */
  function askContextAgain() {
    if (project && !historyService) nativeHistory.refresh(project);
  }
  function openHistory() {
    if (!project) return;
    askContextAgain();
    historyOpener = document.activeElement;
    historyPreset = undefined;
    historyOpen = true;
  }
  /** A trend object of the operator view opens its saved definition. */
  function openTrend(screenId: string, objectId: string, popupToken?: object) {
    if (!project) return;
    const definitionId = trendObjectDefinitionId(project, screenId, objectId);
    if (!definitionId) return;
    askContextAgain();
    historyOpener = document.activeElement;
    historyPreset = { definitionId, token: {}, popupToken };
    historyOpen = true;
  }
  function retireTrend(token: object) {
    if (historyPreset?.popupToken === token) {
      historyOpen = false;
      historyPreset = undefined;
    }
  }

  // Recording (Runtime mode design §6-4, §8, §10-3 案 A): only its state, from
  // `recording_status` over the startup Project's context
  // (`runtime_recording_context`, Viewer or above). Starting, resuming and
  // stopping are Editor's; the service here never carries those operations.
  let recording = $state.raw<RuntimeRecordingView>({ state: "signedOut" });
  let recordingService: RecordingManagementService | undefined;
  let recordingInspection = 0;
  const nativeRecording = createNativeRecordingManagement(
    invoke,
    (service) => {
      recordingService = service;
      if (service) void inspectRecording();
    },
    () => {},
    undefined,
    {
      request: runtimeRecordingContext,
      failed: (error) => (recording = recordingFailureView(error)),
    },
  );
  const recordingBadge = $derived(runtimeRecordingBadge(recording, locale));
  let recordingSessionKey: string | undefined;
  $effect(() => {
    if (!project) return;
    const view = authSession.view;
    const session = view.status === "ready" ? view.session : null;
    const sessionKey = JSON.stringify(
      session ? [session.identity.id, session.role, session.kind] : null,
    );
    if (sessionKey !== recordingSessionKey) {
      recordingSessionKey = sessionKey;
      recording = session ? { state: "loading" } : { state: "signedOut" };
    }
    nativeRecording.update(project, {
      signedIn: !!session,
      admin: false,
      sessionKey,
    });
  });
  async function inspectRecording() {
    const service = recordingService;
    if (!service) return;
    const issued = ++recordingInspection;
    recording = { state: "loading" };
    const next = await inspectRuntimeRecording(
      service,
      `runtime-inspection:${issued}`,
    );
    if (issued === recordingInspection && service === recordingService)
      recording = next;
  }
  /** A click inspects again, or asks for the context again after a failure. */
  function refreshRecording() {
    if (recordingService) void inspectRecording();
    else if (recording.state === "unavailable") {
      recording = { state: "loading" };
      nativeRecording.refresh();
    }
  }

  async function connect() {
    if (hubBusy) return;
    hubBusy = true;
    readSource = undefined;
    stream = undefined;
    readFailed = false;
    hubLost = false;
    try {
      const status = await invoke<HubStatus>("runtime_hub_connect");
      hubOutcome = { ok: true, status };
    } catch (error) {
      hubOutcome = { ok: false, error };
    } finally {
      hubBusy = false;
    }
    // The values come through scada-server (PR-R3): the read starts whether
    // or not this window reached the Hub, and its frames say why not.
    startReading();
  }

  async function startRuntime() {
    try {
      shared = (await serverHost.status()).mode === "shared";
    } catch {
      shared = false;
    }
    if (shared) startReading();
    else await connect();
  }

  /** A new source object makes the read presentation subscribe again. */
  function startReading() {
    readFailed = false;
    keyRefused = false;
    hubLost = false;
    stream = undefined;
    readSource = nativeReadSource(runtimeReadStart, (phase, state) => {
      stream = { phase, state };
      keyRefused = hubKeyRefused(keyRefused, state);
      hubLost = hubReadLost(hubLost, state);
      if (phase === "unauthorized") {
        readSource = undefined;
        readFailed = false;
        hubOutcome = "expired";
      } else if (phase === "startFailed") {
        readFailed = true;
      }
    });
  }

  async function checkAlarms() {
    try {
      alarmMatch = await invoke<string>("runtime_alarm_status");
    } catch {
      alarmMatch = "unknown";
    }
  }

  let unlisten: (() => void) | undefined;
  let disposed = false;
  // The login, not every re-read of the session: a refresh that finds the
  // same login keeps the choice and its save.
  const person = $derived(languagePerson(authSession.view)?.operator);
  const login = $derived(languagePerson(authSession.view)?.generation);
  $effect(() => {
    const store =
      person && login !== undefined
        ? nativePersonalLanguage(invoke, person, login)
        : undefined;
    untrack(() => void usePersonalLanguage(store, (text) => (message = text)));
  });
  onMount(() => {
    void useTerminalLocale(
      createLocalUiSettings(),
      DESKTOP_TERMINAL,
      (text) => (message = text),
    );
    void listen("scada:second-instance", () => {
      secondInstance = true;
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    });
    void (async () => {
      try {
        if ((await invoke("app_mode")) !== "runtime") {
          wrongMode = true;
          return;
        }
      } catch {
        wrongMode = true;
        return;
      }
      const result = await loadRuntimeProject((command, args) =>
        invoke(command, args),
      );
      if (disposed) {
        if (result.status === "opened") result.store.dispose();
        return;
      }
      loaded = result;
      if (result.status !== "opened") return;
      void applyWindowTitle(
        `${result.project.manifest.name.trim() || result.fileName} - Banto SCADA Runtime`,
      ).catch(() => {});
      void checkAlarms();
      provisionalAlarmFeed = runtimeAlarmFeed((command, args) =>
        invoke(command, args),
      );
      serverAlarmFeed = runtimeServerAlarmFeed((command, args) =>
        invoke(command, args),
      );
      nativeHistory.update(result.project);
      await startRuntime();
    })();
  });
  onDestroy(() => {
    disposed = true;
    nativeRecording.dispose();
    unlisten?.();
    nativeHistory.dispose();
    stopWorkspaceBusy();
    liveTrend.controller.dispose();
    historyController.dispose();
    if (loaded?.status === "opened") loaded.store.dispose();
  });
</script>

<div class="runtime-shell" data-runtime-shell>
  {#if secondInstance}
    <div
      class="runtime-notice"
      role="alert"
      data-runtime-second-instance
      lang={locale}
    >
      <span>{m.bar_second_instance({}, { locale })}</span>
      <button type="button" onclick={() => (secondInstance = false)}
        >{m.bar_close({}, { locale })}</button
      >
    </div>
  {/if}
  {#if wrongMode}
    <main class="runtime-failure" data-runtime-failure>
      <h1 lang={locale}>{m.bar_wrong_mode({}, { locale })}</h1>
    </main>
  {:else if !loaded}
    <main class="runtime-failure" role="status" lang={locale}>
      {m.bar_project_loading({}, { locale })}
    </main>
  {:else if loaded.status === "failed"}
    <main class="runtime-failure" data-runtime-failure lang={locale}>
      <h1>{m.bar_project_failed({}, { locale })}</h1>
      <dl>
        <dt>{m.bar_project_file({}, { locale })}</dt>
        <dd data-runtime-file>
          {loaded.fileName || m.bar_project_file_unknown({}, { locale })}
        </dd>
        <dt>{m.bar_project_reason({}, { locale })}</dt>
        <dd data-runtime-reason>{projectFailureText(loaded.reason, locale)}</dd>
      </dl>
    </main>
  {:else}
    <!-- The name of the bar is read in the display language. What is still
    Japanese only in it (messages, the windows) says so itself. -->
    <header
      class="runtime-bar"
      aria-label={m.bar_label({}, { locale })}
      lang={locale}
    >
      <strong class="runtime-name" lang="ja" title={loaded.fileName}
        >{loaded.project.manifest.name || loaded.fileName}</strong
      >
      {#if !shared}
        <span
          data-hub-status
          lang={locale}
          title={!hubBusy && hub.connected && hubLost
            ? m.hub_reconnecting_title({}, { locale })
            : hub.text}
          ><StatusBadge
            variant={hubBusy
              ? "neutral"
              : hub.connected
                ? readFailed || hubLost
                  ? "warning"
                  : "success"
                : hub.needsEditor
                  ? "warning"
                  : "danger"}
            label={hubBusy
              ? m.hub_busy({}, { locale })
              : hub.connected
                ? readFailed
                  ? m.hub_read_stopped({}, { locale })
                  : hubLost
                    ? m.hub_reconnecting({}, { locale })
                    : m.hub_connected({ count: hub.tagCount }, { locale })
                : m.hub_disconnected({}, { locale })}
          /></span
        >
        {#if !hubBusy && !hub.connected}
          <span
            class="runtime-hub-text"
            role="status"
            lang={locale}
            data-runtime-hub-message>{hub.text}</span
          >
          {#if !hub.needsEditor}
            <button type="button" onclick={() => void connect()} lang={locale}
              >{m.runtime_reconnect({}, { locale })}</button
            >
          {/if}
        {/if}
      {/if}
      {#if stream}
        <span
          class="runtime-stream"
          role="status"
          lang={locale}
          data-runtime-stream
          >{m.read_status(
            { phase: readPhaseText(stream.phase, stream.state, locale) },
            { locale },
          )}</span
        >
      {/if}
      {#if readFailed && !hubBusy}
        <button type="button" onclick={startReading} lang={locale}
          >{m.runtime_retry_read({}, { locale })}</button
        >
      {/if}
      <ServerEntry host={serverHost} {locale} />
      <AutomationEntry
        host={automationHost}
        allowed={canChangeSettings(authSession.view)}
        {locale}
      />
      <button
        type="button"
        class="runtime-entry"
        bind:this={tagListEntry}
        onclick={openTagList}
        title={tagBadge.title}
        lang={locale}
        data-runtime-tagout-entry
        data-runtime-tagout-known={tagBadge.known ? "true" : "false"}
        ><StatusBadge
          variant={tagBadge.variant}
          label={tagBadge.label}
        /></button
      >
      <!-- runtime_alarm_status はこの PC の暫定 Engine の適用状態だけを返す。 -->
      {#if alarmNotice && alarmSource !== "alarmServer" && !sharedProvisional}
        <span
          class="runtime-alarm-notice"
          lang={locale}
          role="status"
          data-runtime-alarm>{alarmNotice}</span
        >
      {/if}
      <button
        type="button"
        class="runtime-entry"
        bind:this={alarmEntry}
        onclick={openAlarmList}
        title={m.alarm_open_list({}, { locale })}
        lang={locale}
        data-runtime-alarm-entry
        ><StatusBadge
          variant={alarms.healthy ? "neutral" : "warning"}
          label={alarms.label}
        /></button
      >
      <button
        type="button"
        bind:this={operationHistoryEntry}
        onclick={openOperationHistory}
        data-runtime-operation-history-entry
        lang={locale}>{m.runtime_operation_history({}, { locale })}</button
      >
      {#if alarms.soundNotice}<span lang={locale} data-alarm-sound-fallback
          ><StatusBadge variant="warning" label={alarms.soundNotice} /></span
        >{/if}
      <button
        type="button"
        class="runtime-entry"
        onclick={refreshRecording}
        disabled={recording.state === "signedOut" ||
          recording.state === "loading"}
        title={recordingBadge.title}
        lang={locale}
        data-runtime-recording
        ><StatusBadge
          variant={recordingBadge.variant}
          label={recordingBadge.label}
        /></button
      >
      {#if recordingBadge.note}
        <span class="runtime-stream" lang={locale} data-runtime-recording-note
          >{recordingBadge.note}</span
        >
      {/if}
      <button
        type="button"
        class="runtime-entry"
        bind:this={writeEntry}
        onclick={openWriteSettings}
        title={writeEntryBadge.title || m.write_loading_title({}, { locale })}
        lang={locale}
        data-runtime-write-entry
        ><StatusBadge
          variant={writeEntryBadge.variant}
          label={writeEntryBadge.label}
        /></button
      >
      <button
        type="button"
        bind:this={historyEntry}
        onclick={openHistory}
        data-runtime-history-entry
        lang={locale}>{m.runtime_history_trends({}, { locale })}</button
      >
      <button
        type="button"
        onclick={(event) => operator?.showEquipmentPicker(event.currentTarget)}
        disabled={!operator?.hasScreen()}
        title={operator?.hasScreen()
          ? m.runtime_equipment_hint({}, { locale })
          : m.runtime_equipment_unavailable({}, { locale })}
        data-runtime-equipment-list-entry
        lang={locale}>{m.runtime_equipment_list({}, { locale })}</button
      >
      {#if message}
        <span class="runtime-message" lang="ja" role="alert">{message}</span>
      {/if}
      <div class="runtime-auth">
        <AuthControls session={authSession} align="end" runtime {locale} />
      </div>
    </header>
    <div class="runtime-stage">
      <RuntimeOperator
        bind:this={operator}
        project={loaded.project}
        store={loaded.store}
        {readSource}
        onmessage={(text) => (message = text)}
        onopentrend={openTrend}
        onretiretrend={retireTrend}
        onopenalarms={openAlarmList}
        onopenoperations={openOperationHistory}
        onsilencebuzzer={alarms.canSilence ? alarms.silenceBuzzer : undefined}
        {overlays}
        {operations}
        tagout={{
          snapshot: tagSnapshot,
          projectId: loaded.project.manifest.projectId,
        }}
        live={liveTrend.host}
      />
    </div>
  {/if}
</div>
<CloseConfirm />

<!-- The windows open over the operator view, as in the Editor's operator view. -->
{#snippet overlays()}
  {#if project}
    <HistoryWorkspace
      open={historyOpen}
      preset={historyPreset}
      onrelease={() => (historyPreset = undefined)}
      {project}
      generation={0}
      service={historyService}
      controller={historyController}
      onclose={() => (historyOpen = false)}
      focusFallback={() => {
        const opener = historyOpener;
        historyOpener = null;
        return restoreFocus(opener, historyEntry);
      }}
    />
    <AlarmListWindow
      onstopbuzzer={alarms.stopBuzzer}
      allowScadaAck={canRequestScadaAck(authSession.view)}
      ackGeneration={scadaAckGeneration(authSession.view)}
      open={alarmListOpen}
      {locale}
      originalLocale={project.localization?.defaultLocale}
      snapshot={alarms.snapshot}
      feed={alarmFeed}
      snapshotCurrent={alarms.snapshotCurrent}
      viewer={viewerKey(authSession.view)}
      readError={alarms.readError}
      historyTail={alarms.historyTail}
      synced={alarms.synced}
      missed={alarms.missed}
      ondismissmissed={alarms.dismissMissed}
      projectId={project.manifest.projectId}
      projectRevision={project.manifest.projectRevision}
      alarms={project.alarms}
      onclose={() => (alarmListOpen = false)}
      onrefresh={alarms.refresh}
      onopensettings={openAlarmSettings}
      {gate}
      {sharedProvisional}
      focusFallback={() => {
        const opener = alarmListOpener;
        alarmListOpener = null;
        return restoreFocus(opener, alarmEntry);
      }}
    />
    <OperationHistoryWindow
      open={operationHistoryOpen}
      host={operationHistory}
      tagHost={tagoutHost}
      {project}
      onclose={() => (operationHistoryOpen = false)}
      focusFallback={() => {
        const opener = operationHistoryOpener;
        operationHistoryOpener = null;
        return restoreFocus(opener, operationHistoryEntry);
      }}
    />
    {#if loaded?.status === "opened"}
      <TagListWindow
        open={tagListOpen}
        host={tagoutHost}
        snapshot={tagSnapshot}
        {project}
        projectDigest={loaded.projectDigest}
        refresh={refreshTags}
        onclose={() => (tagListOpen = false)}
        focusFallback={() => {
          const opener = tagListOpener;
          tagListOpener = null;
          return restoreFocus(opener, tagListEntry);
        }}
      />
    {/if}
    <OperationSettingsWindow
      open={writeSettingsOpen}
      host={operationSettings}
      server={serverView}
      onclose={() => (writeSettingsOpen = false)}
      onchanged={writeChanged}
      focusFallback={() => {
        const opener = writeSettingsOpener;
        writeSettingsOpener = null;
        return restoreFocus(opener, writeEntry);
      }}
    />
    <AlarmSettingsWindow
      open={alarmSettingsOpen}
      {locale}
      feed={alarmFeed}
      snapshot={alarms.snapshot}
      soundImport={false}
      onclose={() => (alarmSettingsOpen = false)}
      onrefresh={alarms.refresh}
      focusFallback={() => {
        const opener = alarmSettingsOpener;
        alarmSettingsOpener = null;
        return restoreFocus(opener, alarmEntry);
      }}
    />
  {/if}
{/snippet}

<style>
  .runtime-shell {
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--banto-bg);
    color: var(--banto-text);
  }
  .runtime-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    min-height: 40px;
    padding: 4px 12px;
    border-bottom: 1px solid var(--banto-border);
    background: var(--banto-surface);
    font-size: 12px;
  }
  .runtime-name {
    font-size: 13px;
  }
  .runtime-alarm-notice,
  .runtime-message {
    color: var(--banto-danger, #b42318);
    font-weight: 600;
  }
  .runtime-hub-text,
  .runtime-stream {
    color: var(--banto-text-muted);
  }
  .runtime-entry {
    display: inline-flex;
    align-items: center;
    cursor: pointer;
  }
  .runtime-auth {
    margin-left: auto;
  }
  .runtime-bar button,
  .runtime-notice button {
    padding: 3px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  .runtime-notice {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    background: var(--banto-warning-bg, #fff4ce);
    color: #3b2f00;
    font-size: 13px;
  }
  .runtime-stage {
    position: relative;
    flex: 1;
    min-height: 0;
  }
  .runtime-failure {
    margin: auto;
    padding: 24px;
    text-align: center;
  }
  .runtime-failure dl {
    display: grid;
    grid-template-columns: auto auto;
    gap: 4px 12px;
    justify-content: center;
    text-align: left;
  }
  .runtime-failure dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
</style>
