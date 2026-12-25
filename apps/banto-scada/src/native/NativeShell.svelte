<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { listen } from "@tauri-apps/api/event";
  import { createLiveTrendState } from "../lib/history/live-trend-state.svelte";
  import { editorLiveStart, type NativeListen } from "./live-trend";
  import App from "../App.svelte";
  import type { HistoryService } from "../lib/history/workspace-model";
  import { createNativeHistory, nativeHistorySource } from "./history";
  import { createNativeRecordingManagement } from "./recording-management";
  import type { RecordingManagementService } from "../lib/recording-management/service";
  import { createNativeRecordingOperations } from "./recording/operations";
  import type { AsyncOperationsClient } from "../lib/recording-async/coordinator";
  import type { Project } from "../lib/project";
  import { hubReadLost, nativeSources, readPhaseText } from "./sources";
  import { nativeProjectFiles } from "./project-file";
  import AuthControls from "./auth/AuthControls.svelte";
  import CloseConfirm from "./CloseConfirm.svelte";
  import { StatusBadge } from "@banto/ui";
  import type { NativeAuthClient } from "./auth/client";
  import {
    AuthSession,
    canChangeSettings,
    canRequestScadaAck,
    scadaAckGeneration,
    viewerKey,
  } from "./auth/session.svelte";
  import ServerEntry from "./server/ServerEntry.svelte";
  import HubApplySection from "./server/HubApplySection.svelte";
  import HubApplyConfirm from "./server/HubApplyConfirm.svelte";
  import {
    createHubApplyHost,
    hubChangeRefusedText,
    HUB_CHANGE_ADMIN_TEXT,
  } from "./server/hub-apply";
  import { HubApplyState } from "./server/hub-apply.svelte";
  import { watchRefusals } from "./server/settings-permission";
  import {
    createServerHost,
    createServerSettingsHost,
  } from "./server/server-status";

  let { authClient }: { authClient: NativeAuthClient } = $props();
  // The client is fixed for the life of the window.
  // svelte-ignore state_referenced_locally
  const authSession = new AuthSession(authClient);
  const projectFileService = nativeProjectFiles(invoke);
  /** The Editor's changes in no file, read when the window closes. */
  let unsaved = false;
  // host 1 of the scada-server (S9b-2b): Editor changes the connection setting.
  const serverHost = createServerHost(invoke, (event, handler) =>
    listen(event, () => handler()),
  );
  const serverSettings = createServerSettingsHost(
    watchRefusals(invoke, () => void authSession.refresh()),
    listen,
  );
  // PR-E2: the saved Hub is applied to operation only on request.
  const hubApply = new HubApplyState(createHubApplyHost(invoke));

  interface HubStatus {
    state: string;
    tagCount?: number;
    cause?: string;
  }

  const DEFAULT_ENDPOINT = "http://127.0.0.1:8722";
  let endpoint = $state(DEFAULT_ENDPOINT);
  let status = $state("未接続");
  let streamStatus = $state("");
  let connected = $state(false);
  let error = $state(false);
  /** 読んでいる間に Hub へ届かなくなった。値が読めるまで自動でつなぎ直す。 */
  let hubLost = $state(false);
  /** 今の状態の文。見出しの読み上げ・補足と、設定の中で同じものを使う。 */
  const statusText = $derived(
    connected && hubLost
      ? "Hub に届きません。自動でつなぎ直しています"
      : status,
  );
  /** Why the last change of the Hub was not made. */
  let hubRefusal = $state("");
  let tagCount = $state(0);
  let busy = $state(false);
  let sources = $state.raw<ReturnType<typeof nativeSources>>();
  // History reads the recording DB, not the Hub: it does not follow the Hub
  // connection (product-owner design §8-6).
  let historyService = $state.raw<HistoryService>();
  const nativeHistory = createNativeHistory(
    invoke,
    (service) => (historyService = service),
  );
  onDestroy(() => nativeHistory.dispose());
  // The always-on trend of the operator view (#359 L5b): App sets its context
  // only while the view is open; the start sends the Project it shows.
  const liveTrend = createLiveTrendState({
    invoke,
    listen: listen as NativeListen,
    source: nativeHistorySource(invoke),
    start: editorLiveStart,
    refreshContext: () => {
      if (currentProject) nativeHistory.refresh(currentProject);
    },
    hidden: () => document.hidden,
  });
  onDestroy(() => liveTrend.controller.dispose());
  // The recording management service follows the Project and the session:
  // inspection needs a session, the first setup an administrator (design §5).
  let recordingManagementService = $state.raw<RecordingManagementService>();
  // The asynchronous recording operations follow the installed recording
  // root (`recording_slot`), the session and the Project (design §7.2). The
  // synchronous operations service is never passed on the desktop.
  let recordingAsyncOperations = $state.raw<AsyncOperationsClient>();
  const nativeOperations = createNativeRecordingOperations(
    invoke,
    // The host emits a subscription's events to the webview that attached it.
    (event, handler) => getCurrentWebview().listen(event, handler),
    (client) => (recordingAsyncOperations = client),
  );
  onDestroy(() => nativeOperations.dispose());
  const nativeManagement = createNativeRecordingManagement(
    invoke,
    (service) => (recordingManagementService = service),
    (project) => nativeHistory.refresh(project),
    () => nativeOperations.refresh(),
  );
  onDestroy(() => nativeManagement.dispose());
  let currentProject = $state.raw<Project>();
  const access = $derived.by(() => {
    const view = authSession.view;
    const session = view.status === "ready" ? view.session : null;
    return {
      signedIn: !!session,
      admin: session?.role === "admin",
      sessionKey: JSON.stringify(
        session ? [session.identity.id, session.role, session.kind] : null,
      ),
    };
  });
  $effect(() => {
    if (currentProject) nativeManagement.update(currentProject, access);
  });
  $effect(() => {
    if (currentProject)
      nativeOperations.update(
        JSON.stringify([
          currentProject.manifest.projectId,
          currentProject.manifest.projectRevision,
        ]),
        access,
      );
  });
  // Others connect with the saved Hub only: monitoring needs no login.
  const settingsChangeable = $derived(canChangeSettings(authSession.view));
  // The field then names the Hub that 「接続」 uses, not an endpoint typed
  // before the session ended.
  $effect(() => {
    if (settingsChangeable) return;
    let current = true;
    void invoke<string | null>("hub_saved_endpoint").then(
      (saved) => {
        if (current) endpoint = saved || DEFAULT_ENDPOINT;
      },
      () => {},
    );
    return () => (current = false);
  });
  let hubDetails: HTMLDetailsElement;

  function closeHubOnOutsidePointer(event: PointerEvent) {
    // The application's confirmation sits outside the popover.
    if (hubApply.confirming) return;
    if (hubDetails?.open && !hubDetails.contains(event.target as Node))
      hubDetails.open = false;
  }

  function closeHubOnEscape(event: KeyboardEvent) {
    if (
      event.key !== "Escape" ||
      !hubDetails.open ||
      hubApply.confirming ||
      event.defaultPrevented
    )
      return;
    hubDetails.open = false;
    hubDetails.querySelector("summary")?.focus();
    event.stopPropagation();
  }

  async function connect(explicitReconnect = false) {
    if (busy) return;
    busy = true;
    const before = {
      sources,
      status,
      streamStatus,
      connected,
      error,
      hubLost,
    };
    // The operation is for what was pressed: the field may change when the
    // session does, and the permit ties the two commands to one Admin.
    const target = endpoint;
    let changePermit: string | null = null;
    // The try saves a record: no application while it runs (#521 Codex).
    hubApply.beginConnect();
    hubRefusal = "";
    if (explicitReconnect) {
      // The read goes on while the change is checked, and after it when the
      // change does not start (no Admin, nothing answers at the endpoint).
      try {
        changePermit = await invoke<string>("hub_change_check", {
          endpoint: target,
        });
      } catch (reason) {
        hubRefusal =
          hubChangeRefusedText(reason) ??
          "接続先を確かめられないため、Hub を変更していません。";
        if (reason !== "hub_no_answer") void authSession.refresh();
        busy = false;
        void hubApply.endConnect();
        return;
      }
      // What the read did meanwhile (its key may have expired).
      Object.assign(before, {
        sources,
        status,
        streamStatus,
        connected,
        error,
        hubLost,
      });
    }
    sources = undefined;
    streamStatus = "";
    connected = false;
    error = false;
    hubLost = false;
    await tick();
    try {
      const result = await invoke<HubStatus>("hub_connect", {
        endpoint: target,
        explicitReconnect,
        changePermit,
      });
      status =
        result.state === "connected"
          ? `Hub接続済み（タグ ${result.tagCount ?? 0} 件）`
          : `Hub接続: ${result.state}${result.cause ? ` / ${result.cause}` : ""}`;
      connected = result.state === "connected";
      error = !connected;
      tagCount = connected ? (result.tagCount ?? 0) : 0;
      if (connected)
        sources = nativeSources((phase, state) => {
          streamStatus = readPhaseText(phase, state);
          hubLost = hubReadLost(hubLost, state);
          if (phase === "unauthorized") {
            sources = undefined;
            connected = false;
            error = true;
            tagCount = 0;
            status = "Hubの読取認証が失効しました";
          }
        });
    } catch (reason) {
      const refused = explicitReconnect ? hubChangeRefusedText(reason) : null;
      if (refused) {
        // Nothing was changed and the host's connection is as it was: read
        // on with it, and show why (the session ended meanwhile).
        ({ sources, status, streamStatus, connected, error, hubLost } = before);
        hubRefusal = refused;
        void authSession.refresh();
      } else {
        status = "Hub接続に失敗しました";
        error = true;
      }
    } finally {
      busy = false;
      // The try saved the record; the server keeps the applied one.
      void hubApply.endConnect();
    }
  }

  async function disconnect() {
    if (busy) return;
    busy = true;
    hubRefusal = "";
    sources = undefined;
    streamStatus = "";
    connected = false;
    error = false;
    tagCount = 0;
    await tick();
    try {
      await invoke("hub_disconnect");
      status = "切断しました";
    } catch {
      status = "切断処理に失敗しました";
      error = true;
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    document.addEventListener("pointerdown", closeHubOnOutsidePointer);
    document.addEventListener("keydown", closeHubOnEscape);
    void (async () => {
      busy = true;
      try {
        endpoint =
          (await invoke<string | null>("hub_saved_endpoint")) || endpoint;
      } catch {
        status = "保存済み接続先を読み取れません";
        error = true;
        return;
      } finally {
        busy = false;
      }
      await connect();
    })();
    return () => {
      document.removeEventListener("pointerdown", closeHubOnOutsidePointer);
      document.removeEventListener("keydown", closeHubOnEscape);
    };
  });
