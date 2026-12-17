<script lang="ts">
  import {
    hubApplyDiffText,
    hubApplyNeeded,
    writeKeyMissing,
    WRITE_KEY_MISSING_TEXT,
  } from "./hub-apply";
  import type { HubApplyState } from "./hub-apply.svelte";

  let {
    apply,
    allowed,
  }: {
    apply: HubApplyState;
    /** 管理者か（断るのは host。ここは釦を押せるかだけ）。 */
    allowed: boolean;
  } = $props();
  const view = $derived(apply.view);
  const needed = $derived(hubApplyNeeded(view));
</script>

{#if view}
  <section class="hub-apply" data-hub-apply aria-label="運用への適用">
    {#if needed}
      <p class="hub-apply-diff" data-hub-apply-diff>
        {hubApplyDiffText(view)}
      </p>
      {#if writeKeyMissing(view)}
        <p class="hub-apply-warning" data-hub-apply-warning>
          {WRITE_KEY_MISSING_TEXT}
        </p>
      {/if}
      <button
        type="button"
        disabled={!allowed || apply.busy || apply.connecting}
        onclick={() => apply.ask()}>運用に適用</button
      >
    {:else if view.appliedEndpoint}
      <p class="hub-apply-same" data-hub-apply-same>
        運用に適用済み: {view.appliedEndpoint}
      </p>
    {/if}
    {#if apply.busy}<p role="status">運用に適用しています…</p>{/if}
    {#if apply.result}
      <p
        role="status"
        class:hub-apply-failed={!apply.result.ok}
        data-hub-apply-result
      >
        {apply.result.text}
      </p>
    {/if}
  </section>
{/if}

<style>
  .hub-apply {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    margin-top: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--banto-border);
  }
  .hub-apply p {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .hub-apply button {
    padding: 4px 10px;
    border: 1px solid var(--banto-border);
    border-radius: 4px;
    background: var(--banto-bg);
    color: var(--banto-text);
    font: inherit;
  }
  .hub-apply-same {
    color: var(--banto-text-muted);
  }
  .hub-apply-warning,
  .hub-apply-failed {
    color: var(--banto-danger);
  }
</style>
