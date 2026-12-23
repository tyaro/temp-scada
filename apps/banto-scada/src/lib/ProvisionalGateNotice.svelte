<script lang="ts">
  import type { DisplayLocale } from "./localization.svelte";
  import * as m from "./paraglide/messages.js";
  import { gateRecheckText } from "./provisional-gate";
  import type { ProvisionalGateState } from "./provisional-gate-state.svelte";

  /**
   * 暫定 Engine の切替の保留・警報サーバーの判定の知らせと「確かめ直す」（#480 P6b-5b、
   * 警報サーバー接続の設計 §5.1・§7）。一覧の窓と server の設定の「警報の元」に出す。
   * 何も知らせることが無く、確かめ直しの答えも無ければ何も描かない。共有の端末の
   * 届いた扱い（P6b-5c）は確かめ直せないので、文だけ出す。
   */
  let {
    gate,
    locale = "ja",
  }: { gate: ProvisionalGateState; locale?: DisplayLocale } = $props();
  const view = $derived(gate.viewIn(locale));
  const recheck = $derived(gate.recheck);
  const answer = $derived(
    recheck.answer ? gateRecheckText(recheck.answer, locale) : null,
  );
</script>

{#if view || answer}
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
          data-provisional-gate-recheck
          >{m.alarm_gate_recheck({}, { locale })}</button
        >
        {#if answer}<span
            class:failed={!!recheck.answer && "error" in recheck.answer}
            data-provisional-gate-answer>{answer}</span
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