</script>

{#snippet hubBadge()}
  <span data-hub-status title={statusText}
    ><StatusBadge
      variant={busy
        ? "neutral"
        : connected
          ? hubLost
            ? "warning"
            : "success"
          : error
            ? "danger"
            : "warning"}
      label={busy
        ? "Hub 処理中"
        : connected
          ? hubLost
            ? "Hub 再接続中"
            : `Hub 接続中（${tagCount} 件）`
          : error
            ? "Hub 要確認"
            : "Hub 未接続"}
    /></span
  >
{/snippet}
{#snippet hubControls()}
  <div class="native-controls">
    <AuthControls session={authSession} />
    <details
      class="hub-connection"
      bind:this={hubDetails}
      ontoggle={() => {
        if (hubDetails.open) void hubApply.refresh();
      }}
    >
      <summary
        aria-label={`Hub: ${statusText}。接続設定を開く`}
        title={statusText}
      >
        <span
          class="hub-dot"
          class:connected={connected && !hubLost}
          class:error
        ></span>
        <span>Hub</span>
        <span class="hub-summary-state"
          >{busy
            ? "処理中"
            : connected
              ? hubLost
                ? "再接続中"
                : `${tagCount} 件`
              : error
                ? "要確認"
                : "未接続"}</span
        >
      </summary>
      <div class="hub-popover">
        <label class="banto-field banto-field--stacked hub-endpoint">
          <span class="banto-field-label">Hub 接続先</span>
          <input
            class="banto-field-control"
            id="hub-endpoint"
            bind:value={endpoint}
            disabled={busy || !settingsChangeable}
          />
        </label>
        <p id="hub-key-access">
          {#if settingsChangeable}
            この操作で Hub
            キーを新規発行・再発行する場合、新しいキーは公開済みの書込可能なタグにも使用できます。
          {:else}
            {HUB_CHANGE_ADMIN_TEXT}
          {/if}
        </p>
        <div class="hub-actions">
          <button
            aria-describedby="hub-key-access"
            disabled={busy}
            onclick={() => void connect(settingsChangeable)}>接続</button
          >
          <button disabled={busy} onclick={() => void disconnect()}>切断</button
          >
        </div>
        <p role="status">{statusText}</p>
        {#if hubRefusal}<p role="alert">{hubRefusal}</p>{/if}
        {#if streamStatus}<p role="status">読取: {streamStatus}</p>{/if}
        <HubApplySection apply={hubApply} allowed={settingsChangeable} />
      </div>
    </details>
    <ServerEntry
      host={serverHost}
      settings={serverSettings}
      allowed={settingsChangeable}
    />
  </div>
{/snippet}
<App
  allowScadaAck={canRequestScadaAck(authSession.view)}
  ackGeneration={scadaAckGeneration(authSession.view)}
  viewerKey={viewerKey(authSession.view)}
  readSource={sources?.readSource}
  catalogSource={sources?.catalogSource}
  {historyService}
  {recordingManagementService}
  {recordingAsyncOperations}
  onprojectchange={(project) => {
    nativeHistory.update(project);
    currentProject = project;
  }}
  onunsavedchange={(next) => (unsaved = next)}
  {projectFileService}
  {liveTrend}
  headerExtension={hubControls}
  connectionStatus={hubBadge}
/>
<CloseConfirm unsaved={() => unsaved} />
<HubApplyConfirm apply={hubApply} />

<style>
  .native-controls {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .hub-connection {
    position: relative;
    z-index: calc(var(--banto-z-header, 100) + 1);
    font-size: 12px;
  }
  .hub-connection summary {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: 28px;
    padding: 3px 7px;
    list-style: none;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    color: var(--banto-text);
    cursor: pointer;
    white-space: nowrap;
  }
  .hub-connection summary::-webkit-details-marker {
    display: none;
  }
  .hub-connection summary:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
  }
  .hub-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--banto-text-muted);
  }
  .hub-dot.connected {
    background: var(--banto-primary);
  }
  .hub-dot.error {
    background: var(--banto-danger, #b42318);
  }
  .hub-summary-state {
    color: var(--banto-text-muted);
  }
  .hub-popover {
    position: absolute;
    top: calc(100% + 5px);
    left: 0;
    width: min(340px, calc(100vw - 24px));
    padding: 12px;
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    background: var(--banto-surface);
    color: var(--banto-text);
    box-shadow: 0 10px 28px #0004;
  }
  .hub-endpoint {
    width: 100%;
  }
  .hub-actions {
    display: flex;
    gap: 6px;
    margin-top: 10px;
  }
  .hub-actions button {
    padding: 4px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  .hub-popover p {
    margin: 8px 0 0;
    overflow-wrap: anywhere;
  }
</style>
