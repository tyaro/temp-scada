<script lang="ts">
  import type { Snippet } from "svelte";

  /** 警報・履歴の表の枠（見出しを残して縦にスクロールする）。 */
  let {
    label,
    children,
    fill = false,
    scroller = $bindable(),
    onscroll,
  }: {
    label: string;
    children: Snippet;
    /** 親の高さいっぱいに出し、文字の大きさは親に従う（画面の部品）。 */
    fill?: boolean;
    scroller?: HTMLDivElement;
    onscroll?: () => void;
  } = $props();
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex (キーボードでもスクロールできるように) -->
<div
  class="table-wrap"
  class:fill
  bind:this={scroller}
  {onscroll}
  role={fill ? "group" : undefined}
  aria-label={fill ? label : undefined}
  tabindex={fill ? 0 : undefined}
>
  <table aria-label={label}>{@render children()}</table>
</div>

<style>
  .table-wrap {
    max-height: 55vh;
    overflow: auto;
  }
  .fill {
    height: 100%;
    max-height: none;
  }
  .fill:focus-visible {
    outline: 2px solid var(--banto-primary);
    outline-offset: -2px;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.85rem;
  }
  .fill table {
    font-size: inherit;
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
