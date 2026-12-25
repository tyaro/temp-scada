<script lang="ts">
  import type { Snippet } from "svelte";

  /** 警報・履歴の表の枠（見出しを残して縦にスクロールする）。 */
  let { label, children }: { label: string; children: Snippet } = $props();
</script>

<div class="table-wrap">
  <table aria-label={label}>{@render children()}</table>
</div>

<style>
  .table-wrap {
    max-height: 55vh;
    overflow: auto;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  /* `:where` で弱くし、中の表が列ごとに上書きできるようにする。 */
  table :global(:where(th, td)) {
    border-bottom: 1px solid var(--banto-border);
    padding: 0.3rem 0.4rem;
    text-align: left;
    white-space: nowrap;
  }
  table :global(:where(thead th)) {
    position: sticky;
    top: 0;
    background: var(--banto-surface);
  }
</style>
