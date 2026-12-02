<script lang="ts">
  import { untrack } from "svelte";
  import type { TrendDefinition } from "./trend-definitions";
  import type { LiveTrendHost } from "./history/live-trend-state.svelte";
  import { livePlacementKey } from "./history/live-demand";
  import LiveTrendChart from "./history/LiveTrendChart.svelte";
  let {
    width,
    height,
    definition,
    onopen,
    live,
    path,
  }: {
    width: number;
    height: number;
    definition?: TrendDefinition;
    onopen?: () => void;
    /** The always-on trend (#359 L4c): only where it runs (Runtime's main screen). */
    live?: LiveTrendHost;
    /** The placement's expanded path (screen and object), with `live`. */
    path?: string;
  } = $props();

  const definitionId = $derived(definition?.id);
  const key = $derived(
    live && path !== undefined && definitionId !== undefined
      ? livePlacementKey(path, definitionId)
      : undefined,
  );
  // Mount / unmount (and a change of definition) show and hide the placement;
  // a new width is a new `show` of the same key.
  $effect(() => {
    const k = key;
    const host = live;
    const id = definitionId;
    if (!k || !host || !id) return;
    untrack(() => host.show({ key: k, definitionId: id, widthPx: width }));
    return () => host.hide(k);
  });
  $effect(() => {
    const widthPx = width;
    untrack(() => {
      if (key && live && definitionId)
        live.show({ key, definitionId, widthPx });
    });
  });
  const view = $derived(key ? live?.views[key] : undefined);
  const reason = $derived(
    view?.status === "issue" || view?.status === "waiting"
      ? view.reason
      : undefined,
  );
</script>

<svg
  {width}
  {height}
  overflow="hidden"
  data-trend-card={definition?.id}
  data-live-trend-key={key}
>
  <title>{definition?.name ?? "トレンド"} · 履歴トレンド</title>
  {#if view?.status === "running"}
    <foreignObject x="0" y="0" {width} {height}>
      <LiveTrendChart
        {view}
        name={definition?.name ?? "トレンド"}
        {width}
        {height}
      />
    </foreignObject>
  {:else}
    <rect
      x="1"
      y="1"
      width={Math.max(0, width - 2)}
      height={Math.max(0, height - 2)}
      rx="6"
      fill="var(--banto-surface, #f9fdff)"
      stroke="var(--banto-border, #c6e1e9)"
    />
    <text
      x="14"
      y="30"
      fill="var(--banto-text, #172846)"
      font-size="16"
      data-trend-name>{definition?.name ?? "トレンド"}</text
    >
    <text x="14" y="58" fill="var(--banto-text-muted, #5a7290)" font-size="12"
      >{definition?.pens.length ?? 0}系列 · {definition?.mode ?? ""}</text
    >
    <text x="14" y="86" fill="var(--banto-text-muted, #5a7290)" font-size="12"
      >{onopen ? "履歴を開く（終了時刻を指定）" : "履歴トレンド"}</text
    >
    {#if reason}<text
        x="14"
        y="110"
        fill="var(--banto-text-muted, #5a7290)"
        font-size="12"
        data-live-trend-reason={view?.status}>{reason}</text
      >{/if}
  {/if}
  {#if onopen}
    <g
      role="button"
      tabindex="0"
      aria-label={`${definition?.name ?? "トレンド"}の履歴を開く`}
      pointer-events="all"
      onclick={(event) => {
        event.stopPropagation();
        onopen?.();
      }}
      onkeydown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          event.stopPropagation();
          onopen?.();
        }
      }}
    >
      <rect
        class="hit"
        width={Math.max(0, width)}
        height={Math.max(0, height)}
        rx="6"
        fill="transparent"
      />
    </g>
  {/if}
</svg>

<style>
  [role="button"] {
    cursor: pointer;
  }
  [role="button"]:focus-visible .hit {
    stroke: var(--banto-primary);
    stroke-width: 3px;
  }
</style>
