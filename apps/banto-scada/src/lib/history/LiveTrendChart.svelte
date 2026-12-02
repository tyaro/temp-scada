<script lang="ts">
  import { onMount } from "svelte";
  import {
    TrendChart,
    type TrendPen as ChartPen,
  } from "@banto-industrial/trend";
  import type { LiveTrendView } from "./live-trend-controller";
  import { nearestColorSlots } from "./trend-adapter";
  import { chartPalette, watchChartPalette } from "./chart-palette.svelte";

  /**
   * The always-on trend of one placement (historian-live-trend §3.5, #359
   * L4c): the controller's `hybridData` output on the shared TrendChart, with
   * the reasons a pen draws history only. Display only — the placement's
   * click (open the history) lies over it, so the chart takes no input.
   */
  let {
    view,
    name,
    width,
    height,
  }: {
    view: LiveTrendView;
    name: string;
    width: number;
    height: number;
  } = $props();

  const HEADER = 22;

  onMount(watchChartPalette);
  const palette = $derived(chartPalette());

  const chartPens = $derived.by((): ChartPen[] => {
    const slots = nearestColorSlots(
      view.pens.map((pen) => pen.color),
      palette,
    );
    return view.pens.map((pen, index) => {
      const parts = view.pens.filter((p) => p.seriesId === pen.seriesId);
      const part = parts.length > 1 ? parts.indexOf(pen) + 1 : 0;
      return {
        id: pen.id,
        label: part
          ? `${pen.label}（${part}/${parts.length}・${pen.unit ?? "単位なし"}）`
          : pen.label,
        colorSlot: slots[index],
        unit: pen.unit,
        ...(index === 1 ? { axis: "right" as const } : {}),
        // bool は 0／1 の段線（hybridData の出力は段に割ってある）。
        ...(pen.bool ? { bit: true, yMin: 0, yMax: 1 } : {}),
      };
    });
  });

  const range = $derived(
    view.data?.range ?? {
      startMs: Date.now() - view.windowMs,
      endMs: Date.now(),
    },
  );

  /** Notes in the order of the header line (each one short). */
  const notes = $derived.by(() => {
    const out: { key: string; kind: string; text: string }[] = [];
    if (view.liveError)
      out.push({
        key: "liveError",
        kind: "liveError",
        text: `ライブを開始できません（${view.liveError}）。履歴だけ描きます`,
      });
    if (view.historyError)
      out.push({
        key: "historyError",
        kind: "historyError",
        text: `履歴を取得できません（${view.historyError}）`,
      });
    const seen = new Set<string>();
    for (const pen of view.pens) {
      if (seen.has(pen.seriesId)) continue;
      seen.add(pen.seriesId);
      if (pen.liveReason === "recorderStopped")
        out.push({
          // One note per series: the key carries the series.
          key: `recorderStopped:${pen.seriesId}`,
          kind: "recorderStopped",
          text: `${pen.label}: 記録が止まっています（履歴のみ）`,
        });
      else if (pen.liveReason === "liveLimited")
        out.push({
          // One note per series: the key carries the series.
          key: `liveLimited:${pen.seriesId}`,
          kind: "liveLimited",
          text: `${pen.label}: 同時に流せる系列の上限を超えています（履歴のみ）`,
        });
      if (pen.longPeriod)
        out.push({
          // One note per series: the key carries the series.
          key: `longPeriod:${pen.seriesId}`,
          kind: "longPeriod",
          text: `${pen.label}: 記録周期が窓より長い`,
        });
    }
    if (view.mode === "raw")
      out.push({
        key: "raw",
        kind: "raw",
        text: "raw の定義も区間の最小・最大で描きます",
      });
    if (!view.data)
      out.push({
        key: "loading",
        kind: "loading",
        text: "履歴とライブを待っています",
      });
    return out;
  });
</script>

<div
  class="live-trend"
  style:width="{width}px"
  style:height="{height}px"
  data-live-trend-status={view.status}
  data-live-trend-pens={view.pens.length}
  inert
>
  <div class="head" title={notes.map((note) => note.text).join("\n")}>
    <strong>{name}</strong>
    {#each notes as note (note.key)}<span data-live-note={note.kind}
        >{note.text}</span
      >{/each}
  </div>
  {#if chartPens.length}
    <TrendChart
      {range}
      pens={chartPens}
      data={view.data}
      label={`${name}の常時トレンド`}
      legendLabel={`${name}の凡例`}
      height={Math.max(40, height - HEADER)}
      emptyMessage="表示できる数値はまだありません"
    />
  {/if}
</div>

<style>
  .live-trend {
    box-sizing: border-box;
    overflow: hidden;
    color: var(--banto-text);
    background: var(--banto-surface);
    border: 1px solid var(--banto-border);
    border-radius: 6px;
    font-size: 11px;
  }
  .head {
    display: flex;
    gap: 8px;
    align-items: baseline;
    height: 22px;
    padding: 3px 6px 0;
    box-sizing: border-box;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .head strong {
    font-size: 12px;
  }
  .head span {
    color: var(--banto-text-muted);
  }
</style>
