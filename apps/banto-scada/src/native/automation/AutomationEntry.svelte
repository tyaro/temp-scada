<script lang="ts">
  import { onMount } from "svelte";
  import { StatusBadge } from "@banto/ui";
  import type { DisplayLocale } from "../../lib/localization.svelte";
  import AutomationWindow from "./AutomationWindow.svelte";
  import {
    automationBadge,
    createReader,
    nextSnapshot,
    type AutomationHost,
    type AutomationSnapshot,
    type AutomationStatus,
  } from "./automations";

  /**
   * 上端の自動の処理の表示と、押すと開く一覧の窓（server-automation 設計 §5 の
   * A3-2）。server の端末だけに出す。立ったままの要求はタグの値で決まり、変化の
   * 知らせが無いので、数秒ごとに読み直す。答えが期限までに無ければ、前の状態を
   * 今のものとして出さない。
   */
  let {
    host,
    allowed,
    locale = "ja",
  }: {
    host: AutomationHost;
    /** 処理を止める・再開してよい人か。決めるのは host。 */
    allowed: boolean;
    /** 上端の表示の言語（Runtime が渡す）。窓の中は日本語。 */
    locale?: DisplayLocale;
  } = $props();

  const POLL_MS = 3000;

  let snapshot = $state.raw<AutomationSnapshot>({ kind: "loading" });
  let open = $state(false);
  let entry = $state<HTMLButtonElement>();
  const badge = $derived(automationBadge(snapshot, locale));

  // 操作の後に読み直すと、操作の前に始めた読みの答えは採らない。
  const reader = createReader<AutomationStatus>(
    () => host.status(),
    (answer) => (snapshot = nextSnapshot(snapshot, answer)),
  );

  onMount(() => {
    reader.ask();
    const timer = setInterval(() => {
      // 共有の端末かは起動ごとに決まるので、もう聞かない。
      if (!reader.waiting() && snapshot.kind !== "absent") reader.ask();
    }, POLL_MS);
    return () => {
      reader.cancel();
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
    lang={locale}
    data-automation-entry
    ><StatusBadge variant={badge.variant} label={badge.label} /></button
  >
{/if}
<!-- The window is Japanese only, whatever the bar around it says. -->
<div class="window" lang="ja">
  <AutomationWindow
    {open}
    {host}
    {snapshot}
    {allowed}
    refresh={reader.ask}
    onclose={() => (open = false)}
    focusFallback={() => entry}
  />
</div>

<style>
  .window {
    display: contents;
  }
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
