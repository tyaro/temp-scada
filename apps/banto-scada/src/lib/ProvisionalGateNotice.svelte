<script lang="ts">
  import type { ProvisionalGateState } from "./provisional-gate-state.svelte";

  /**
   * 暫定 Engine の切替の保留・警報サーバーの判定の知らせと「確かめ直す」（#480 P6b-5b、
   * 警報サーバー接続の設計 §5.1・§7）。一覧の窓と server の設定の「警報の元」に出す。
   * 何も知らせることが無く、確かめ直しの答えも無ければ何も描かない。共有の端末の
   * 届いた扱い（P6b-5c）は確かめ直せないので、文だけ出す。
   */
  let { gate }: { gate: ProvisionalGateState } = $props();
  const view = $derived(gate.view);
  const recheck = $derived(gate.recheck);
</script>

{#if view || recheck.text}
  <div class="gate" role="status" data-provisional-gate={view?.kind ?? "none"}>
    {#if view}
      <strong data-provisional-gate-heading>{view.heading}</strong>
      {#if view.detail}<span data-provisional-gate-detail>{view.detail}</span
        >{/if}
    {/if}
    {#if gate.canRecheck}<div class="row">
        <button
          type="button"
          disabled={recheck.busy}
          aria-busy={recheck.busy}
          onclick={() => void gate.run()}
          data-provisional-gate-recheck>確かめ直す</button
        >
        {#if recheck.text}<span
            class:failed={recheck.failed}
            data-provisional-gate-answer>{recheck.text}</span
          >{/if}
      </div>{/if}
  </div>
{/if}

<style>
  .gate {
    display: grid;
    gap: 0.25rem;
    margin: 0;
    padding: 0.4rem 0.6rem;
    border-left: 3px solid var(--banto-warning, #d97706);
    background: var(--banto-surface);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
  }
  .failed {
    color: var(--banto-danger, #b91c1c);
  }
</style>
