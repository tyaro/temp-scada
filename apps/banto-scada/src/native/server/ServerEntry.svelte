<script lang="ts">
  import { onMount } from "svelte";
  import { StatusBadge } from "@banto/ui";
  import ServerStatusWindow from "./ServerStatusWindow.svelte";
  import {
    serverBadge,
    type ServerHost,
    type ServerSettingsHost,
    type TerminalServerStatus,
  } from "./server-status";

  /**
   * 上端の server の状態（scada-server core 設計 §3 の 12、S9b-2b）と、押すと開く
   * 状態の窓。状態は起動時・窓を開いたとき・「状態を読み直す」で読む（host の状態は
   * 起動時に決まり、変わるのは停止だけなので周期では読まない）。
   */
  let {
    host,
    settings,
  }: {
    host: ServerHost;
    /** Editor だけが渡す（接続の設定の変更）。 */
    settings?: ServerSettingsHost;
  } = $props();

  let status = $state.raw<TerminalServerStatus | null>(null);
  let statusError = $state<string | null>(null);
  let open = $state(false);
  let entry = $state<HTMLButtonElement>();
  let opener: Element | null = null;
  let generation = 0;

  const badge = $derived(serverBadge(status, statusError !== null));

  async function refresh() {
    const mine = ++generation;
    try {
      const next = await host.status();
      if (mine !== generation) return;
      status = next;
      statusError = null;
    } catch (error) {
      if (mine !== generation) return;
      statusError = `server の状態を読めません（${typeof error === "string" ? error : String(error)}）。`;
    }
  }

  onMount(() => void refresh());

  function show() {
    if (open) return;
    opener = document.activeElement;
    open = true;
  }
</script>

<button
  type="button"
  class="server-entry"
  bind:this={entry}
  onclick={show}
  title={status?.state === "embedded"
    ? "この端末で server を動かしています。押すと状態の窓を開きます"
    : "押すと server の状態の窓を開きます"}
  data-server-entry
  data-server-state={statusError ? "unknown" : (status?.state ?? "loading")}
  ><StatusBadge variant={badge.variant} label={badge.label} /></button
>
<ServerStatusWindow
  {open}
  {status}
  {statusError}
  {settings}
  onclose={() => (open = false)}
  onrefresh={() => void refresh()}
  focusFallback={() => {
    const back = opener;
    opener = null;
    if (
      back instanceof HTMLElement &&
      back.isConnected &&
      !back.closest("[inert]") &&
      back.getClientRects().length
    )
      return back;
    return entry;
  }}
/>

<style>
  .server-entry {
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
  }
  .server-entry:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
    border-radius: 4px;
  }
</style>
