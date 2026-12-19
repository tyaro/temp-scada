<script lang="ts">
  import { onMount } from "svelte";
  import { StatusBadge } from "@banto/ui";
  import AutomationWindow from "./AutomationWindow.svelte";
  import {
    automationBadge,
    nextSnapshot,
    type AutomationHost,
    type AutomationSnapshot,
  } from "./automations";

  /**
   * 上端の自動の処理の表示と、押すと開く一覧の窓（server-automation 設計 §5 の
   * A3-2）。server の端末だけに出す。立ったままの要求はタグの値で決まり、変化の
   * 知らせが無いので、数秒ごとに読み直す。
   */
  let {
    host,
    allowed,
  }: {
    host: AutomationHost;
    /** 処理を止める・再開してよい人か。決めるのは host。 */
    allowed: boolean;
  } = $props();

  const POLL_MS = 3000;

  let snapshot = $state.raw<AutomationSnapshot>({ kind: "loading" });
  let open = $state(false);
  let entry = $state<HTMLButtonElement>();
  const badge = $derived(automationBadge(snapshot));

  let generation = 0;
  let reading = false;
  let gone = false;
  async function refresh() {
    const mine = ++generation;
    reading = true;
    let answer: Parameters<typeof nextSnapshot>[1];
    try {
      answer = { status: await host.status() };
    } catch (error) {
      answer = { error };
    }
    // 後から始めた読みがあれば、その答えを待つ（操作の前の答えを出さない）。
    if (gone || mine !== generation) return;
    reading = false;
    snapshot = nextSnapshot(snapshot, answer);
  }

  onMount(() => {
    void refresh();
    const timer = setInterval(() => {
      // 共有の端末かは起動ごとに決まるので、もう聞かない。
      if (!reading && snapshot.kind !== "absent") void refresh();
    }, POLL_MS);
    return () => {
      gone = true;
      clearInterval(timer);
    };
  });
</script>

{#if badge}
  <button
    type="button"
    class="automation-entry"
    bind:this={entry}
    onclick={() => (open = true)}
    title={badge.title}
    data-automation-entry
    ><StatusBadge variant={badge.variant} label={badge.label} /></button
  >
{/if}
<AutomationWindow
  {open}
  {host}
  {snapshot}
  {allowed}
  {refresh}
  onclose={() => (open = false)}
  focusFallback={() => entry}
/>

<style>
  .automation-entry {
    display: inline-flex;
    align-items: center;
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
  }
  .automation-entry:focus-visible {
    outline: none;
    box-shadow: var(--banto-focus-ring);
    border-radius: 4px;
  }
</style>
