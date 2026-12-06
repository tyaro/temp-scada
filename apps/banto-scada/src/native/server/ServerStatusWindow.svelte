<script lang="ts">
  import { untrack } from "svelte";
  import { Modal } from "@banto/ui";
  import {
    draftOf,
    modeText,
    phaseText,
    serverReasonText,
    settingErrorText,
    settingFromDraft,
    uptimeText,
    type ConnectionDraft,
    type ServerSettingsHost,
    type TerminalServerStatus,
  } from "./server-status";

  /**
   * server の状態の窓（scada-server core 設計 §3 の 12、S9b-2b）。今の状態は読むだけ。
   * Editor では `settings` を渡し、接続の設定（§3 の 4）を変えられる。保存は次の起動から
   * 効き、実行中の端末は切り替えない。登録した端末・接続中の端末は S9b-3 で足す。
   */
  let {
    open,
    status,
    statusError,
    settings,
    onclose,
    onrefresh,
    focusFallback,
  }: {
    open: boolean;
    status: TerminalServerStatus | null;
    /** `server_status` の IPC が失敗したときの文。 */
    statusError: string | null;
    settings?: ServerSettingsHost;
    onclose: () => void;
    onrefresh: () => void;
    focusFallback?: () => HTMLElement | null | undefined;
  } = $props();

  let draft = $state<ConnectionDraft>({
    mode: "local",
    url: "",
    serviceId: "",
  });
  let loadIssue = $state<string | null>(null);
  let saveIssue = $state<string | null>(null);
  let saved = $state(false);
  let busy = $state(false);
  let generation = 0;

  const reason = $derived(status ? serverReasonText(status) : null);
  const server = $derived(status?.server);

  // 開くたびに状態と保存した設定を読み直す。
  $effect(() => {
    if (!open) {
      generation += 1;
      return;
    }
    untrack(() => {
      onrefresh();
      void loadSetting();
    });
  });

  async function loadSetting() {
    if (!settings) return;
    const mine = ++generation;
    saved = false;
    saveIssue = null;
    try {
      const view = await settings.get();
      if (mine !== generation) return;
      draft = draftOf(view);
      loadIssue = view.error ? settingErrorText(view.error) : null;
    } catch (error) {
      if (mine !== generation) return;
      loadIssue = settingErrorText(error);
    }
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    if (!settings || busy) return;
    saved = false;
    const built = settingFromDraft(draft);
    if ("issue" in built) {
      saveIssue = built.issue;
      return;
    }
    busy = true;
    saveIssue = null;
    try {
      await settings.set(built.setting);
      saved = true;
      loadIssue = null;
    } catch (error) {
      saveIssue = settingErrorText(error);
    } finally {
      busy = false;
    }
  }
</script>

<Modal {open} title="server の状態" width="560px" {onclose} {focusFallback}>
  <div class="server-status" data-server-status-window>
    {#if statusError}
      <p class="notice" role="alert">{statusError}</p>
    {/if}
    {#if status}
      <dl>
        <dt>起動のモード</dt>
        <dd data-server-mode>{modeText(status.mode)}</dd>
        {#if status.target}
          <dt>接続先</dt>
          <dd data-server-target>{status.target.url}</dd>
          <dt>接続先の serviceId</dt>
          <dd class="id">{status.target.serviceId}</dd>
        {/if}
        {#if server}
          <dt>serviceId</dt>
          <dd class="id" data-server-service-id>{server.serviceId}</dd>
          <dt>instanceId</dt>
          <dd class="id" data-server-instance-id>{server.instanceId}</dd>
          <dt>版</dt>
          <dd>{server.version}</dd>
          <dt>起動からの経過</dt>
          <dd>{uptimeText(server.uptimeMs)}</dd>
          <dt>フェーズ</dt>
          <dd>{phaseText(server.phase)}</dd>
          <dt>待ち受け</dt>
          <dd data-server-listen>
            {server.listen.length
              ? server.listen.join("、")
              : "なし（この端末の中だけ）"}
          </dd>
        {/if}
      </dl>
      {#if reason}
        <p class="notice" role="status" data-server-reason>{reason}</p>
        {#if status.message}<p class="detail">{status.message}</p>{/if}
      {/if}
    {/if}
    <div class="actions">
      <button type="button" onclick={onrefresh} data-server-refresh
        >状態を読み直す</button
      >
    </div>

    {#if settings}
      <form class="setting" onsubmit={save} data-server-setting>
        <h3>接続の設定（次の起動から）</h3>
        {#if loadIssue}<p class="notice" role="alert" data-server-setting-issue>
            {loadIssue}
          </p>{/if}
        <fieldset>
          <legend>server</legend>
          <label
            ><input
              type="radio"
              name="server-mode"
              value="local"
              bind:group={draft.mode}
              data-server-mode-local
            />{modeText("local")}</label
          >
          <label
            ><input
              type="radio"
              name="server-mode"
              value="shared"
              bind:group={draft.mode}
              data-server-mode-shared
            />{modeText("shared")}</label
          >
        </fieldset>
        {#if draft.mode === "shared"}
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">接続先の URL</span><input
              class="banto-field-control"
              type="text"
              spellcheck="false"
              placeholder="https://scada-a.local:8740"
              bind:value={draft.url}
              data-server-url
            /></label
          >
          <label class="banto-field banto-field--stacked"
            ><span class="banto-field-label">接続先の serviceId</span><input
              class="banto-field-control id"
              type="text"
              spellcheck="false"
              bind:value={draft.serviceId}
              data-server-service-id-input
            /></label
          >
          <p class="detail">
            共有の端末は server
            を自分では起動しません。接続先が動いていないときは「未接続」になり、書込みはできなくなります。
          </p>
        {/if}
        {#if saveIssue}<p class="notice" role="alert" data-server-save-issue>
            {saveIssue}
          </p>{/if}
        {#if saved}<p role="status" data-server-saved>
            保存しました。次の起動から使います（今の端末は切り替えません）。
          </p>{/if}
        <div class="actions">
          <button type="submit" disabled={busy} data-server-save>保存</button>
        </div>
      </form>
    {/if}
  </div>
</Modal>

<style>
  .server-status {
    display: grid;
    gap: 0.75rem;
    color: var(--banto-text);
  }
  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 0.3rem 0.75rem;
    margin: 0;
    font-size: 0.9rem;
  }
  dt {
    color: var(--banto-text-muted);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .id {
    font-family: var(--banto-font-mono, monospace);
  }
  .notice {
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .detail {
    margin: 0;
    color: var(--banto-text-muted);
    font-size: 0.85rem;
    overflow-wrap: anywhere;
  }
  .actions {
    display: flex;
    gap: 0.5rem;
  }
  .setting {
    display: grid;
    gap: 0.5rem;
    padding-top: 0.75rem;
    border-top: 1px solid var(--banto-border);
  }
  .setting h3 {
    margin: 0;
    font-size: 0.95rem;
  }
  fieldset {
    display: grid;
    gap: 0.25rem;
    margin: 0;
    padding: 0.4rem 0.6rem;
    border: 1px solid var(--banto-border);
  }
  fieldset label {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
  }
</style>
